//! Ollama-style managed local whisper-cs-asr voice engine.
//!
//! Discovers CTranslate2 Whisper models, persists engine settings, and either
//! attaches to an already-healthy loopback server or spawns a child process.

use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kora_server::AsrUrlHandle;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Default HTTP port for a managed local voice engine.
pub const DEFAULT_VOICE_ENGINE_PORT: u16 = 18000;
const MAX_WALK_DEPTH: u32 = 3;
const MAX_LOG_LINES: usize = 80;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const HEALTH_PROBE_TIMEOUT: Duration = Duration::from_millis(800);
const PROXY_ENV_KEYS: [&str; 8] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
];
const DEFAULT_WHISPER_REPO: &str = r"D:\workspace\oss\whisper-cs-asr";
const STOPPED_LOG: &str = "[kora] stopped managed voice engine";
const SHARED_LOG: &str = "[kora] attached to shared local voice engine";

/// A CTranslate2 Whisper model directory found on disk.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredModel {
    pub name: String,
    pub display_name: String,
    pub tier: String,
    pub path: String,
    pub size_mb: u64,
    pub recommended: bool,
}

/// Persisted voice-engine settings at `<kora_home>/voice_engine.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceEngineConfig {
    #[serde(default)]
    pub repo_path: String,
    #[serde(default)]
    pub model_path: String,
    #[serde(default = "default_voice_engine_port")]
    pub port: u16,
    #[serde(default)]
    pub extra_model_dirs: Vec<String>,
}

fn default_voice_engine_port() -> u16 {
    DEFAULT_VOICE_ENGINE_PORT
}

impl Default for VoiceEngineConfig {
    fn default() -> Self {
        Self {
            repo_path: String::new(),
            model_path: String::new(),
            port: DEFAULT_VOICE_ENGINE_PORT,
            extra_model_dirs: Vec::new(),
        }
    }
}

/// Model scan results plus the resolved repo path and saved config.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceEngineDiscovery {
    pub models: Vec<DiscoveredModel>,
    pub default_repo_path: String,
    pub config: VoiceEngineConfig,
}

/// Live snapshot of the managed child process or a shared WhisperFlow instance.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceEngineStatus {
    pub running: bool,
    pub managed_by_self: bool,
    pub shared_instance: bool,
    pub pid: Option<u32>,
    pub port: u16,
    pub model_path: String,
    pub repo_path: String,
    pub asr_url: String,
    pub last_error: Option<String>,
    pub logs: Vec<String>,
}

/// Start payload from the desktop UI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StartVoiceEngineRequest {
    pub model_path: String,
    pub repo_path: String,
    pub port: Option<u16>,
}

struct EngineInner {
    kora_home: PathBuf,
    child: Option<Child>,
    port: u16,
    model_path: String,
    repo_path: String,
    last_error: Option<String>,
    logs: Arc<Mutex<VecDeque<String>>>,
    config: VoiceEngineConfig,
    shared_instance: bool,
}

impl Drop for EngineInner {
    fn drop(&mut self) {
        kill_managed_child(&mut self.child);
    }
}

/// Process-wide manager for one managed whisper-cs-asr child.
#[derive(Clone)]
pub struct VoiceEngineManager {
    inner: Arc<Mutex<EngineInner>>,
}

impl VoiceEngineManager {
    /// Load best-effort config from `<kora_home>/voice_engine.json`.
    pub fn new(kora_home: impl Into<PathBuf>) -> Self {
        let kora_home = kora_home.into();
        let config = load_voice_engine_config(&kora_home);
        Self {
            inner: Arc::new(Mutex::new(EngineInner {
                port: if config.port == 0 {
                    DEFAULT_VOICE_ENGINE_PORT
                } else {
                    config.port
                },
                model_path: config.model_path.clone(),
                repo_path: config.repo_path.clone(),
                last_error: None,
                logs: Arc::new(Mutex::new(VecDeque::new())),
                config,
                kora_home,
                child: None,
                shared_instance: false,
            })),
        }
    }

