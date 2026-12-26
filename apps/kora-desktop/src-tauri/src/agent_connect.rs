//! One-click MCP client connect / disconnect and User PATH registration.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// Detected or configured MCP client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentClientInfo {
    pub id: String,
    pub name: String,
    pub config_path: String,
    /// `"connected"` | `"available"` | `"not_found"`.
    pub status: String,
    pub command_in_use: Option<String>,
    pub has_space_warning: bool,
}

const KORA_SKILL_MD: &str = include_str!("../../../../skills/kora/SKILL.md");

/// Result of writing `mcpServers.kora` into a client config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentConnectResult {
    pub client: AgentClientInfo,
    pub backup_path: Option<String>,
    pub command_written: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_installed_path: Option<String>,
}

/// Result of appending a directory to the Windows User `PATH`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathRegisterResult {
    pub added: bool,
    pub already_present: bool,
    pub directory: String,
    pub message: String,
}

struct ClientSpec {
    id: &'static str,
    name: &'static str,
    kind: ConfigKind,
    skill_rel_path: Option<&'static [&'static str]>,
}

enum ConfigKind {
    UserProfile(&'static [&'static str]),
    AppData(&'static [&'static str]),
}

const CLIENTS: &[ClientSpec] = &[
    ClientSpec {
        id: "cursor",
        name: "Cursor",
        kind: ConfigKind::UserProfile(&[".cursor", "mcp.json"]),
        skill_rel_path: Some(&[".cursor", "skills", "kora", "SKILL.md"]),
    },
    ClientSpec {
        id: "claude_desktop",
        name: "Claude Desktop",
        kind: ConfigKind::AppData(&["Claude", "claude_desktop_config.json"]),
        skill_rel_path: None,
    },
    ClientSpec {
        id: "claude_code",
        name: "Claude Code",
        kind: ConfigKind::UserProfile(&[".claude.json"]),
        skill_rel_path: Some(&[".claude", "skills", "kora", "SKILL.md"]),
    },
    ClientSpec {
        id: "windsurf",
        name: "Windsurf",
        kind: ConfigKind::UserProfile(&[".codeium", "windsurf", "mcp_config.json"]),
        skill_rel_path: None,
    },
    ClientSpec {
        id: "antigravity",
        name: "Antigravity",
        kind: ConfigKind::UserProfile(&[".gemini", "antigravity", "mcp_config.json"]),
        skill_rel_path: Some(&[".gemini", "config", "skills", "kora", "SKILL.md"]),
    },
];

/// Prefer a PATH-safe `kora-mcp` command when possible; otherwise a cleaned absolute path.
#[must_use]
pub fn resolve_best_mcp_command(mcp_exe_path: &str) -> String {
    resolve_best_mcp_command_with(
        mcp_exe_path,
        is_kora_mcp_on_path(),
        mcp_dir_registered_in_user_path(mcp_exe_path),
    )
}

#[must_use]
fn resolve_best_mcp_command_with(
    mcp_exe_path: &str,
    on_path: bool,
    dir_registered: bool,
) -> String {
    let cleaned = strip_extended_prefix(mcp_exe_path);
    // Prefer an existing space-free absolute binary path so already-open GUI hosts
    // (Cursor, Claude, Antigravity) launch Kora immediately without needing PATH reload.
    if !cleaned.is_empty() && !cleaned.contains(' ') && Path::new(&cleaned).is_file() {
        return cleaned;
    }
    if on_path || (cleaned.contains(' ') && dir_registered) {
        "kora-mcp".to_string()
    } else {
        cleaned
    }
}

fn command_is_runnable(command: &str) -> bool {
    let cleaned = strip_extended_prefix(command.trim());
    if cleaned.is_empty() {
        return false;
    }
    let lower = cleaned.to_ascii_lowercase();
    if lower == "kora-mcp" || lower == "kora-mcp.exe" {
        return is_kora_mcp_on_path();
    }
    Path::new(&cleaned).is_file()
}

/// True when `command` is a filesystem path that contains whitespace.
#[must_use]
pub fn command_has_space_warning(command: &str) -> bool {
    let cleaned = strip_extended_prefix(command);
    cleaned.contains(' ')
}

/// List the five standard MCP clients and their Kora connection status.
#[must_use]
pub fn list_clients(mcp_exe_path: &str) -> Vec<AgentClientInfo> {
    let fallback = resolve_best_mcp_command(mcp_exe_path);
    CLIENTS
        .iter()
        .map(|spec| inspect_client(spec, &fallback))
        .collect()
}

