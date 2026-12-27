//! Local Axum HTTP bridge over [`kora_core::KoraEngine`].
//!
//! The desktop app can call [`build_router`] or [`serve`] and expose the same
//! JSON API and whisper-cs-asr proxy as the `kora-server` binary.
#![forbid(unsafe_code)]

mod asr_bridge;
mod clipper;
mod routes;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{DefaultBodyLimit, Multipart};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use axum::Router;
use kora_core::{KoraEngine, KoraError};
use serde_json::json;
use tower_http::cors::{AllowHeaders, AllowOrigin, CorsLayer};

/// HTTP API version reported by `GET /health`.
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Live, process-wide whisper-cs-asr base URL.
#[derive(Clone)]
pub struct AsrUrlHandle {
    inner: Arc<RwLock<String>>,
}

impl AsrUrlHandle {
    /// Wrap an already-normalized ASR HTTP base URL.
    pub fn new(url: String) -> Self {
        Self {
            inner: Arc::new(RwLock::new(url)),
        }
    }

    /// Prefer a persisted `$KORA_HOME/asr_config.json` URL, else `config`.
    #[must_use]
    pub fn from_home(kora_home: &Path, config: &ServerConfig) -> Self {
        Self::new(initial_asr_url(kora_home, config))
    }

    /// Current ASR HTTP base URL (no trailing slash).
    pub fn get(&self) -> String {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Replace the in-memory ASR HTTP base URL.
    pub fn set(&self, url: String) {
        *self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = url;
    }
}

const MAX_UPLOAD_BYTES: usize = 128 * 1024 * 1024;

/// Bind address and the local whisper-cs-asr base URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    /// Bind host. Env `KORA_HOST`, default `127.0.0.1`.
    pub host: String,
    /// Bind port. Env `KORA_PORT`, default `7788`.
    pub port: u16,
    /// whisper-cs-asr base URL. Env `ASR_SERVER_URL`, default `http://127.0.0.1:18000`.
    pub asr_server_url: String,
    /// Allow `clip_url` to fetch loopback hosts. Production stays `false`; tests may enable it.
    pub allow_loopback_clips: bool,
}

impl ServerConfig {
    /// Read `KORA_HOST`, `KORA_PORT`, and `ASR_SERVER_URL`, falling back to defaults.
    pub fn from_env() -> Self {
        Self {
            host: env_string("KORA_HOST", "127.0.0.1"),
            port: std::env::var("KORA_PORT")
                .ok()
                .and_then(|value| value.trim().parse().ok())
                .unwrap_or(7788),
            asr_server_url: env_string("ASR_SERVER_URL", "http://127.0.0.1:18000"),
            allow_loopback_clips: false,
        }
    }
}

/// Router state shared by the REST API and the ASR proxy.
#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) engine: Arc<KoraEngine>,
    pub(crate) config: ServerConfig,
    pub(crate) local_http: reqwest::Client,
    pub(crate) external_http: reqwest::Client,
    pub(crate) asr_url: AsrUrlHandle,
    pub(crate) kora_home: PathBuf,
}

/// Build the HTTP router used by `kora-server` and the Tauri desktop app.
pub fn build_router(engine: Arc<KoraEngine>, config: ServerConfig) -> Router {
    build_router_with_asr_handle(engine, config).0
}

/// Build the router and return the live ASR URL handle for in-process updates.
pub fn build_router_with_asr_handle(
    engine: Arc<KoraEngine>,
    config: ServerConfig,
) -> (Router, AsrUrlHandle) {
    let kora_home = engine.kora_home().to_path_buf();
    let asr_url = AsrUrlHandle::from_home(&kora_home, &config);
    let router = build_router_with_existing_asr_handle(engine, config, asr_url.clone());
    (router, asr_url)
}