    /// Scan default and extra model roots and return discovery + config.
    pub fn discover(&self) -> VoiceEngineDiscovery {
        let kora_home = self.lock().kora_home.clone();
        let mut config = load_voice_engine_config(&kora_home);
        let default_repo_path = detect_whisper_repo(&kora_home);
        if config.repo_path.trim().is_empty() {
            config.repo_path.clone_from(&default_repo_path);
        }
        if config.port == 0 {
            config.port = DEFAULT_VOICE_ENGINE_PORT;
        }
        let roots = default_model_roots(&kora_home, &config.extra_model_dirs);
        let models = discover_models(&roots);
        VoiceEngineDiscovery {
            models,
            default_repo_path,
            config,
        }
    }

    /// Attach to a healthy loopback server or spawn a managed child.
    pub fn start(
        &self,
        req: StartVoiceEngineRequest,
        asr_handle: &AsrUrlHandle,
    ) -> Result<VoiceEngineStatus, String> {
        self.start_or_attach(req, asr_handle)
    }

    /// Probe the target port first so Kora never double-loads GPU memory.
    pub fn start_or_attach(
        &self,
        req: StartVoiceEngineRequest,
        asr_handle: &AsrUrlHandle,
    ) -> Result<VoiceEngineStatus, String> {
        let port = req.port.unwrap_or(DEFAULT_VOICE_ENGINE_PORT);
        {
            let mut inner = self.lock();
            if inner.child.is_some() {
                kill_managed_child(&mut inner.child);
                inner.shared_instance = false;
                push_log(&inner.logs, STOPPED_LOG);
            }
        }

        if probe_local_asr_health(port).is_some() {
            let asr_url = format!("http://127.0.0.1:{port}");
            asr_handle.set(asr_url.clone());
            {
                let mut inner = self.lock();
                persist_asr_config(&inner.kora_home, &asr_url);
                inner.child = None;
                inner.shared_instance = true;
                inner.port = port;
                inner.model_path.clone_from(&req.model_path);
                inner.repo_path.clone_from(&req.repo_path);
                inner.last_error = None;
                inner.config.model_path.clone_from(&req.model_path);
                inner.config.repo_path.clone_from(&req.repo_path);
                inner.config.port = port;
                save_voice_engine_config(&inner.kora_home, &inner.config);
                push_log(&inner.logs, SHARED_LOG);
            }
            return Ok(self.status());
        }

        validate_model_path(&req.model_path)?;
        validate_repo_path(&req.repo_path)?;
        let repo_path = PathBuf::from(&req.repo_path);
        let model_path = req.model_path.clone();

        let mut command = resolve_engine_command(&repo_path, &model_path, port);
        configure_child_command(&mut command, &repo_path);
        let mut child = command
            .spawn()
            .map_err(|err| format!("failed to start voice engine: {err}"))?;

        let logs = self.lock().logs.clone();
        if let Some(stdout) = child.stdout.take() {
            spawn_pipe_reader(stdout, Arc::clone(&logs));
        }
        if let Some(stderr) = child.stderr.take() {
            spawn_pipe_reader(stderr, Arc::clone(&logs));
        }

        let asr_url = format!("http://127.0.0.1:{port}");
        asr_handle.set(asr_url.clone());

        {
            let mut inner = self.lock();
            persist_asr_config(&inner.kora_home, &asr_url);
            inner.child = Some(child);
            inner.shared_instance = false;
            inner.port = port;
            inner.model_path.clone_from(&req.model_path);
            inner.repo_path.clone_from(&req.repo_path);
            inner.last_error = None;
            inner.config.model_path.clone_from(&req.model_path);
            inner.config.repo_path.clone_from(&req.repo_path);
            inner.config.port = port;
            save_voice_engine_config(&inner.kora_home, &inner.config);
        }

        Ok(self.status())
    }

    /// Kill the managed child if it is still running. Shared instances stay up.
    pub fn stop(&self) -> VoiceEngineStatus {
        let mut inner = self.lock();
        if inner.child.is_some() {
            kill_managed_child(&mut inner.child);
            push_log(&inner.logs, STOPPED_LOG);
        }
        inner.shared_instance = false;
        snapshot_status(&inner, false)
    }