/// Non-destructively merge `mcpServers.kora` into the named client's config.
pub fn connect_client(
    client_id: &str,
    mcp_exe_path: &str,
    kora_home: &str,
) -> Result<AgentConnectResult, String> {
    let spec = find_spec(client_id)?;
    let command = resolve_best_mcp_command(mcp_exe_path);
    let config_path = spec.config_path();
    let backup_path = connect_client_at(&config_path, &command, kora_home)?;
    let skill_installed_path = match spec.skill_rel_path {
        Some(parts) => Some(install_skill_at(&join_parts(user_profile(), parts))?),
        None => None,
    };
    Ok(AgentConnectResult {
        client: inspect_client(spec, &command),
        backup_path,
        command_written: command,
        skill_installed_path,
    })
}

/// Write the embedded Kora skill to `path`, creating parent directories.
pub fn install_skill_at(path: &Path) -> Result<String, String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("failed to create {}: {err}", parent.display()))?;
        }
    }
    atomic_write(path, KORA_SKILL_MD)?;
    Ok(strip_extended_prefix(&path.display().to_string()))
}

/// Remove only `mcpServers.kora` from the named client's config.
pub fn disconnect_client(client_id: &str, mcp_exe_path: &str) -> Result<AgentClientInfo, String> {
    let spec = find_spec(client_id)?;
    disconnect_client_at(&spec.config_path())?;
    Ok(inspect_client(
        spec,
        &resolve_best_mcp_command(mcp_exe_path),
    ))
}

/// Insert / update `mcpServers.kora` without touching sibling keys.
pub fn connect_client_at(
    config_path: &Path,
    command: &str,
    kora_home: &str,
) -> Result<Option<String>, String> {
    if let Some(parent) = config_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("failed to create {}: {err}", parent.display()))?;
        }
    }

    let mut backup_path = None;
    let mut root = if config_path.is_file() {
        let raw = std::fs::read_to_string(config_path)
            .map_err(|err| format!("failed to read {}: {err}", config_path.display()))?;
        let parsed: Value = serde_json::from_str(&raw).map_err(|err| {
            format!(
                "invalid JSON in {}; refusing to overwrite: {err}",
                config_path.display()
            )
        })?;
        if !parsed.is_object() {
            return Err(format!(
                "{} must contain a JSON object; refusing to overwrite",
                config_path.display()
            ));
        }
        let bak = backup_path_for(config_path);
        std::fs::copy(config_path, &bak)
            .map_err(|err| format!("failed to write backup {}: {err}", bak.display()))?;
        backup_path = Some(bak.display().to_string());
        parsed
    } else {
        json!({})
    };

    let kora_entry = json!({
        "command": command,
        "args": [],
        "env": { "KORA_HOME": kora_home }
    });
    let Some(object) = root.as_object_mut() else {
        return Err("config root is not an object".to_string());
    };
    match object.get_mut("mcpServers") {
        None => {
            let mut servers = Map::new();
            servers.insert("kora".to_string(), kora_entry);
            object.insert("mcpServers".to_string(), Value::Object(servers));
        }
        Some(Value::Object(servers)) => {
            servers.insert("kora".to_string(), kora_entry);
        }
        Some(_) => {
            return Err(
                "mcpServers must be a JSON object; refusing to overwrite user config".to_string(),
            );
        }
    }

    write_pretty_atomic(config_path, &root)?;
    Ok(backup_path)
}

/// Remove only `mcpServers.kora`, preserving every other key.
pub fn disconnect_client_at(config_path: &Path) -> Result<(), String> {
    if !config_path.is_file() {
        return Err(format!("config not found: {}", config_path.display()));
    }
    let raw = std::fs::read_to_string(config_path)
        .map_err(|err| format!("failed to read {}: {err}", config_path.display()))?;
    let mut root: Value = serde_json::from_str(&raw).map_err(|err| {
        format!(
            "invalid JSON in {}; refusing to overwrite: {err}",
            config_path.display()
        )
    })?;
    let Some(object) = root.as_object_mut() else {
        return Err(format!(
            "{} must contain a JSON object; refusing to overwrite",
            config_path.display()
        ));
    };
    match object.get_mut("mcpServers") {
        Some(Value::Object(servers)) => {
            servers.remove("kora");
        }
        Some(_) => {
            return Err("mcpServers must be a JSON object; refusing to overwrite".to_string());
        }
        None => {}
    }
    write_pretty_atomic(config_path, &root)
}