/// Build the router using a pre-created [`AsrUrlHandle`] shared with the desktop shell.
pub fn build_router_with_existing_asr_handle(
    engine: Arc<KoraEngine>,
    config: ServerConfig,
    asr_url: AsrUrlHandle,
) -> Router {
    let kora_home = engine.kora_home().to_path_buf();
    let user_agent = format!("kora-server/{SERVER_VERSION}");
    let local_http = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(3))
        .timeout(std::time::Duration::from_secs(120))
        .no_proxy()
        .user_agent(user_agent.clone())
        .build()
        .expect("local reqwest client");
    let allow_loopback_clips = config.allow_loopback_clips;
    let external_http = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= 5 {
                return attempt.stop();
            }
            match clipper::assert_url_target_allowed(attempt.url(), allow_loopback_clips) {
                Ok(()) => attempt.follow(),
                Err(err) => attempt.error(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    err,
                )),
            }
        }))
        .user_agent(user_agent)
        .build()
        .expect("external reqwest client");
    let engine_for_reindex = Arc::clone(&engine);
    let state = AppState {
        engine,
        config,
        local_http,
        external_http,
        asr_url,
        kora_home,
    };
    let router = Router::new()
        .merge(routes::router())
        .merge(asr_bridge::router())
        .fallback(routes::not_found)
        .layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES))
        .layer(cors_layer())
        .with_state(state);
    engine_for_reindex.spawn_background_reindex();
    router
}

/// Bind `config.host:config.port` and serve until Ctrl-C.
pub async fn serve(engine: Arc<KoraEngine>, config: ServerConfig) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind((config.host.as_str(), config.port)).await?;
    let local = listener.local_addr()?;
    let (app, asr_url) = build_router_with_asr_handle(engine, config);
    eprintln!(
        "kora-server listening on http://{local} (asr {})",
        asr_url.get()
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            if let Err(err) = tokio::signal::ctrl_c().await {
                eprintln!("kora-server shutdown signal error: {err}");
            }
        })
        .await?;
    Ok(())
}

fn cors_layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin: &HeaderValue, _request| {
            origin.to_str().is_ok_and(is_allowed_browser_origin)
        }))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::PATCH,
            Method::OPTIONS,
            Method::HEAD,
        ])
        .allow_headers(AllowHeaders::mirror_request())
}

pub(crate) fn is_allowed_browser_origin(origin: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(origin) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https" | "tauri") {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_matches(|ch| ch == '[' || ch == ']');
    if matches!(host, "localhost" | "tauri.localhost") {
        return true;
    }
    host.parse::<std::net::IpAddr>()
        .ok()
        .is_some_and(|ip| ip.is_loopback())
}

pub(crate) async fn block<T>(
    job: impl FnOnce() -> Result<T, KoraError> + Send + 'static,
) -> Result<T, ApiError>
where
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(job).await {
        Ok(result) => result.map_err(ApiError::from),
        Err(err) => Err(ApiError::internal(format!("engine task failed: {err}"))),
    }
}

#[derive(Debug)]
pub(crate) struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiError {
    pub(crate) fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub(crate) fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }

    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    pub(crate) fn too_many_requests(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::TOO_MANY_REQUESTS, code, message)
    }

    pub(crate) fn service_unavailable(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, code, message)
    }

    pub(crate) fn not_implemented(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_IMPLEMENTED, code, message)
    }

    pub(crate) fn bad_gateway(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, code, message)
    }

    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", message)
    }
}

impl From<KoraError> for ApiError {
    fn from(err: KoraError) -> Self {
        match err {
            KoraError::NotFound { id } => Self::not_found(format!("{id} not found")),
            KoraError::Invalid { message } => Self::bad_request(message),
            KoraError::Unsupported { ext } => Self::bad_request(if ext.is_empty() {
                "unsupported file type".to_string()
            } else {
                format!("unsupported file type: {ext}")
            }),
            KoraError::PathEscape { path } => {
                Self::bad_request(format!("path escapes the vault: {path}"))
            }
            other => Self::internal(other.to_string()),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = Json(json!({
            "error": self.message,
            "code": self.code,
        }));
        (self.status, body).into_response()
    }
}

pub(crate) struct UploadedFile {
    pub(crate) name: String,
    pub(crate) content_type: Option<String>,
    pub(crate) bytes: Vec<u8>,
}

pub(crate) struct MultipartForm {
    pub(crate) file: Option<UploadedFile>,
    pub(crate) fields: std::collections::HashMap<String, String>,
}

pub(crate) async fn read_multipart(
    mut multipart: Multipart,
    default_filename: &str,
) -> Result<MultipartForm, ApiError> {
    let mut file = None;
    let mut fields = std::collections::HashMap::new();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?
    {
        let name = field.name().unwrap_or("").to_string();
        if name.is_empty() {
            let _ = field.bytes().await;
            continue;
        }
        if name == "file" {
            let filename = field
                .file_name()
                .map(ToOwned::to_owned)
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| default_filename.to_string());
            let content_type = field.content_type().map(ToOwned::to_owned);
            let bytes = field
                .bytes()
                .await
                .map_err(|err| ApiError::bad_request(err.to_string()))?
                .to_vec();
            file = Some(UploadedFile {
                name: filename,
                content_type,
                bytes,
            });
        } else {
            let text = field
                .text()
                .await
                .map_err(|err| ApiError::bad_request(err.to_string()))?;
            fields.insert(name, text);
        }
    }
    Ok(MultipartForm { file, fields })
}