    /// Poll the child or probe the shared port and return the current status.
    pub fn status(&self) -> VoiceEngineStatus {
        let port = {
            let mut inner = self.lock();
            poll_child(&mut inner);
            if inner.child.is_some() {
                return snapshot_status(&inner, false);
            }
            inner.port
        };
        let healthy = probe_local_asr_health(port).is_some();
        let mut inner = self.lock();
        poll_child(&mut inner);
        if inner.child.is_some() {
            inner.shared_instance = false;
            return snapshot_status(&inner, false);
        }
        inner.shared_instance = healthy;
        snapshot_status(&inner, healthy)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, EngineInner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Fast loopback health probe used before spawn and during status refresh.
pub fn probe_local_asr_health(port: u16) -> Option<Value> {
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(HEALTH_PROBE_TIMEOUT)
        .build()
        .ok()?;
    let url = format!("http://127.0.0.1:{port}/health");
    let response = client.get(url).send().ok()?;
    let bytes = response.bytes().ok()?;
    if bytes.is_empty() {
        return Some(Value::Null);
    }
    Some(serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// Recursively find CTranslate2 Whisper models under `roots` (max depth 3).
pub fn discover_models(roots: &[PathBuf]) -> Vec<DiscoveredModel> {
    let mut models = Vec::new();
    let mut seen = HashSet::new();
    for root in roots {
        if root.is_dir() {
            walk_models(root, 0, &mut models, &mut seen);
        }
    }
    apply_recommended(&mut models);
    models.sort_by(|left, right| {
        right
            .recommended
            .cmp(&left.recommended)
            .then_with(|| tier_rank(&left.tier).cmp(&tier_rank(&right.tier)))
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| {
                left.path
                    .to_ascii_lowercase()
                    .cmp(&right.path.to_ascii_lowercase())
            })
    });
    models
}

/// Resolve the whisper-cs-asr checkout used to launch the server.
pub fn detect_whisper_repo(kora_home: &Path) -> String {
    if let Some(config) = try_load_voice_engine_config(kora_home) {
        if Path::new(&config.repo_path).is_dir() {
            return config.repo_path;
        }
    }
    if let Ok(from_env) = std::env::var("WHISPER_CS_ASR_DIR") {
        let trimmed = from_env.trim();
        if !trimmed.is_empty() && Path::new(trimmed).is_dir() {
            return trimmed.to_string();
        }
    }
    let default_repo = PathBuf::from(DEFAULT_WHISPER_REPO);
    if default_repo.is_dir() {
        return display_path(&default_repo);
    }
    if let Some(found) = existing_whisper_checkout(kora_home) {
        return found;
    }
    if let Some(exe_parent) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        if let Some(found) = existing_whisper_checkout(&exe_parent) {
            return found;
        }
    }
    DEFAULT_WHISPER_REPO.to_string()
}

/// Best-effort load of `<kora_home>/voice_engine.json`.
pub fn load_voice_engine_config(kora_home: &Path) -> VoiceEngineConfig {
    try_load_voice_engine_config(kora_home).unwrap_or_default()
}

/// Best-effort save of `<kora_home>/voice_engine.json`.
pub fn save_voice_engine_config(kora_home: &Path, config: &VoiceEngineConfig) {
    let _ = std::fs::create_dir_all(kora_home);
    let path = voice_engine_config_path(kora_home);
    if let Ok(bytes) = serde_json::to_vec_pretty(config) {
        let _ = std::fs::write(path, bytes);
    }
}

fn try_load_voice_engine_config(kora_home: &Path) -> Option<VoiceEngineConfig> {
    let bytes = std::fs::read(voice_engine_config_path(kora_home)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn voice_engine_config_path(kora_home: &Path) -> PathBuf {
    kora_home.join("voice_engine.json")
}

fn default_model_roots(kora_home: &Path, extra_model_dirs: &[String]) -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from(r"D:\hf_cache\exported\v6"),
        PathBuf::from(r"D:\hf_cache\exported\v5"),
        PathBuf::from(r"D:\hf_cache\exported"),
    ];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let trimmed = local.trim();
        if !trimmed.is_empty() {
            roots.push(PathBuf::from(trimmed).join("WhisperFlow").join("models"));
        }
    }
    roots.push(kora_home.join("models").join("asr"));
    roots.extend(
        extra_model_dirs
            .iter()
            .map(|dir| dir.trim())
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from),
    );
    roots
}

fn walk_models(dir: &Path, depth: u32, out: &mut Vec<DiscoveredModel>, seen: &mut HashSet<String>) {
    if depth > MAX_WALK_DEPTH {
        return;
    }
    let bin = dir.join("model.bin");
    if bin.is_file() {
        let key = canonical_key(dir);
        if seen.insert(key) {
            let model = model_from_dir(dir, &bin);
            if should_keep_discovered_model(&model) {
                out.push(model);
            }
        }
    }
    if depth == MAX_WALK_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if should_skip_dir(&name) {
            continue;
        }
        walk_models(&path, depth + 1, out, seen);
    }
}

