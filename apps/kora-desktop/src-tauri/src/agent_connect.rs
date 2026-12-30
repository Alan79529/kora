//! Thin desktop wrapper over `kora_core::clients` plus Windows User `PATH` registration.
#![forbid(unsafe_code)]

use std::path::Path;

use kora_core::clients::{
    self, is_kora_mcp_on_path, resolve_best_mcp_command_with, strip_extended_prefix,
};
use serde::{Deserialize, Serialize};

pub use kora_core::clients::{
    AgentClientInfo, AgentConnectResult, SkillSyncReport,
};

/// Result of appending a directory to the Windows User `PATH`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathRegisterResult {
    pub added: bool,
    pub already_present: bool,
    pub directory: String,
    pub message: String,
}

/// Prefer a space-free existing path or a `PATH`-safe `kora-mcp` command (including Windows User `PATH`).
#[must_use]
pub fn resolve_best_mcp_command(mcp_exe_path: &str) -> String {
    resolve_best_mcp_command_with(
        mcp_exe_path,
        is_kora_mcp_on_path(),
        mcp_dir_registered_in_user_path(mcp_exe_path),
    )
}

/// List the ten supported MCP clients and their Kora connection status.
#[must_use]
pub fn list_clients(mcp_exe_path: &str) -> Vec<AgentClientInfo> {
    let fallback = resolve_best_mcp_command(mcp_exe_path);
    clients::list_clients_with_command(&fallback)
}

/// Non-destructively merge Kora into the named client's config and install skills.
pub fn connect_client(
    client_id: &str,
    mcp_exe_path: &str,
    kora_home: &str,
) -> Result<AgentConnectResult, String> {
    let command = resolve_best_mcp_command(mcp_exe_path);
    clients::connect_client_with_command(client_id, &command, kora_home)
}

/// Refresh `SKILL.md` for every connected client whose skill is outdated or missing.
pub fn sync_all_connected_skills(mcp_exe_path: &str) -> Result<SkillSyncReport, String> {
    let fallback = resolve_best_mcp_command(mcp_exe_path);
    clients::sync_all_connected_skills_with_command(&fallback)
}

/// Remove only the Kora MCP entry from the named client's config.
pub fn disconnect_client(client_id: &str, mcp_exe_path: &str) -> Result<AgentClientInfo, String> {
    let fallback = resolve_best_mcp_command(mcp_exe_path);
    clients::disconnect_client_with_command(client_id, &fallback)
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

    #[test]
    fn list_clients_delegates_to_shared_ten_client_registry() {
        let listed = list_clients("kora-mcp");
        assert_eq!(listed.len(), 10);
        assert_eq!(listed[0].id, "cursor");
        assert_eq!(listed[2].id, "codex");
        assert_eq!(listed[2].config_format, "toml");
        assert_eq!(listed[4].id, "opencode");
        assert_eq!(listed[4].config_format, "opencode_json");
    }

    #[test]
    fn user_path_matching_is_case_and_slash_insensitive() {
        let list = r"C:\Tools\Bin;C:\Program Files\Kora\;D:\bin";
        assert!(path_list_contains_dir(
            list,
            Path::new(r"\\?\c:\program files\kora")
        ));
        assert!(path_list_contains_dir(list, Path::new(r"D:\bin\")));
        assert!(!path_list_contains_dir(list, Path::new(r"C:\Other")));
    }

    #[test]
    fn unknown_client_returns_error() {
        let err = connect_client("nonexistent", "kora-mcp", r"D:\kora_data").unwrap_err();
        assert!(err.contains("unknown MCP client"), "{err}");
    }
}