/// Append `dir` to the Windows User `PATH` without using `setx`.
pub fn register_dir_in_user_path(dir: &Path) -> Result<PathRegisterResult, String> {
    register_dir_in_user_path_impl(dir)
}

#[cfg(windows)]
fn register_dir_in_user_path_impl(dir: &Path) -> Result<PathRegisterResult, String> {
    let directory = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let directory = strip_extended_prefix(&directory.display().to_string());
    let current = read_user_path()?;
    if path_list_contains_dir(&current, Path::new(&directory)) {
        return Ok(PathRegisterResult {
            added: false,
            already_present: true,
            directory: directory.clone(),
            message: format!("{directory} is already on the User PATH"),
        });
    }
    let mut next = current.trim_end_matches(';').to_string();
    if !next.is_empty() {
        next.push(';');
    }
    next.push_str(&directory);
    set_user_path(&next)?;
    Ok(PathRegisterResult {
        added: true,
        already_present: false,
        directory: directory.clone(),
        message: format!("Added {directory} to the User PATH"),
    })
}

#[cfg(not(windows))]
fn register_dir_in_user_path_impl(dir: &Path) -> Result<PathRegisterResult, String> {
    Err(format!(
        "User PATH registration is only supported on Windows ({})",
        dir.display()
    ))
}

fn find_spec(client_id: &str) -> Result<&'static ClientSpec, String> {
    CLIENTS
        .iter()
        .find(|spec| spec.id == client_id)
        .ok_or_else(|| format!("unknown MCP client: {client_id}"))
}

fn inspect_client(spec: &ClientSpec, fallback_command: &str) -> AgentClientInfo {
    status_from_config(spec.id, spec.name, &spec.config_path(), fallback_command)
}

fn status_from_config(
    id: &str,
    name: &str,
    config_path: &Path,
    fallback_command: &str,
) -> AgentClientInfo {
    let config_path_str = config_path.display().to_string();
    if !config_path.is_file() {
        return AgentClientInfo {
            id: id.to_string(),
            name: name.to_string(),
            config_path: config_path_str,
            status: "not_found".to_string(),
            command_in_use: None,
            has_space_warning: command_has_space_warning(fallback_command),
        };
    }
    match read_kora_command(config_path) {
        Ok(Some(command)) => {
            let runnable = command_is_runnable(&command);
            AgentClientInfo {
                id: id.to_string(),
                name: name.to_string(),
                config_path: config_path_str,
                status: if runnable { "connected" } else { "available" }.to_string(),
                has_space_warning: command_has_space_warning(&command),
                command_in_use: Some(command),
            }
        }
        Ok(None) | Err(_) => AgentClientInfo {
            id: id.to_string(),
            name: name.to_string(),
            config_path: config_path_str,
            status: "available".to_string(),
            command_in_use: None,
            has_space_warning: command_has_space_warning(fallback_command),
        },
    }
}

fn read_kora_command(config_path: &Path) -> Result<Option<String>, String> {
    let raw = std::fs::read_to_string(config_path)
        .map_err(|err| format!("failed to read {}: {err}", config_path.display()))?;
    let value: Value = serde_json::from_str(&raw).map_err(|err| err.to_string())?;
    Ok(value
        .get("mcpServers")
        .and_then(|servers| servers.get("kora"))
        .and_then(|kora| kora.get("command"))
        .and_then(Value::as_str)
        .map(str::to_string))
}

impl ClientSpec {
    fn config_path(&self) -> PathBuf {
        match self.kind {
            ConfigKind::UserProfile(parts) => join_parts(user_profile(), parts),
            ConfigKind::AppData(parts) => join_parts(app_data(), parts),
        }
    }
}

fn user_profile() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn app_data() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| user_profile().join("AppData").join("Roaming"))
}

fn join_parts(root: PathBuf, parts: &[&str]) -> PathBuf {
    parts.iter().fold(root, |acc, part| acc.join(part))
}