fn should_keep_discovered_model(model: &DiscoveredModel) -> bool {
    let lower_path = model.path.to_ascii_lowercase();
    let is_dev_export_cache = lower_path.contains(r"\hf_cache\exported\")
        || lower_path.contains("/hf_cache/exported/");
    if !is_dev_export_cache {
        return true;
    }
    is_flagship_pro(&model.name, &model.path) || is_flagship_fast(&model.name, &model.path)
}

fn should_skip_dir(name: &str) -> bool {
    name.starts_with('.') || name.eq_ignore_ascii_case("git")
}

fn canonical_key(path: &Path) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_ascii_lowercase()
}

fn model_from_dir(dir: &Path, bin: &Path) -> DiscoveredModel {
    let size_mb = std::fs::metadata(bin)
        .map(|meta| ((meta.len() as f64) / 1_048_576.0).round() as u64)
        .unwrap_or(0);
    let name = readable_model_name(dir);
    let path = display_path(dir);
    let tier = classify_tier(&name, &path);
    DiscoveredModel {
        display_name: display_name_for(&name, &tier),
        name,
        tier,
        path,
        size_mb,
        recommended: false,
    }
}

fn readable_model_name(dir: &Path) -> String {
    let basename = dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("model")
        .to_string();
    if basename == "ct2_int8_fp16" || basename.starts_with("ct2_") {
        dir.parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or(&basename)
            .to_string()
    } else {
        basename
    }
}

fn classify_tier(name: &str, path: &str) -> String {
    let haystack = format!("{name} {path}").to_ascii_lowercase();
    let is_pro = haystack.contains("v6-large-v3")
        || haystack.contains("exp13_v6")
        || (haystack.contains("large-v3") && !haystack.contains("turbo"));
    if is_pro {
        return "pro".to_string();
    }
    if haystack.contains("v5-turbo")
        || haystack.contains("exp10_tech")
        || haystack.contains("turbo")
    {
        return "fast".to_string();
    }
    "custom".to_string()
}

fn display_name_for(name: &str, tier: &str) -> String {
    match tier {
        "pro" => "v6 Large-v3 Pro".to_string(),
        "fast" => "v5 Turbo Fast".to_string(),
        _ => name.to_string(),
    }
}

fn apply_recommended(models: &mut [DiscoveredModel]) {
    if models.is_empty() {
        return;
    }
    let recommended = preferred_index(models);
    for (index, model) in models.iter_mut().enumerate() {
        model.recommended = index == recommended;
    }
}

fn preferred_index(models: &[DiscoveredModel]) -> usize {
    if let Some(index) = models
        .iter()
        .position(|model| model.tier == "pro" && is_flagship_pro(&model.name, &model.path))
    {
        return index;
    }
    if let Some(index) = models.iter().position(|model| model.tier == "pro") {
        return index;
    }
    if let Some(index) = models
        .iter()
        .position(|model| model.tier == "fast" && is_flagship_fast(&model.name, &model.path))
    {
        return index;
    }
    if let Some(index) = models.iter().position(|model| model.tier == "fast") {
        return index;
    }
    0
}

fn is_flagship_pro(name: &str, path: &str) -> bool {
    let haystack = format!("{name} {path}").to_ascii_lowercase();
    haystack.contains("exp13_v6_large_v3_grpo") || haystack.contains("v6-large-v3")
}

fn is_flagship_fast(name: &str, path: &str) -> bool {
    let haystack = format!("{name} {path}").to_ascii_lowercase();
    haystack.contains("exp10_tech_overlap_sft") || haystack.contains("v5-turbo")
}

fn tier_rank(tier: &str) -> u8 {
    match tier {
        "pro" => 0,
        "fast" => 1,
        _ => 2,
    }
}

fn existing_whisper_checkout(base: &Path) -> Option<String> {
    let candidate = base.join("..").join("whisper-cs-asr");
    if candidate.is_dir() {
        Some(display_path(&candidate))
    } else {
        None
    }
}

fn display_path(path: &Path) -> String {
    let raw = path
        .canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .display()
        .to_string();
    #[cfg(windows)]
    if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        return stripped.to_string();
    }
    raw
}