pub(crate) struct UploadGuard(PathBuf);

impl Drop for UploadGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn write_upload(
    filename: &str,
    bytes: &[u8],
) -> Result<(UploadGuard, PathBuf), ApiError> {
    if bytes.is_empty() {
        return Err(ApiError::bad_request("upload file is empty"));
    }
    let dir = unique_upload_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|err| ApiError::internal(format!("failed to create upload dir: {err}")))?;
    let path = dir.join(upload_filename(filename));
    if let Err(err) = std::fs::write(&path, bytes) {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(ApiError::internal(format!("failed to write upload: {err}")));
    }
    Ok((UploadGuard(dir), path))
}

pub(crate) fn blank_owned(value: Option<String>) -> Option<String> {
    value.and_then(|item| {
        let trimmed = item.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    })
}

pub(crate) fn blank_ref(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|item| !item.is_empty())
}

pub(crate) fn live_asr_url(state: &AppState) -> String {
    state.asr_url.get()
}

pub(crate) fn persist_asr_url(kora_home: &Path, url: &str) -> Result<(), ApiError> {
    let path = kora_home.join("asr_config.json");
    let body = serde_json::json!({ "asr_server_url": url });
    let bytes = serde_json::to_vec_pretty(&body)
        .map_err(|err| ApiError::internal(format!("failed to encode asr config: {err}")))?;
    let tmp = kora_home.join(format!("asr_config.{}.tmp", std::process::id()));
    std::fs::write(&tmp, &bytes)
        .map_err(|err| ApiError::internal(format!("failed to write asr config: {err}")))?;
    if let Err(err) = std::fs::rename(&tmp, &path) {
        let fallback = std::fs::write(&path, &bytes);
        let _ = std::fs::remove_file(&tmp);
        fallback.map_err(|write_err| {
            ApiError::internal(format!(
                "failed to write asr config (rename {err}; write {write_err})"
            ))
        })?;
    }
    Ok(())
}

pub(crate) fn normalize_asr_url(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim().trim_end_matches('/').to_string();
    let lower = trimmed.to_ascii_lowercase();
    if (lower.starts_with("http://") && trimmed.len() > "http://".len())
        || (lower.starts_with("https://") && trimmed.len() > "https://".len())
    {
        Ok(trimmed)
    } else {
        Err(ApiError::bad_request(
            "asr_server_url must start with http:// or https://",
        ))
    }
}

fn initial_asr_url(kora_home: &Path, config: &ServerConfig) -> String {
    if asr_env_explicit() {
        return trim_asr_url(&config.asr_server_url);
    }
    if let Some(url) = load_persisted_asr_url(kora_home) {
        return url;
    }
    trim_asr_url(&config.asr_server_url)
}

fn asr_env_explicit() -> bool {
    std::env::var("ASR_SERVER_URL")
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
}

fn load_persisted_asr_url(kora_home: &Path) -> Option<String> {
    let path = kora_home.join("asr_config.json");
    let bytes = std::fs::read(path).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let url = value.get("asr_server_url")?.as_str()?;
    normalize_asr_url(url).ok()
}

fn trim_asr_url(url: &str) -> String {
    normalize_asr_url(url).unwrap_or_else(|_| url.trim().trim_end_matches('/').to_string())
}

/// Derive `ws://host:port/v1/audio/stream` from `ASR_SERVER_URL`.
pub(crate) fn asr_websocket_url(asr_server_url: &str) -> String {
    let trimmed = asr_server_url.trim();
    let (scheme, rest) = if let Some(rest) = trimmed.strip_prefix("https://") {
        ("wss", rest)
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        ("ws", rest)
    } else if let Some(rest) = trimmed.strip_prefix("wss://") {
        ("wss", rest)
    } else if let Some(rest) = trimmed.strip_prefix("ws://") {
        ("ws", rest)
    } else if trimmed.is_empty() {
        return "ws://127.0.0.1:18000/v1/audio/stream".to_string();
    } else {
        return format!("ws://{}/v1/audio/stream", trimmed.trim_end_matches('/'));
    };
    let rest = rest.trim().trim_end_matches('/');
    format!("{scheme}://{rest}/v1/audio/stream")
}