fn strip_extended_prefix(path: &str) -> String {
    path.strip_prefix(r"\\?\").unwrap_or(path).to_string()
}

fn backup_path_for(path: &Path) -> PathBuf {
    let mut raw = path.as_os_str().to_os_string();
    raw.push(".kora.bak");
    PathBuf::from(raw)
}

fn tmp_path_for(path: &Path) -> PathBuf {
    let mut raw = path.as_os_str().to_os_string();
    raw.push(".tmp");
    PathBuf::from(raw)
}

fn write_pretty_atomic(path: &Path, value: &Value) -> Result<(), String> {
    let mut body = serde_json::to_string_pretty(value)
        .map_err(|err| format!("failed to serialize config: {err}"))?;
    if !body.ends_with('\n') {
        body.push('\n');
    }
    atomic_write(path, &body)
}

fn atomic_write(path: &Path, contents: &str) -> Result<(), String> {
    let tmp = tmp_path_for(path);
    std::fs::write(&tmp, contents)
        .map_err(|err| format!("failed to write {}: {err}", tmp.display()))?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(_) if path.exists() => {
            std::fs::remove_file(path).map_err(|err| {
                let _ = std::fs::remove_file(&tmp);
                format!("failed to replace {}: {err}", path.display())
            })?;
            std::fs::rename(&tmp, path)
                .map_err(|err| format!("failed to install {}: {err}", path.display()))
        }
        Err(err) => {
            let _ = std::fs::remove_file(&tmp);
            Err(format!("failed to install {}: {err}", path.display()))
        }
    }
}

fn is_kora_mcp_on_path() -> bool {
    let Ok(path) = std::env::var("PATH") else {
        return false;
    };
    std::env::split_paths(&path)
        .any(|dir| dir.join("kora-mcp.exe").is_file() || dir.join("kora-mcp").is_file())
}

fn mcp_dir_registered_in_user_path(mcp_exe_path: &str) -> bool {
    let cleaned = strip_extended_prefix(mcp_exe_path);
    if !cleaned.contains(' ') {
        return false;
    }
    let Some(parent) = Path::new(&cleaned).parent() else {
        return false;
    };
    if parent.as_os_str().is_empty() {
        return false;
    }
    read_user_path()
        .map(|value| path_list_contains_dir(&value, parent))
        .unwrap_or(false)
}

fn path_list_contains_dir(path_value: &str, dir: &Path) -> bool {
    let target = normalize_path_for_compare(dir);
    path_value.split(';').any(|entry| {
        let entry = entry.trim();
        !entry.is_empty() && normalize_path_for_compare(Path::new(entry)) == target
    })
}

fn normalize_path_for_compare(path: &Path) -> String {
    strip_extended_prefix(&path.to_string_lossy())
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase()
}

#[cfg(windows)]
fn read_user_path() -> Result<String, String> {
    let stdout = hidden_powershell("[Environment]::GetEnvironmentVariable('Path', 'User')")?;
    Ok(stdout.trim().to_string())
}

#[cfg(not(windows))]
fn read_user_path() -> Result<String, String> {
    Ok(String::new())
}

#[cfg(windows)]
fn set_user_path(value: &str) -> Result<(), String> {
    let quoted = powershell_single_quote(value);
    let script = format!("[Environment]::SetEnvironmentVariable('Path', {quoted}, 'User')");
    let _ = hidden_powershell(&script)?;
    Ok(())
}

#[cfg(windows)]
fn powershell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