fn validate_model_path(model_path: &str) -> Result<(), String> {
    let path = Path::new(model_path);
    if path.is_dir() && path.join("model.bin").is_file() {
        return Ok(());
    }
    if path.exists() {
        return Ok(());
    }
    Err(format!(
        "model_path is not a directory containing model.bin: {model_path}"
    ))
}

fn validate_repo_path(repo_path: &str) -> Result<(), String> {
    if Path::new(repo_path).is_dir() {
        Ok(())
    } else {
        Err(format!(
            "repo_path is not an existing directory: {repo_path}"
        ))
    }
}

fn resolve_engine_command(repo_path: &Path, model_path: &str, port: u16) -> Command {
    let port = port.to_string();
    #[cfg(not(windows))]
    let _ = repo_path;
    #[cfg(windows)]
    {
        let scripts = repo_path.join(".venv").join("Scripts");
        let serve_exe = scripts.join("whisper-cs-serve.exe");
        if serve_exe.is_file() {
            let mut cmd = Command::new(serve_exe);
            cmd.args([
                "--model",
                model_path,
                "--host",
                "127.0.0.1",
                "--port",
                &port,
            ]);
            return cmd;
        }
        let asr_exe = scripts.join("whisper-cs-asr-server.exe");
        if asr_exe.is_file() {
            let mut cmd = Command::new(asr_exe);
            cmd.args([
                "--model-path",
                model_path,
                "--host",
                "127.0.0.1",
                "--port",
                &port,
            ]);
            return cmd;
        }
        let python_exe = scripts.join("python.exe");
        if python_exe.is_file() {
            let mut cmd = Command::new(python_exe);
            cmd.args([
                "-m",
                "whisper_cs_asr.server",
                "--model-path",
                model_path,
                "--host",
                "127.0.0.1",
                "--port",
                &port,
            ]);
            return cmd;
        }
    }
    let mut cmd = Command::new("uv");
    cmd.args([
        "run",
        "whisper-cs-asr-server",
        "--model-path",
        model_path,
        "--host",
        "127.0.0.1",
        "--port",
        &port,
    ]);
    cmd
}

