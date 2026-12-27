//! Tauri shell for Kora. Opens one vault and serves the local HTTP API.

#![forbid(unsafe_code)]
// MSVC link.exe prints "Creating library" while emitting the cdylib Tauri expects.
#![allow(linker_messages)]

mod agent_connect;
mod voice_engine;

use std::net::{Ipv4Addr, SocketAddr, TcpListener as StdTcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kora_core::{KoraEngine, KoraPaths};
use kora_server::ServerConfig;
use serde::Serialize;
use tauri::Manager;

use agent_connect::{AgentClientInfo, AgentConnectResult, PathRegisterResult, SkillSyncReport};
use voice_engine::{
    StartVoiceEngineRequest, VoiceEngineDiscovery, VoiceEngineManager, VoiceEngineStatus,
};

/// Desktop app version reported to the webview.
pub const DESKTOP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Addresses the webview uses to reach the embedded API and the open vault.
pub struct AppState {
    pub api_base_url: String,
    pub kora_home: String,
    pub mcp_exe_path: String,
    pub asr_url_handle: kora_server::AsrUrlHandle,
    pub voice_engine: VoiceEngineManager,
}

/// Snapshot of paths and versions for the React shell.
#[derive(Debug, Clone, Serialize)]
pub struct DesktopInfo {
    pub api_base_url: String,
    pub kora_home: String,
    pub mcp_exe_path: String,
    pub version: String,
}

/// Bind loopback immediately, then open the vault and serve `kora-server` in the background.
///
/// Prefers `127.0.0.1:<KORA_PORT>` (default 7788). If that port is taken, binds
/// `127.0.0.1:0` so a second `Kora.exe` or a standalone `kora-server` can coexist.
/// The TCP listen socket is reserved before ONNX load so the desktop window can
/// appear in well under 150 ms.
pub fn start_embedded_server(
    kora_home: Option<PathBuf>,
) -> Result<(String, String, kora_server::AsrUrlHandle), String> {
    let cfg = ServerConfig::from_env();
    let (std_listener, actual_port) = bind_std_listener(cfg.port)?;
    let paths = KoraPaths::resolve(kora_home.as_deref()).map_err(|err| err.to_string())?;
    let actual_home = paths.root.display().to_string();
    let asr_handle = kora_server::AsrUrlHandle::from_home(paths.root.as_path(), &cfg);
    let engine_home = paths.root.clone();
    let asr_for_server = asr_handle.clone();

    tauri::async_runtime::spawn(async move {
        let listener = match tokio::net::TcpListener::from_std(std_listener) {
            Ok(listener) => listener,
            Err(err) => {
                eprintln!("kora desktop: failed to adopt TCP listener: {err}");
                return;
            }
        };
        let opened =
            tokio::task::spawn_blocking(move || KoraEngine::open_auto(Some(&engine_home))).await;
        let engine = match opened {
            Ok(Ok(engine)) => Arc::new(engine),
            Ok(Err(err)) => {
                eprintln!("kora desktop: failed to open vault: {err}");
                return;
            }
            Err(err) => {
                eprintln!("kora desktop: vault open task failed: {err}");
                return;
            }
        };
        let app = kora_server::build_router_with_existing_asr_handle(engine, cfg, asr_for_server);
        if let Err(err) = axum::serve(listener, app).await {
            eprintln!("kora desktop: embedded server stopped: {err}");
        }
    });

    eprintln!("kora desktop: api http://127.0.0.1:{actual_port} home {actual_home}");
    Ok((
        format!("http://127.0.0.1:{actual_port}"),
        actual_home,
        asr_handle,
    ))
}

fn bind_std_listener(port: u16) -> Result<(StdTcpListener, u16), String> {
    let preferred = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let listener = match StdTcpListener::bind(preferred) {
        Ok(listener) => listener,
        Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
            eprintln!("kora desktop: 127.0.0.1:{port} is in use; binding an ephemeral port");
            StdTcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
                .map_err(|err| err.to_string())?
        }
        Err(err) => return Err(err.to_string()),
    };
    listener
        .set_nonblocking(true)
        .map_err(|err| err.to_string())?;
    let actual_port = listener.local_addr().map_err(|err| err.to_string())?.port();
    Ok((listener, actual_port))
}

fn detect_mcp_exe_path() -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let bundled = dir.join("resources").join("kora-mcp.exe");
            if bundled.is_file() {
                return bundled.display().to_string();
            }
            let sibling = dir.join("kora-mcp.exe");
            if sibling.is_file() {
                return sibling.display().to_string();
            }
        }
    }
    let workspace_release =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../target/release/kora-mcp.exe");
    if workspace_release.is_file() {
        return workspace_release.display().to_string();
    }
    "kora-mcp".to_string()
}