#[cfg(windows)]
fn hidden_powershell(command: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            command,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|err| format!("failed to run PowerShell: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("PowerShell failed: {}", stderr.trim()));
    }
    String::from_utf8(output.stdout)
        .map_err(|err| format!("PowerShell stdout was not UTF-8: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "kora-agent-connect-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn merge_preserves_siblings_and_writes_backup() {
        let dir = unique_temp();
        let config = dir.join(".claude.json");
        let original = json!({
            "theme": "dark",
            "numStartups": 42,
            "mcpServers": {
                "magpie-artifacts": {
                    "command": "npx",
                    "args": ["-y", "@magpie/mcp"]
                }
            }
        });
        std::fs::write(&config, serde_json::to_string_pretty(&original).unwrap()).unwrap();

        let backup =
            connect_client_at(&config, r"C:\Kora\kora-mcp.exe", r"D:\kora_data").expect("connect");
        let backup = backup.expect("backup path");
        assert!(Path::new(&backup).is_file(), "missing {backup}");
        let backup_value: Value =
            serde_json::from_str(&std::fs::read_to_string(&backup).unwrap()).unwrap();
        assert_eq!(backup_value["theme"], "dark");
        assert_eq!(
            backup_value["mcpServers"]["magpie-artifacts"]["command"],
            "npx"
        );
        assert!(backup_value["mcpServers"].get("kora").is_none());

        let merged: Value =
            serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(merged["theme"], "dark");
        assert_eq!(merged["numStartups"], 42);
        assert_eq!(merged["mcpServers"]["magpie-artifacts"]["command"], "npx");
        assert_eq!(
            merged["mcpServers"]["kora"]["command"],
            r"C:\Kora\kora-mcp.exe"
        );
        assert_eq!(merged["mcpServers"]["kora"]["args"], json!([]));
        assert_eq!(
            merged["mcpServers"]["kora"]["env"]["KORA_HOME"],
            r"D:\kora_data"
        );

        let invalid = dir.join("broken.json");
        std::fs::write(&invalid, "not-json").unwrap();
        let err = connect_client_at(&invalid, "kora-mcp", r"D:\kora_data").unwrap_err();
        assert!(err.contains("invalid JSON"), "{err}");
        assert_eq!(std::fs::read_to_string(&invalid).unwrap(), "not-json");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disconnect_removes_only_kora_entry() {
        let dir = unique_temp();
        let config = dir.join("mcp.json");
        std::fs::write(
            &config,
            serde_json::to_string_pretty(&json!({
                "theme": "system",
                "mcpServers": {
                    "magpie-artifacts": { "command": "npx" },
                    "kora": {
                        "command": "kora-mcp",
                        "args": [],
                        "env": { "KORA_HOME": r"D:\kora_data" }
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        disconnect_client_at(&config).expect("disconnect");
        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(value["theme"], "system");
        assert_eq!(value["mcpServers"]["magpie-artifacts"]["command"], "npx");
        assert!(value["mcpServers"].get("kora").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn space_in_path_sets_warning() {
        assert!(command_has_space_warning(
            r"C:\Program Files\Kora\kora-mcp.exe"
        ));
        assert!(!command_has_space_warning("kora-mcp"));
        assert!(!command_has_space_warning(r"C:\Kora\kora-mcp.exe"));
        assert_eq!(
            resolve_best_mcp_command_with(r"\\?\C:\Kora\kora-mcp.exe", false, false),
            r"C:\Kora\kora-mcp.exe"
        );
        assert_eq!(
            resolve_best_mcp_command_with(r"C:\Program Files\Kora\kora-mcp.exe", false, true),
            "kora-mcp"
        );
        assert_eq!(
            resolve_best_mcp_command_with(r"C:\Kora\kora-mcp.exe", true, false),
            "kora-mcp"
        );

        let dir = unique_temp();
        let config = dir.join("mcp.json");
        let spaced_dir = dir.join("Program Files").join("Kora");
        std::fs::create_dir_all(&spaced_dir).unwrap();
        let spaced_exe = spaced_dir.join("kora-mcp.exe");
        std::fs::write(&spaced_exe, b"bin").unwrap();
        let spaced = spaced_exe.display().to_string();
        connect_client_at(&config, &spaced, r"D:\kora_data").unwrap();
        let info = status_from_config("cursor", "Cursor", &config, "kora-mcp");
        assert_eq!(info.status, "connected");
        assert!(info.has_space_warning);

        // A missing binary path must be reported as available (needs repair), not connected.
        let missing = dir.join("missing-kora-mcp.exe").display().to_string();
        connect_client_at(&config, &missing, r"D:\kora_data").unwrap();
        let broken = status_from_config("cursor", "Cursor", &config, "kora-mcp");
        assert_eq!(broken.status, "available");

        // An existing space-free binary path is preferred over bare "kora-mcp".
        let clean_exe = dir.join("kora-mcp.exe");
        std::fs::write(&clean_exe, b"bin").unwrap();
        let clean_path = clean_exe.display().to_string();
        assert_eq!(
            resolve_best_mcp_command_with(&clean_path, true, true),
            clean_path
        );
        assert_eq!(info.command_in_use.as_deref(), Some(spaced.as_str()));
        assert!(info.has_space_warning, "{info:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_skill_at_writes_embedded_v3_skill() {
        let dir = unique_temp();
        let skill = dir.join("skills").join("kora").join("SKILL.md");
        let installed = install_skill_at(&skill).expect("install skill");
        assert_eq!(Path::new(&installed), skill.as_path());
        let body = std::fs::read_to_string(&skill).expect("read skill");
        assert_eq!(body, KORA_SKILL_MD);
        assert!(body.contains("kora_context"), "{body}");
        assert!(body.contains("kora_remember"), "{body}");
        assert!(!body.contains("kora_briefing"), "{body}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
