//! One-click MCP client connect / disconnect and User PATH registration.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use toml_edit::{value, Array, DocumentMut, Item, Table};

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
    /// `"json"` | `"toml"` | `"opencode_json"`.
    #[serde(default)]
    pub config_format: String,
    /// `"synced"` | `"outdated"` | `"missing"` | `"unsupported"`.
    #[serde(default)]
    pub skill_status: String,
    #[serde(default)]
    pub skill_path: Option<String>,
    #[serde(default)]
    pub post_connect_hint: Option<String>,
}

const KORA_SKILL_MD: &str = include_str!("../../../../skills/kora/SKILL.md");

/// Result of writing Kora into a client config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentConnectResult {
    pub client: AgentClientInfo,
    pub backup_path: Option<String>,
    pub command_written: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_installed_path: Option<String>,
}

/// Result of refreshing drifted `SKILL.md` files for connected clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSyncReport {
    pub updated_clients: Vec<String>,
    pub paths_written: Vec<String>,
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
    format: ConfigFormat,
    skill_rel_paths: &'static [&'static [&'static str]],
    post_connect_hint: Option<&'static str>,
}

enum ConfigKind {
    UserProfile(&'static [&'static str]),
    AppData(&'static [&'static str]),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfigFormat {
    StandardJson,
    WorkBuddyJson,
    CodexToml,
    OpenCodeJson,
}

impl ConfigFormat {
    fn as_str(self) -> &'static str {
        match self {
            Self::StandardJson | Self::WorkBuddyJson => "json",
            Self::CodexToml => "toml",
            Self::OpenCodeJson => "opencode_json",
        }
    }
}