fn mcp_install_dir(mcp_exe_path: &str) -> PathBuf {
    let path = Path::new(mcp_exe_path);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            return parent.to_path_buf();
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

#[tauri::command]
fn get_api_base_url(state: tauri::State<'_, AppState>) -> String {
    state.api_base_url.clone()
}

#[tauri::command]
fn get_kora_home(state: tauri::State<'_, AppState>) -> String {
    state.kora_home.clone()
}

#[tauri::command]
fn get_desktop_info(state: tauri::State<'_, AppState>) -> DesktopInfo {
    DesktopInfo {
        api_base_url: state.api_base_url.clone(),
        kora_home: state.kora_home.clone(),
        mcp_exe_path: state.mcp_exe_path.clone(),
        version: DESKTOP_VERSION.to_string(),
    }
}

#[tauri::command]
async fn pick_folder(
    title: Option<String>,
    default_path: Option<String>,
) -> Result<Option<String>, String> {
    let title = title.filter(|value| !value.trim().is_empty());
    let default_path = default_path.filter(|value| Path::new(value).is_dir());
    tokio::task::spawn_blocking(move || {
        let mut dialog = rfd::FileDialog::new();
        if let Some(title) = title.as_deref() {
            dialog = dialog.set_title(title);
        }
        if let Some(path) = default_path.as_deref() {
            dialog = dialog.set_directory(path);
        }
        Ok(dialog.pick_folder().map(|path| path.display().to_string()))
    })
    .await
    .map_err(|err| format!("folder picker task failed: {err}"))?
}

#[tauri::command]
fn discover_voice_engine(state: tauri::State<'_, AppState>) -> VoiceEngineDiscovery {
    state.voice_engine.discover()
}

#[tauri::command]
async fn get_voice_engine_status(
    state: tauri::State<'_, AppState>,
) -> Result<VoiceEngineStatus, String> {
    let manager = state.voice_engine.clone();
    tokio::task::spawn_blocking(move || manager.status())
        .await
        .map_err(|err| format!("voice engine status task failed: {err}"))
}

#[tauri::command]
async fn start_voice_engine(
    state: tauri::State<'_, AppState>,
    req: StartVoiceEngineRequest,
) -> Result<VoiceEngineStatus, String> {
    let manager = state.voice_engine.clone();
    let asr_handle = state.asr_url_handle.clone();
    tokio::task::spawn_blocking(move || manager.start(req, &asr_handle))
        .await
        .map_err(|err| format!("voice engine start task failed: {err}"))?
}

#[tauri::command]
async fn stop_voice_engine(state: tauri::State<'_, AppState>) -> Result<VoiceEngineStatus, String> {
    let manager = state.voice_engine.clone();
    tokio::task::spawn_blocking(move || manager.stop())
        .await
        .map_err(|err| format!("voice engine stop task failed: {err}"))
}

#[tauri::command]
fn list_agent_clients(state: tauri::State<'_, AppState>) -> Vec<AgentClientInfo> {
    agent_connect::list_clients(&state.mcp_exe_path)
}

#[tauri::command]
fn connect_agent_client(
    state: tauri::State<'_, AppState>,
    client_id: String,
) -> Result<AgentConnectResult, String> {
    agent_connect::connect_client(&client_id, &state.mcp_exe_path, &state.kora_home)
}

#[tauri::command]
fn disconnect_agent_client(
    state: tauri::State<'_, AppState>,
    client_id: String,
) -> Result<AgentClientInfo, String> {
    agent_connect::disconnect_client(&client_id, &state.mcp_exe_path)
}

#[tauri::command]
fn sync_all_connected_skills(
    state: tauri::State<'_, AppState>,
) -> Result<SkillSyncReport, String> {
    agent_connect::sync_all_connected_skills(&state.mcp_exe_path)
}

#[tauri::command]
fn register_kora_in_user_path(
    state: tauri::State<'_, AppState>,
) -> Result<PathRegisterResult, String> {
    let dir = mcp_install_dir(&state.mcp_exe_path);
    agent_connect::register_dir_in_user_path(&dir)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let (api_base_url, kora_home, asr_url_handle) =
        start_embedded_server(None).expect("kora desktop: failed to start embedded server");
    let voice_engine = VoiceEngineManager::new(PathBuf::from(&kora_home));
    let mcp_exe_path = detect_mcp_exe_path();
    tauri::Builder::default()
        .manage(AppState {
            api_base_url,
            kora_home,
            mcp_exe_path,
            asr_url_handle,
            voice_engine,
        })
        .invoke_handler(tauri::generate_handler![
            get_api_base_url,
            get_kora_home,
            get_desktop_info,
            pick_folder,
            discover_voice_engine,
            get_voice_engine_status,
            start_voice_engine,
            stop_voice_engine,
            list_agent_clients,
            connect_agent_client,
            disconnect_agent_client,
            sync_all_connected_skills,
            register_kora_in_user_path,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Kora")
        .run(|app_handle, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    state.voice_engine.stop();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Duration;

    #[test]
    fn embedded_server_responds_ok_on_health() {
        let dir = std::env::temp_dir().join(format!(
            "kora-desktop-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp home");

        let (base, home, _asr) = start_embedded_server(Some(dir.clone())).expect("embedded server");
        assert_eq!(PathBuf::from(&home), dir);
        assert!(base.starts_with("http://127.0.0.1:"), "{base}");

        let status = wait_health(&base);
        assert_eq!(status, 200, "GET {base}/health");

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn wait_health(base: &str) -> u16 {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        let mut last_err = String::from("no attempt");
        while std::time::Instant::now() < deadline {
            match http_status(base) {
                Ok(code) => return code,
                Err(err) => last_err = err.to_string(),
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("GET {base}/health failed: {last_err}");
    }

    fn http_status(base: &str) -> std::io::Result<u16> {
        let authority = base.trim_start_matches("http://");
        let mut stream = TcpStream::connect(authority)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        stream.write_all(
            format!("GET /health HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )?;
        let mut buf = [0_u8; 256];
        let n = stream.read(&mut buf)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "empty HTTP response",
            ));
        }
        let text = String::from_utf8_lossy(&buf[..n]);
        let code = text.split_whitespace().nth(1).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "missing status code")
        })?;
        code.parse().map_err(|err| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("status `{code}`: {err}"),
            )
        })
    }
}