fn env_string(key: &str, default: &str) -> String {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn unique_upload_dir() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("kora-upload-{}-{nanos}-{seq}", std::process::id()))
}

fn upload_filename(raw: &str) -> String {
    format!("up_{}", sanitize_filename(raw))
}

fn sanitize_filename(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("upload.bin");
    let mut cleaned = String::new();
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            cleaned.push(ch);
        } else {
            cleaned.push('_');
        }
    }
    let cleaned = cleaned.trim_start_matches('.').to_string();
    if cleaned.is_empty() {
        "upload.bin".to_string()
    } else {
        clamp_filename(cleaned)
    }
}

fn clamp_filename(name: String) -> String {
    if name.chars().count() <= 100 {
        return name;
    }
    let ext = Path::new(&name)
        .extension()
        .and_then(|ext| ext.to_str())
        .filter(|ext| {
            (1..=8).contains(&ext.len()) && ext.chars().all(|ch| ch.is_ascii_alphanumeric())
        })
        .map(str::to_string);
    let mut stem: String = name.chars().take(80).collect();
    if let Some(ext) = ext {
        let suffix = format!(".{ext}");
        if !stem.ends_with(&suffix) {
            stem.push_str(&suffix);
        }
    }
    stem
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_upload_filenames() {
        assert_eq!(sanitize_filename("../secret.txt"), "secret.txt");
        assert_eq!(sanitize_filename("my note.md"), "my_note.md");
        assert_eq!(sanitize_filename(".."), "upload.bin");
        assert_eq!(sanitize_filename(""), "upload.bin");
        assert_eq!(sanitize_filename("notes.md"), "notes.md");
        assert_eq!(upload_filename("notes.md"), "up_notes.md");
        assert!(sanitize_filename(r"..\..\note.md").ends_with("note.md"));
    }

    #[test]
    fn config_defaults_when_env_absent() {
        let config = ServerConfig::from_env();
        assert!(!config.host.is_empty());
        assert!(!config.asr_server_url.is_empty());
        assert!(!config.allow_loopback_clips);
        if std::env::var("ASR_SERVER_URL")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .is_none()
        {
            assert_eq!(config.asr_server_url, "http://127.0.0.1:18000");
        }
    }

    #[test]
    fn cors_origin_allowlist_covers_tauri_and_loopback_only() {
        assert!(is_allowed_browser_origin("tauri://localhost"));
        assert!(is_allowed_browser_origin("http://tauri.localhost"));
        assert!(is_allowed_browser_origin("https://tauri.localhost"));
        assert!(is_allowed_browser_origin("http://localhost"));
        assert!(is_allowed_browser_origin("http://localhost:1420"));
        assert!(is_allowed_browser_origin("https://127.0.0.1:7788"));
        assert!(is_allowed_browser_origin("http://[::1]:7788"));
        assert!(!is_allowed_browser_origin("https://evil.example"));
        assert!(!is_allowed_browser_origin("https://example.com"));
        assert!(!is_allowed_browser_origin("http://192.168.1.10"));
    }

    #[test]
    fn asr_websocket_url_switches_scheme() {
        assert_eq!(
            asr_websocket_url("http://127.0.0.1:8000"),
            "ws://127.0.0.1:8000/v1/audio/stream"
        );
        assert_eq!(
            asr_websocket_url("https://127.0.0.1:8000/"),
            "wss://127.0.0.1:8000/v1/audio/stream"
        );
        assert_eq!(
            asr_websocket_url(""),
            "ws://127.0.0.1:18000/v1/audio/stream"
        );
    }

    #[test]
    fn normalize_asr_url_requires_http_scheme() {
        assert_eq!(
            normalize_asr_url("http://127.0.0.1:8000/").unwrap(),
            "http://127.0.0.1:8000"
        );
        assert!(normalize_asr_url("ftp://127.0.0.1:8000").is_err());
        assert!(normalize_asr_url("not-a-url").is_err());
        assert!(normalize_asr_url("").is_err());
    }
}