fn configure_child_command(cmd: &mut Command, repo_path: &Path) {
    cmd.current_dir(repo_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in PROXY_ENV_KEYS {
        cmd.env_remove(key);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

fn spawn_pipe_reader<R>(reader: R, logs: Arc<Mutex<VecDeque<String>>>)
where
    R: Read + Send + 'static,
{
    std::thread::spawn(move || {
        let reader = BufReader::new(reader);
        for line in reader.lines() {
            match line {
                Ok(line) => push_log(&logs, line),
                Err(_) => break,
            }
        }
    });
}

fn push_log(logs: &Mutex<VecDeque<String>>, line: impl Into<String>) {
    let mut lines = logs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    while lines.len() >= MAX_LOG_LINES {
        lines.pop_front();
    }
    lines.push_back(line.into());
}

fn persist_asr_config(kora_home: &Path, url: &str) {
    let _ = std::fs::create_dir_all(kora_home);
    let path = kora_home.join("asr_config.json");
    let body = serde_json::json!({ "asr_server_url": url });
    if let Ok(bytes) = serde_json::to_vec_pretty(&body) {
        let _ = std::fs::write(path, bytes);
    }
}

fn poll_child(inner: &mut EngineInner) {
    let outcome = match inner.child.as_mut() {
        Some(child) => match child.try_wait() {
            Ok(None) => return,
            Ok(Some(status)) => {
                if status.success() {
                    None
                } else {
                    Some(format!("voice engine exited with {status}"))
                }
            }
            Err(err) => Some(format!("failed to poll voice engine: {err}")),
        },
        None => return,
    };
    inner.child = None;
    if let Some(message) = outcome {
        inner.last_error = Some(message);
    }
}

fn kill_managed_child(child: &mut Option<Child>) {
    let Some(mut process) = child.take() else {
        return;
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let pid = process.id();
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    let _ = process.kill();
    let _ = process.wait();
}

fn snapshot_status(inner: &EngineInner, shared_healthy: bool) -> VoiceEngineStatus {
    let logs = inner
        .logs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .cloned()
        .collect();
    let managed_by_self = inner.child.is_some();
    let shared_instance = !managed_by_self && (inner.shared_instance || shared_healthy);
    VoiceEngineStatus {
        running: managed_by_self || shared_instance,
        managed_by_self,
        shared_instance,
        pid: inner.child.as_ref().map(Child::id),
        port: inner.port,
        model_path: inner.model_path.clone(),
        repo_path: inner.repo_path.clone(),
        asr_url: format!("http://127.0.0.1:{}", inner.port),
        last_error: inner.last_error.clone(),
        logs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn discover_models_classifies_v6_pro_over_v5_fast() {
        let root = unique_temp("kora-voice-discover");
        let pro_dir = root.join("exp13_v6_large_v3_grpo").join("ct2_int8_fp16");
        let fast_dir = root.join("exp10_tech_overlap_sft").join("ct2_int8_fp16");
        let legacy_dir = root.join("exp07_dpo_grpo").join("ct2_int8_fp16");
        let hidden_dir = root.join(".hidden").join("ct2_int8_fp16");
        let git_dir = root.join(".git").join("ct2_int8_fp16");
        let too_deep = root
            .join("a")
            .join("b")
            .join("c")
            .join("d")
            .join("ct2_int8_fp16");
        write_model_bin(&pro_dir, 1_048_576);
        write_model_bin(&fast_dir, 3 * 1_048_576);
        write_model_bin(&legacy_dir, 1_048_576);
        write_model_bin(&hidden_dir, 1_048_576);
        write_model_bin(&git_dir, 1_048_576);
        write_model_bin(&too_deep, 1_048_576);

        let models = discover_models(std::slice::from_ref(&root));
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(models.len(), 3, "{models:?}");
        assert_eq!(models[0].name, "exp13_v6_large_v3_grpo");
        assert_eq!(models[0].tier, "pro");
        assert_eq!(models[0].display_name, "v6 Large-v3 Pro");
        assert!(models[0].recommended);
        assert_eq!(models[0].size_mb, 1);
        assert!(
            Path::new(&models[0].path)
                .ends_with(Path::new("exp13_v6_large_v3_grpo").join("ct2_int8_fp16")),
            "{}",
            models[0].path
        );

        assert_eq!(models[1].name, "exp10_tech_overlap_sft");
        assert_eq!(models[1].tier, "fast");
        assert_eq!(models[1].display_name, "v5 Turbo Fast");
        assert!(!models[1].recommended);
        assert_eq!(models[1].size_mb, 3);

        assert_eq!(models[2].name, "exp07_dpo_grpo");
        assert_eq!(models[2].tier, "custom");
        assert!(!models[2].recommended);
        assert!(!models
            .iter()
            .any(|model| model.recommended && model.name.contains("exp07")));
    }

    #[test]
    fn hf_cache_exported_filters_out_intermediate_exp_checkpoints() {
        let root = unique_temp("kora-voice-hf").join("hf_cache").join("exported");
        let v6 = root
            .join("v6")
            .join("exp13_v6_large_v3_grpo")
            .join("ct2_int8_fp16");
        let v5 = root
            .join("v5")
            .join("exp10_tech_overlap_sft")
            .join("ct2_int8_fp16");
        let exp12 = root
            .join("v6")
            .join("exp12_v6_large_v3_sft")
            .join("ct2_int8_fp16");
        let exp07 = root
            .join("v2")
            .join("exp07_dpo_grpo")
            .join("ct2_int8_fp16");
        write_model_bin(&v6, 2_097_152);
        write_model_bin(&v5, 1_048_576);
        write_model_bin(&exp12, 2_097_152);
        write_model_bin(&exp07, 1_048_576);

        let models = discover_models(std::slice::from_ref(&root));
        let _ = std::fs::remove_dir_all(root.parent().unwrap().parent().unwrap());

        assert_eq!(models.len(), 2, "{models:?}");
        assert_eq!(models[0].display_name, "v6 Large-v3 Pro");
        assert!(models[0].recommended);
        assert_eq!(models[1].display_name, "v5 Turbo Fast");
        assert!(!models[1].recommended);
    }

    #[test]
    fn discover_models_marks_first_when_only_custom() {
        let root = unique_temp("kora-voice-first");
        let soup_dir = root.join("soup_dpo50_grpo50").join("ct2_int8_fp16");
        write_model_bin(&soup_dir, 2_097_152);
        let models = discover_models(std::slice::from_ref(&root));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].name, "soup_dpo50_grpo50");
        assert_eq!(models[0].tier, "custom");
        assert_eq!(models[0].display_name, "soup_dpo50_grpo50");
        assert!(models[0].recommended);
        assert_eq!(models[0].size_mb, 2);
    }

    #[test]
    fn default_model_roots_retire_legacy_v2_paths() {
        let home = unique_temp("kora-voice-roots");
        let roots = default_model_roots(&home, &["D:\\models\\extra".to_string()]);
        let rendered: Vec<String> = roots
            .iter()
            .map(|path| path.to_string_lossy().replace('/', "\\"))
            .collect();
        let _ = std::fs::remove_dir_all(&home);
        assert!(
            rendered.iter().any(|path| path.ends_with(r"exported\v6")),
            "{rendered:?}"
        );
        assert!(
            rendered.iter().any(|path| path.ends_with(r"exported\v5")),
            "{rendered:?}"
        );
        assert!(
            !rendered.iter().any(|path| path.contains("v2_4way")),
            "{rendered:?}"
        );
        assert!(
            rendered.iter().any(|path| path.contains(r"models\asr")),
            "{rendered:?}"
        );
    }

    #[test]
    fn voice_engine_config_round_trip() {
        let home = unique_temp("kora-voice-config");
        let repo = unique_temp("kora-voice-repo");
        let config = VoiceEngineConfig {
            repo_path: repo.display().to_string(),
            model_path: r"D:\hf_cache\exported\v6\exp13_v6_large_v3_grpo\ct2_int8_fp16".to_string(),
            port: 18000,
            extra_model_dirs: vec![r"D:\models\extra".to_string()],
        };
        save_voice_engine_config(&home, &config);
        let loaded = load_voice_engine_config(&home);
        assert_eq!(loaded, config);
        let detected = detect_whisper_repo(&home);
        assert_eq!(detected, config.repo_path);
        assert!(!detected.contains("VscodeProject"));
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn start_or_attach_reuses_healthy_shared_instance() {
        let mock = MockHealthServer::start();
        let home = unique_temp("kora-voice-shared-home");
        let manager = VoiceEngineManager::new(home.clone());
        let asr = AsrUrlHandle::new("http://127.0.0.1:9".to_string());
        let status = manager
            .start(
                StartVoiceEngineRequest {
                    model_path: String::new(),
                    repo_path: String::new(),
                    port: Some(mock.port),
                },
                &asr,
            )
            .expect("attach shared");
        assert!(status.running, "{status:?}");
        assert!(status.shared_instance, "{status:?}");
        assert!(!status.managed_by_self, "{status:?}");
        assert!(status.pid.is_none(), "{status:?}");
        assert_eq!(asr.get(), format!("http://127.0.0.1:{}", mock.port));

        let stopped = manager.stop();
        assert!(!stopped.managed_by_self, "{stopped:?}");
        assert!(stopped.pid.is_none(), "{stopped:?}");
        assert!(
            mock.still_healthy(),
            "stop() must not kill a shared WhisperFlow instance"
        );

        drop(manager);
        assert!(
            mock.still_healthy(),
            "dropping the manager must not kill a shared instance"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    struct MockHealthServer {
        port: u16,
        shutdown: Arc<AtomicBool>,
        thread: Option<thread::JoinHandle<()>>,
    }

    impl MockHealthServer {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock health");
            listener
                .set_nonblocking(true)
                .expect("nonblocking mock health");
            let port = listener.local_addr().expect("mock addr").port();
            let shutdown = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&shutdown);
            let thread = thread::spawn(move || {
                while !flag.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let mut buf = [0_u8; 1024];
                            let _ = stream.read(&mut buf);
                            let body = r#"{"loaded":true,"model":"v6-large-v3-pro"}"#;
                            let response = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = stream.write_all(response.as_bytes());
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                port,
                shutdown,
                thread: Some(thread),
            }
        }

        fn still_healthy(&self) -> bool {
            probe_local_asr_health(self.port).is_some()
        }
    }

    impl Drop for MockHealthServer {
        fn drop(&mut self) {
            self.shutdown.store(true, Ordering::Relaxed);
            let _ = std::net::TcpStream::connect(("127.0.0.1", self.port));
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn unique_temp(prefix: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "{prefix}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn write_model_bin(dir: &Path, bytes: usize) {
        std::fs::create_dir_all(dir).expect("model dir");
        std::fs::write(dir.join("model.bin"), vec![0_u8; bytes]).expect("model.bin");
    }
}