const CLIENTS: &[ClientSpec] = &[
    ClientSpec {
        id: "cursor",
        name: "Cursor",
        kind: ConfigKind::UserProfile(&[".cursor", "mcp.json"]),
        format: ConfigFormat::StandardJson,
        skill_rel_paths: &[&[".cursor", "skills", "kora", "SKILL.md"]],
        post_connect_hint: None,
    },
    ClientSpec {
        id: "claude_code",
        name: "Claude Code",
        kind: ConfigKind::UserProfile(&[".claude.json"]),
        format: ConfigFormat::StandardJson,
        skill_rel_paths: &[&[".claude", "skills", "kora", "SKILL.md"]],
        post_connect_hint: None,
    },
    ClientSpec {
        id: "codex",
        name: "Codex",
        kind: ConfigKind::UserProfile(&[".codex", "config.toml"]),
        format: ConfigFormat::CodexToml,
        skill_rel_paths: &[
            &[".codex", "skills", "kora", "SKILL.md"],
            &[".agents", "skills", "kora", "SKILL.md"],
        ],
        post_connect_hint: Some("codex_reload"),
    },
    ClientSpec {
        id: "workbuddy",
        name: "WorkBuddy",
        kind: ConfigKind::UserProfile(&[".workbuddy", "mcp.json"]),
        format: ConfigFormat::WorkBuddyJson,
        skill_rel_paths: &[&[".workbuddy", "skills", "kora", "SKILL.md"]],
        post_connect_hint: Some("workbuddy_trust"),
    },
    ClientSpec {
        id: "opencode",
        name: "OpenCode",
        kind: ConfigKind::UserProfile(&[".config", "opencode", "opencode.json"]),
        format: ConfigFormat::OpenCodeJson,
        skill_rel_paths: &[&[".config", "opencode", "skills", "kora", "SKILL.md"]],
        post_connect_hint: Some("opencode_reload"),
    },
    ClientSpec {
        id: "antigravity",
        name: "Antigravity",
        kind: ConfigKind::UserProfile(&[".gemini", "antigravity", "mcp_config.json"]),
        format: ConfigFormat::StandardJson,
        skill_rel_paths: &[&[".gemini", "config", "skills", "kora", "SKILL.md"]],
        post_connect_hint: None,
    },
    ClientSpec {
        id: "claude_desktop",
        name: "Claude Desktop",
        kind: ConfigKind::AppData(&["Claude", "claude_desktop_config.json"]),
        format: ConfigFormat::StandardJson,
        skill_rel_paths: &[],
        post_connect_hint: None,
    },
    ClientSpec {
        id: "windsurf",
        name: "Windsurf",
        kind: ConfigKind::UserProfile(&[".codeium", "windsurf", "mcp_config.json"]),
        format: ConfigFormat::StandardJson,
        skill_rel_paths: &[],
        post_connect_hint: None,
    },
    ClientSpec {
        id: "qoder",
        name: "Qoder",
        kind: ConfigKind::UserProfile(&[".qoder", "settings.json"]),
        format: ConfigFormat::StandardJson,
        skill_rel_paths: &[&[".qoder", "skills", "kora", "SKILL.md"]],
        post_connect_hint: None,
    },
    ClientSpec {
        id: "trae",
        name: "Trae",
        kind: ConfigKind::UserProfile(&[".trae", "mcp.json"]),
        format: ConfigFormat::StandardJson,
        skill_rel_paths: &[&[".trae", "skills", "kora", "SKILL.md"]],
        post_connect_hint: None,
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

/// List the ten supported MCP clients and their Kora connection status.
#[must_use]
pub fn list_clients(mcp_exe_path: &str) -> Vec<AgentClientInfo> {
    let fallback = resolve_best_mcp_command(mcp_exe_path);
    CLIENTS
        .iter()
        .map(|spec| inspect_client(spec, &fallback))
        .collect()
}

/// Non-destructively merge Kora into the named client's config and install skills.
pub fn connect_client(
    client_id: &str,
    mcp_exe_path: &str,
    kora_home: &str,
) -> Result<AgentConnectResult, String> {
    let spec = find_spec(client_id)?;
    let command = resolve_best_mcp_command(mcp_exe_path);
    let config_path = spec.config_path();
    let backup_path = if spec.format == ConfigFormat::StandardJson {
        connect_client_at(&config_path, &command, kora_home)?
    } else {
        connect_client_at_format(&config_path, spec.format, &command, kora_home)?
    };
    let skill_installed_path = install_skills_for(spec)?;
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

/// Refresh `SKILL.md` for every connected client whose skill is outdated or missing.
pub fn sync_all_connected_skills(mcp_exe_path: &str) -> Result<SkillSyncReport, String> {
    let mut updated_clients = Vec::new();
    let mut paths_written = Vec::new();
    for spec in CLIENTS {
        let info = inspect_client(spec, &resolve_best_mcp_command(mcp_exe_path));
        if info.status != "connected" {
            continue;
        }
        if info.skill_status != "outdated" && info.skill_status != "missing" {
            continue;
        }
        let written = install_all_skill_paths(spec)?;
        if written.is_empty() {
            continue;
        }
        updated_clients.push(spec.id.to_string());
        paths_written.extend(written);
    }
    Ok(SkillSyncReport {
        updated_clients,
        paths_written,
    })
}

/// Remove only the Kora MCP entry from the named client's config.
pub fn disconnect_client(client_id: &str, mcp_exe_path: &str) -> Result<AgentClientInfo, String> {
    let spec = find_spec(client_id)?;
    if spec.format == ConfigFormat::StandardJson {
        disconnect_client_at(&spec.config_path())?;
    } else {
        disconnect_client_at_format(&spec.config_path(), spec.format)?;
    }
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
    connect_client_at_format(config_path, ConfigFormat::StandardJson, command, kora_home)
}

/// Remove only `mcpServers.kora`, preserving every other key.
pub fn disconnect_client_at(config_path: &Path) -> Result<(), String> {
    disconnect_client_at_format(config_path, ConfigFormat::StandardJson)
}

fn connect_client_at_format(
    config_path: &Path,
    format: ConfigFormat,
    command: &str,
    kora_home: &str,
) -> Result<Option<String>, String> {
    ensure_parent_dir(config_path)?;
    match format {
        ConfigFormat::StandardJson => {
            connect_standard_json(config_path, command, kora_home, false)
        }
        ConfigFormat::WorkBuddyJson => {
            connect_standard_json(config_path, command, kora_home, true)
        }
        ConfigFormat::CodexToml => connect_codex_toml(config_path, command, kora_home),
        ConfigFormat::OpenCodeJson => connect_opencode_json(config_path, command, kora_home),
    }
}

fn disconnect_client_at_format(config_path: &Path, format: ConfigFormat) -> Result<(), String> {
    match format {
        ConfigFormat::StandardJson | ConfigFormat::WorkBuddyJson => {
            disconnect_standard_json(config_path)
        }
        ConfigFormat::CodexToml => disconnect_codex_toml(config_path),
        ConfigFormat::OpenCodeJson => disconnect_opencode_json(config_path),
    }
}

fn connect_standard_json(
    config_path: &Path,
    command: &str,
    kora_home: &str,
    workbuddy: bool,
) -> Result<Option<String>, String> {
    let (mut root, backup_path) = load_json_object_for_write(config_path)?;
    let kora_entry = if workbuddy {
        json!({
            "type": "stdio",
            "command": command,
            "args": [],
            "env": { "KORA_HOME": kora_home }
        })
    } else {
        json!({
            "command": command,
            "args": [],
            "env": { "KORA_HOME": kora_home }
        })
    };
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

fn disconnect_standard_json(config_path: &Path) -> Result<(), String> {
    let mut root = load_json_object_for_disconnect(config_path)?;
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

fn connect_codex_toml(
    config_path: &Path,
    command: &str,
    kora_home: &str,
) -> Result<Option<String>, String> {
    let (mut doc, backup_path) = load_toml_for_write(config_path)?;
    ensure_mcp_servers_table(&mut doc)?;
    let mcp_servers = doc
        .get_mut("mcp_servers")
        .and_then(Item::as_table_mut)
        .ok_or_else(|| {
            "mcp_servers must be a TOML table; refusing to overwrite user config".to_string()
        })?;

    let mut kora = Table::new();
    kora["command"] = value(command);
    kora["args"] = value(Array::new());
    let mut env = Table::new();
    env["KORA_HOME"] = value(kora_home);
    kora["env"] = Item::Table(env);
    mcp_servers["kora"] = Item::Table(kora);

    write_toml_atomic(config_path, &doc)?;
    Ok(backup_path)
}

fn disconnect_codex_toml(config_path: &Path) -> Result<(), String> {
    if !config_path.is_file() {
        return Err(format!("config not found: {}", config_path.display()));
    }
    let mut doc = load_toml_document(config_path)?;
    if let Some(item) = doc.get_mut("mcp_servers") {
        let Some(servers) = item.as_table_mut() else {
            return Err("mcp_servers must be a TOML table; refusing to overwrite".to_string());
        };
        servers.remove("kora");
    }
    write_toml_atomic(config_path, &doc)
}

fn connect_opencode_json(
    config_path: &Path,
    command: &str,
    kora_home: &str,
) -> Result<Option<String>, String> {
    let (mut root, backup_path) = load_json_object_for_write(config_path)?;
    let kora_entry = json!({
        "type": "local",
        "command": [command],
        "environment": { "KORA_HOME": kora_home }
    });
    let Some(object) = root.as_object_mut() else {
        return Err("config root is not an object".to_string());
    };
    match object.get_mut("mcp") {
        None => {
            let mut mcp = Map::new();
            mcp.insert("kora".to_string(), kora_entry);
            object.insert("mcp".to_string(), Value::Object(mcp));
        }
        Some(Value::Object(mcp)) => match mcp.get("servers") {
            Some(Value::Object(_)) => {
                let Some(Value::Object(servers)) = mcp.get_mut("servers") else {
                    return Err(
                        "mcp.servers must be a JSON object; refusing to overwrite user config"
                            .to_string(),
                    );
                };
                servers.insert("kora".to_string(), kora_entry);
            }
            Some(_) => {
                return Err(
                    "mcp.servers must be a JSON object; refusing to overwrite user config"
                        .to_string(),
                );
            }
            None => {
                mcp.insert("kora".to_string(), kora_entry);
            }
        },
        Some(_) => {
            return Err("mcp must be a JSON object; refusing to overwrite user config".to_string());
        }
    }
    write_pretty_atomic(config_path, &root)?;
    Ok(backup_path)
}

fn disconnect_opencode_json(config_path: &Path) -> Result<(), String> {
    let mut root = load_json_object_for_disconnect(config_path)?;
    let Some(object) = root.as_object_mut() else {
        return Err(format!(
            "{} must contain a JSON object; refusing to overwrite",
            config_path.display()
        ));
    };
    match object.get_mut("mcp") {
        Some(Value::Object(mcp)) => {
            match mcp.get_mut("servers") {
                Some(Value::Object(servers)) => {
                    servers.remove("kora");
                }
                Some(_) => {
                    return Err("mcp.servers must be a JSON object; refusing to overwrite".to_string());
                }
                None => {}
            }
            mcp.remove("kora");
        }
        Some(_) => {
            return Err("mcp must be a JSON object; refusing to overwrite".to_string());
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
    status_from_spec(spec, fallback_command)
}

fn status_from_spec(spec: &ClientSpec, fallback_command: &str) -> AgentClientInfo {
    let config_path = spec.config_path();
    let mut info = status_from_config_format(
        spec.id,
        spec.name,
        &config_path,
        spec.format,
        fallback_command,
    );
    info.config_format = spec.format.as_str().to_string();
    info.skill_status = skill_status_for_spec(spec);
    info.skill_path = primary_skill_path(spec);
    info.post_connect_hint = spec.post_connect_hint.map(str::to_string);
    info
}

fn status_from_config_format(
    id: &str,
    name: &str,
    config_path: &Path,
    format: ConfigFormat,
    fallback_command: &str,
) -> AgentClientInfo {
    let config_path_str = config_path.display().to_string();
    let blank = AgentClientInfo {
        id: id.to_string(),
        name: name.to_string(),
        config_path: config_path_str.clone(),
        status: "not_found".to_string(),
        command_in_use: None,
        has_space_warning: command_has_space_warning(fallback_command),
        config_format: format.as_str().to_string(),
        skill_status: "unsupported".to_string(),
        skill_path: None,
        post_connect_hint: None,
    };
    if !config_path.is_file() {
        return blank;
    }
    match read_kora_command(config_path, format) {
        Ok(Some(command)) => {
            let runnable = command_is_runnable(&command);
            AgentClientInfo {
                status: if runnable { "connected" } else { "available" }.to_string(),
                has_space_warning: command_has_space_warning(&command),
                command_in_use: Some(command),
                ..blank
            }
        }
        Ok(None) | Err(_) => AgentClientInfo {
            status: "available".to_string(),
            command_in_use: None,
            has_space_warning: command_has_space_warning(fallback_command),
            ..blank
        },
    }
}

fn read_kora_command(config_path: &Path, format: ConfigFormat) -> Result<Option<String>, String> {
    let raw = std::fs::read_to_string(config_path)
        .map_err(|err| format!("failed to read {}: {err}", config_path.display()))?;
    match format {
        ConfigFormat::StandardJson | ConfigFormat::WorkBuddyJson => {
            let value: Value = serde_json::from_str(&raw).map_err(|err| err.to_string())?;
            Ok(value
                .get("mcpServers")
                .and_then(|servers| servers.get("kora"))
                .and_then(|kora| kora.get("command"))
                .and_then(Value::as_str)
                .map(str::to_string))
        }
        ConfigFormat::CodexToml => {
            let doc = raw
                .parse::<DocumentMut>()
                .map_err(|err| err.to_string())?;
            Ok(doc
                .get("mcp_servers")
                .and_then(Item::as_table)
                .and_then(|servers| servers.get("kora"))
                .and_then(Item::as_table)
                .and_then(|kora| kora.get("command"))
                .and_then(Item::as_str)
                .map(str::to_string))
        }
        ConfigFormat::OpenCodeJson => {
            let value: Value = serde_json::from_str(&raw).map_err(|err| err.to_string())?;
            Ok(opencode_kora_command(&value))
        }
    }
}

fn opencode_kora_command(root: &Value) -> Option<String> {
    let mcp = root.get("mcp")?;
    extract_opencode_command(mcp.get("servers").and_then(|servers| servers.get("kora")))
        .or_else(|| extract_opencode_command(mcp.get("kora")))
}

fn extract_opencode_command(entry: Option<&Value>) -> Option<String> {
    let command = entry?.get("command")?;
    let items = command.as_array()?;
    items.first()?.as_str().map(str::to_string)
}

fn skill_status_for_spec(spec: &ClientSpec) -> String {
    if spec.skill_rel_paths.is_empty() {
        return "unsupported".to_string();
    }
    let paths: Vec<PathBuf> = spec
        .skill_rel_paths
        .iter()
        .map(|parts| join_parts(user_profile(), parts))
        .collect();
    skill_status_for_paths(&paths)
}

fn skill_status_for_paths(paths: &[PathBuf]) -> String {
    if paths.is_empty() {
        return "unsupported".to_string();
    }
    let mut saw_outdated = false;
    for path in paths {
        match skill_file_status(path) {
            "missing" => return "missing".to_string(),
            "outdated" => saw_outdated = true,
            _ => {}
        }
    }
    if saw_outdated {
        "outdated".to_string()
    } else {
        "synced".to_string()
    }
}

fn skill_file_status(path: &Path) -> &'static str {
    if !path.is_file() {
        return "missing";
    }
    match std::fs::read(path) {
        Ok(bytes) if bytes == KORA_SKILL_MD.as_bytes() => "synced",
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) if normalize_skill_text(&text) == normalize_skill_text(KORA_SKILL_MD) => {
                "synced"
            }
            _ => "outdated",
        },
        Err(_) => "outdated",
    }
}

fn normalize_skill_text(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn primary_skill_path(spec: &ClientSpec) -> Option<String> {
    spec.skill_rel_paths.first().map(|parts| {
        strip_extended_prefix(&join_parts(user_profile(), parts).display().to_string())
    })
}

fn install_skills_for(spec: &ClientSpec) -> Result<Option<String>, String> {
    let written = install_all_skill_paths(spec)?;
    Ok(written.into_iter().next())
}

fn install_all_skill_paths(spec: &ClientSpec) -> Result<Vec<String>, String> {
    let mut written = Vec::new();
    for parts in spec.skill_rel_paths {
        written.push(install_skill_at(&join_parts(user_profile(), parts))?);
    }
    Ok(written)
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

fn ensure_parent_dir(config_path: &Path) -> Result<(), String> {
    if let Some(parent) = config_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("failed to create {}: {err}", parent.display()))?;
        }
    }
    Ok(())
}

fn load_json_object_for_write(config_path: &Path) -> Result<(Value, Option<String>), String> {
    if config_path.is_file() {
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
        let backup_path = backup_existing(config_path)?;
        Ok((parsed, backup_path))
    } else {
        Ok((json!({}), None))
    }
}

fn load_json_object_for_disconnect(config_path: &Path) -> Result<Value, String> {
    if !config_path.is_file() {
        return Err(format!("config not found: {}", config_path.display()));
    }
    let raw = std::fs::read_to_string(config_path)
        .map_err(|err| format!("failed to read {}: {err}", config_path.display()))?;
    let root: Value = serde_json::from_str(&raw).map_err(|err| {
        format!(
            "invalid JSON in {}; refusing to overwrite: {err}",
            config_path.display()
        )
    })?;
    if !root.is_object() {
        return Err(format!(
            "{} must contain a JSON object; refusing to overwrite",
            config_path.display()
        ));
    }
    Ok(root)
}

fn load_toml_for_write(config_path: &Path) -> Result<(DocumentMut, Option<String>), String> {
    if config_path.is_file() {
        let doc = load_toml_document(config_path)?;
        let backup_path = backup_existing(config_path)?;
        Ok((doc, backup_path))
    } else {
        Ok((DocumentMut::new(), None))
    }
}

fn load_toml_document(config_path: &Path) -> Result<DocumentMut, String> {
    let raw = std::fs::read_to_string(config_path)
        .map_err(|err| format!("failed to read {}: {err}", config_path.display()))?;
    raw.parse::<DocumentMut>().map_err(|err| {
        format!(
            "invalid TOML in {}; refusing to overwrite: {err}",
            config_path.display()
        )
    })
}

fn ensure_mcp_servers_table(doc: &mut DocumentMut) -> Result<(), String> {
    match doc.get("mcp_servers") {
        None => {
            doc["mcp_servers"] = Item::Table(Table::new());
            Ok(())
        }
        Some(item) if item.is_table() => Ok(()),
        Some(_) => Err(
            "mcp_servers must be a TOML table; refusing to overwrite user config".to_string(),
        ),
    }
}

fn backup_existing(config_path: &Path) -> Result<Option<String>, String> {
    let bak = backup_path_for(config_path);
    std::fs::copy(config_path, &bak)
        .map_err(|err| format!("failed to write backup {}: {err}", bak.display()))?;
    Ok(Some(strip_extended_prefix(&bak.display().to_string())))
}

fn write_pretty_atomic(path: &Path, value: &Value) -> Result<(), String> {
    let mut body = serde_json::to_string_pretty(value)
        .map_err(|err| format!("failed to serialize config: {err}"))?;
    if !body.ends_with('\n') {
        body.push('\n');
    }
    atomic_write(path, &body)
}

fn write_toml_atomic(path: &Path, doc: &DocumentMut) -> Result<(), String> {
    let mut body = doc.to_string();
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
        let info = status_from_config_format(
            "cursor",
            "Cursor",
            &config,
            ConfigFormat::StandardJson,
            "kora-mcp",
        );
        assert_eq!(info.status, "connected");
        assert!(info.has_space_warning);

        // A missing binary path must be reported as available (needs repair), not connected.
        let missing = dir.join("missing-kora-mcp.exe").display().to_string();
        connect_client_at(&config, &missing, r"D:\kora_data").unwrap();
        let broken = status_from_config_format(
            "cursor",
            "Cursor",
            &config,
            ConfigFormat::StandardJson,
            "kora-mcp",
        );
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

    #[test]
    fn clients_matrix_covers_ten_hosts() {
        let ids: Vec<&str> = CLIENTS.iter().map(|spec| spec.id).collect();
        assert_eq!(
            ids,
            [
                "cursor",
                "claude_code",
                "codex",
                "workbuddy",
                "opencode",
                "antigravity",
                "claude_desktop",
                "windsurf",
                "qoder",
                "trae",
            ]
        );
        let listed = list_clients("kora-mcp");
        assert_eq!(listed.len(), 10);
        let codex = listed.iter().find(|client| client.id == "codex").unwrap();
        assert_eq!(codex.config_format, "toml");
        assert_eq!(codex.post_connect_hint.as_deref(), Some("codex_reload"));
        let workbuddy = listed
            .iter()
            .find(|client| client.id == "workbuddy")
            .unwrap();
        assert_eq!(workbuddy.config_format, "json");
        assert_eq!(
            workbuddy.post_connect_hint.as_deref(),
            Some("workbuddy_trust")
        );
        let opencode = listed
            .iter()
            .find(|client| client.id == "opencode")
            .unwrap();
        assert_eq!(opencode.config_format, "opencode_json");
        assert_eq!(
            opencode.post_connect_hint.as_deref(),
            Some("opencode_reload")
        );
        let desktop = listed
            .iter()
            .find(|client| client.id == "claude_desktop")
            .unwrap();
        assert_eq!(desktop.skill_status, "unsupported");
        assert!(desktop.skill_path.is_none());
    }

    #[test]
    fn agent_client_info_deserializes_without_new_fields() {
        let raw = r#"{
            "id": "cursor",
            "name": "Cursor",
            "config_path": "mcp.json",
            "status": "available",
            "command_in_use": null,
            "has_space_warning": false
        }"#;
        let info: AgentClientInfo = serde_json::from_str(raw).unwrap();
        assert_eq!(info.config_format, "");
        assert_eq!(info.skill_status, "");
        assert!(info.skill_path.is_none());
        assert!(info.post_connect_hint.is_none());
    }

    #[test]
    fn codex_toml_merge_preserves_comments_and_siblings() {
        let dir = unique_temp();
        let config = dir.join("config.toml");
        let original = r#"# keep this user comment
model = "gpt-5"

[features]
web_search = true

[windows]
wsl = false

[plugins."github@openai-curated"]
enabled = true

[projects."D:/workspace/oss/kora"]
trust_level = "trusted"

[mcp_servers.linear]
command = "npx"
args = ["-y", "linear-mcp"]
"#;
        std::fs::write(&config, original).unwrap();

        let backup = connect_client_at_format(
            &config,
            ConfigFormat::CodexToml,
            r"C:\Kora\kora-mcp.exe",
            r"D:\kora_data",
        )
        .expect("connect toml");
        let backup = backup.expect("backup path");
        assert!(Path::new(&backup).is_file(), "missing {backup}");
        let backup_text = std::fs::read_to_string(&backup).unwrap();
        assert!(backup_text.contains("# keep this user comment"));
        assert!(backup_text.contains("[mcp_servers.linear]"));
        assert!(!backup_text.contains("[mcp_servers.kora]"));

        let merged = std::fs::read_to_string(&config).unwrap();
        assert!(merged.contains("# keep this user comment"), "{merged}");
        assert!(merged.contains("[features]"), "{merged}");
        assert!(merged.contains("web_search = true"), "{merged}");
        assert!(merged.contains("[windows]"), "{merged}");
        assert!(
            merged.contains("[plugins.\"github@openai-curated\"]"),
            "{merged}"
        );
        assert!(
            merged.contains("[projects.\"D:/workspace/oss/kora\"]"),
            "{merged}"
        );
        assert!(merged.contains("[mcp_servers.linear]"), "{merged}");
        assert!(merged.contains("[mcp_servers.kora]"), "{merged}");
        assert!(
            merged.contains(r"C:\Kora\kora-mcp.exe"),
            "{merged}"
        );
        assert!(merged.contains("[mcp_servers.kora.env]"), "{merged}");
        assert!(merged.contains(r"D:\kora_data"), "{merged}");

        let command = read_kora_command(&config, ConfigFormat::CodexToml)
            .expect("inspect")
            .expect("kora command");
        assert_eq!(command, r"C:\Kora\kora-mcp.exe");

        disconnect_client_at_format(&config, ConfigFormat::CodexToml).expect("disconnect toml");
        let disconnected = std::fs::read_to_string(&config).unwrap();
        assert!(disconnected.contains("# keep this user comment"), "{disconnected}");
        assert!(disconnected.contains("[mcp_servers.linear]"), "{disconnected}");
        assert!(
            !disconnected.contains("[mcp_servers.kora]"),
            "{disconnected}"
        );
        assert!(
            read_kora_command(&config, ConfigFormat::CodexToml)
                .expect("inspect after disconnect")
                .is_none()
        );

        let invalid = dir.join("broken.toml");
        std::fs::write(&invalid, "[[[not toml").unwrap();
        let err = connect_client_at_format(
            &invalid,
            ConfigFormat::CodexToml,
            "kora-mcp",
            r"D:\kora_data",
        )
        .unwrap_err();
        assert!(err.contains("invalid TOML"), "{err}");
        assert_eq!(std::fs::read_to_string(&invalid).unwrap(), "[[[not toml");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn workbuddy_json_merge_writes_stdio_and_preserves_siblings() {
        let dir = unique_temp();
        let config = dir.join("mcp.json");
        std::fs::write(
            &config,
            serde_json::to_string_pretty(&json!({
                "theme": "dark",
                "mcpServers": {
                    "other": { "command": "npx", "args": ["-y", "other"] }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        connect_client_at_format(
            &config,
            ConfigFormat::WorkBuddyJson,
            r"C:\Kora\kora-mcp.exe",
            r"D:\kora_data",
        )
        .expect("connect workbuddy");

        let merged: Value =
            serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(merged["theme"], "dark");
        assert_eq!(merged["mcpServers"]["other"]["command"], "npx");
        assert_eq!(merged["mcpServers"]["kora"]["type"], "stdio");
        assert_eq!(
            merged["mcpServers"]["kora"]["command"],
            r"C:\Kora\kora-mcp.exe"
        );
        assert_eq!(merged["mcpServers"]["kora"]["args"], json!([]));
        assert_eq!(
            merged["mcpServers"]["kora"]["env"]["KORA_HOME"],
            r"D:\kora_data"
        );

        let command = read_kora_command(&config, ConfigFormat::WorkBuddyJson)
            .expect("inspect")
            .expect("kora command");
        assert_eq!(command, r"C:\Kora\kora-mcp.exe");

        disconnect_client_at_format(&config, ConfigFormat::WorkBuddyJson).expect("disconnect");
        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(value["mcpServers"]["other"]["command"], "npx");
        assert!(value["mcpServers"].get("kora").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opencode_json_merge_supports_v1_and_v2_layouts() {
        let dir = unique_temp();

        let fresh = dir.join("opencode-fresh.json");
        connect_client_at_format(
            &fresh,
            ConfigFormat::OpenCodeJson,
            r"C:\Kora\kora-mcp.exe",
            r"D:\kora_data",
        )
        .expect("connect fresh");
        let fresh_value: Value =
            serde_json::from_str(&std::fs::read_to_string(&fresh).unwrap()).unwrap();
        assert_eq!(fresh_value["mcp"]["kora"]["type"], "local");
        assert_eq!(
            fresh_value["mcp"]["kora"]["command"],
            json!([r"C:\Kora\kora-mcp.exe"])
        );
        assert_eq!(
            fresh_value["mcp"]["kora"]["environment"]["KORA_HOME"],
            r"D:\kora_data"
        );
        assert!(fresh_value["mcp"]["kora"].get("enabled").is_none());
        assert!(fresh_value["mcp"]["kora"].get("disabled").is_none());
        assert_eq!(
            read_kora_command(&fresh, ConfigFormat::OpenCodeJson)
                .unwrap()
                .as_deref(),
            Some(r"C:\Kora\kora-mcp.exe")
        );
        disconnect_client_at_format(&fresh, ConfigFormat::OpenCodeJson).expect("disconnect fresh");
        let fresh_after: Value =
            serde_json::from_str(&std::fs::read_to_string(&fresh).unwrap()).unwrap();
        assert!(fresh_after["mcp"].get("kora").is_none());

        let v2 = dir.join("opencode-v2.json");
        std::fs::write(
            &v2,
            serde_json::to_string_pretty(&json!({
                "theme": "system",
                "mcp": {
                    "servers": {
                        "linear": {
                            "type": "local",
                            "command": ["npx", "-y", "linear-mcp"]
                        }
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();
        connect_client_at_format(
            &v2,
            ConfigFormat::OpenCodeJson,
            r"C:\Kora\kora-mcp.exe",
            r"D:\kora_data",
        )
        .expect("connect v2");
        let v2_value: Value =
            serde_json::from_str(&std::fs::read_to_string(&v2).unwrap()).unwrap();
        assert_eq!(v2_value["theme"], "system");
        assert_eq!(v2_value["mcp"]["servers"]["linear"]["command"][0], "npx");
        assert_eq!(v2_value["mcp"]["servers"]["kora"]["type"], "local");
        assert_eq!(
            v2_value["mcp"]["servers"]["kora"]["command"],
            json!([r"C:\Kora\kora-mcp.exe"])
        );
        assert_eq!(
            v2_value["mcp"]["servers"]["kora"]["environment"]["KORA_HOME"],
            r"D:\kora_data"
        );
        assert!(v2_value["mcp"].get("kora").is_none());
        assert_eq!(
            read_kora_command(&v2, ConfigFormat::OpenCodeJson)
                .unwrap()
                .as_deref(),
            Some(r"C:\Kora\kora-mcp.exe")
        );
        disconnect_client_at_format(&v2, ConfigFormat::OpenCodeJson).expect("disconnect v2");
        let v2_after: Value =
            serde_json::from_str(&std::fs::read_to_string(&v2).unwrap()).unwrap();
        assert_eq!(v2_after["mcp"]["servers"]["linear"]["command"][0], "npx");
        assert!(v2_after["mcp"]["servers"].get("kora").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn skill_drift_detects_missing_outdated_and_synced_across_line_endings() {
        let dir = unique_temp();
        let skill = dir.join("SKILL.md");
        assert_eq!(skill_status_for_paths(std::slice::from_ref(&skill)), "missing");

        std::fs::write(&skill, "# stale skill\n").unwrap();
        assert_eq!(skill_status_for_paths(std::slice::from_ref(&skill)), "outdated");

        let crlf = normalize_skill_text(KORA_SKILL_MD).replace('\n', "\r\n");
        std::fs::write(&skill, crlf.as_bytes()).unwrap();
        assert_eq!(skill_status_for_paths(std::slice::from_ref(&skill)), "synced");

        let lf = normalize_skill_text(KORA_SKILL_MD);
        std::fs::write(&skill, lf.as_bytes()).unwrap();
        assert_eq!(skill_status_for_paths(std::slice::from_ref(&skill)), "synced");

        std::fs::write(&skill, KORA_SKILL_MD).unwrap();
        assert_eq!(skill_status_for_paths(std::slice::from_ref(&skill)), "synced");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
