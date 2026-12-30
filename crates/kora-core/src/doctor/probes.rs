//! Read-only, proxy-bypassing, timeout-bounded diagnostic probes.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::Value;

use crate::paths::KoraPaths;

use super::sanitize::strip_url_credentials;
use super::{ClientSelfCheckResult, ProxyDiagnostics, ServiceProbe, VaultDiagnostics};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_HTTP_RESPONSE_BYTES: usize = 8 * 1024;
const MAX_CHILD_CAPTURE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalServiceKind {
    Kora,
    WhisperFlow,
}

/// Inspect proxy environment variables without exposing credentials.
#[must_use]
pub(crate) fn probe_proxy_from<F>(get_env: F) -> ProxyDiagnostics
where
    F: Fn(&str) -> Option<String>,
{
    let pick = |upper: &str, lower: &str| {
        get_env(upper)
            .or_else(|| get_env(lower))
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let http_proxy = pick("HTTP_PROXY", "http_proxy").map(|v| strip_url_credentials(&v));
    let https_proxy = pick("HTTPS_PROXY", "https_proxy").map(|v| strip_url_credentials(&v));
    let all_proxy = pick("ALL_PROXY", "all_proxy").map(|v| strip_url_credentials(&v));
    let no_proxy = pick("NO_PROXY", "no_proxy");

    let any_proxy = http_proxy.is_some() || https_proxy.is_some() || all_proxy.is_some();
    let covers_loopback = no_proxy.as_deref().is_some_and(no_proxy_covers_loopback);
    let proxy_split_warning = any_proxy && !covers_loopback;

    ProxyDiagnostics {
        http_proxy,
        https_proxy,
        all_proxy,
        no_proxy,
        covers_loopback,
        proxy_split_warning,
    }
}

/// True when `NO_PROXY` covers both `127.0.0.1` and `localhost` (or `*`).
#[must_use]
pub(crate) fn no_proxy_covers_loopback(raw: &str) -> bool {
    let mut has_127 = false;
    let mut has_localhost = false;
    for entry in raw.split(',') {
        let token = entry.trim().to_ascii_lowercase();
        let host = token
            .split(':')
            .next()
            .unwrap_or("")
            .trim_matches(['[', ']']);
        if token == "*" || host == "*" {
            return true;
        }
        if host == "127.0.0.1" {
            has_127 = true;
        } else if host == "localhost" {
            has_localhost = true;
        }
    }
    has_127 && has_localhost
}

/// Probe free disk bytes using safe OS commands with a bounded timeout.
#[must_use]
pub(crate) fn probe_free_disk_bytes(path: &Path, timeout: Duration) -> Option<u64> {
    let target = existing_ancestor(path)?;
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("powershell");
        c.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$p=$env:KORA_DOCTOR_PROBE_PATH; $r=[System.IO.Path]::GetPathRoot((Resolve-Path -LiteralPath $p).ProviderPath); if ($r) { [System.IO.DriveInfo]::new($r).AvailableFreeSpace }",
        ])
        .env("KORA_DOCTOR_PROBE_PATH", target);
        apply_no_window(&mut c);
        c
    } else {
        let mut c = Command::new("df");
        c.arg("-Pk").arg(target);
        c
    };
    let (code, stdout, _) = run_command_bounded(&mut cmd, timeout)?;
    if code != 0 {
        return None;
    }
    if cfg!(windows) {
        stdout.trim().parse::<u64>().ok()
    } else {
        let line = stdout.lines().nth(1)?;
        let avail_kib = line.split_whitespace().nth(3)?.parse::<u64>().ok()?;
        avail_kib.checked_mul(1024)
    }
}

fn existing_ancestor(path: &Path) -> Option<&Path> {
    let mut current = Some(path);
    while let Some(dir) = current {
        if dir.exists() {
            return Some(dir);
        }
        current = dir.parent();
    }
    None
}

/// Directly probe a loopback HTTP `/health` endpoint over TCP (never uses system proxies).
#[must_use]
pub(crate) fn probe_local_service(
    name: &str,
    url: &str,
    kind: LocalServiceKind,
    timeout: Duration,
) -> ServiceProbe {
    let clean_url = strip_url_credentials(url);
    let Some((host, port)) = parse_host_port(url) else {
        return ServiceProbe {
            name: name.to_string(),
            url: clean_url,
            host: String::new(),
            port: 0,
            status: "invalid_url".to_string(),
            http_status: None,
            detail: "Invalid local service URL".to_string(),
        };
    };
    if !is_loopback_host(&host) {
        return ServiceProbe {
            name: name.to_string(),
            url: clean_url,
            host,
            port,
            status: "skipped_non_loopback".to_string(),
            http_status: None,
            detail: "Skipped non-loopback endpoint (doctor only probes localhost)".to_string(),
        };
    }
    let Some(addr) = resolve_loopback_addr(&host, port) else {
        return ServiceProbe {
            name: name.to_string(),
            url: clean_url,
            host,
            port,
            status: "invalid_url".to_string(),
            http_status: None,
            detail: "Could not resolve loopback address".to_string(),
        };
    };
    let mut stream = match TcpStream::connect_timeout(&addr, timeout) {
        Ok(stream) => stream,
        Err(_) => {
            return ServiceProbe {
                name: name.to_string(),
                url: clean_url,
                host,
                port,
                status: "not_running".to_string(),
                http_status: None,
                detail: "No process listening on this loopback port".to_string(),
            };
        }
    };
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let host_header = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let req = format!("GET /health HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n\r\n");
    if stream.write_all(req.as_bytes()).is_err() {
        return ServiceProbe {
            name: name.to_string(),
            url: clean_url,
            host,
            port,
            status: "port_conflict".to_string(),
            http_status: None,
            detail: "Port accepted TCP connection but closed before HTTP request".to_string(),
        };
    }
    let response = read_limited(&mut stream, MAX_HTTP_RESPONSE_BYTES);
    let text = String::from_utf8_lossy(&response);
    let Some((status_code, body)) = parse_http_response(&text) else {
        return ServiceProbe {
            name: name.to_string(),
            url: clean_url,
            host,
            port,
            status: "port_conflict".to_string(),
            http_status: None,
            detail: "Port is occupied by a non-HTTP or unresponsive service".to_string(),
        };
    };
    if status_code == 200 && matches_service_health(kind, body) {
        ServiceProbe {
            name: name.to_string(),
            url: clean_url,
            host,
            port,
            status: "healthy".to_string(),
            http_status: Some(status_code),
            detail: "Service responded to /health".to_string(),
        }
    } else {
        ServiceProbe {
            name: name.to_string(),
            url: clean_url,
            host,
            port,
            status: "port_conflict".to_string(),
            http_status: Some(status_code),
            detail: format!("Port responded with unexpected /health payload (HTTP {status_code})"),
        }
    }
}

fn parse_host_port(raw: &str) -> Option<(String, u16)> {
    let trimmed = raw.trim();
    let (default_port, rest) = if let Some(r) = trimmed.strip_prefix("http://") {
        (80u16, r)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        (443u16, r)
    } else {
        (80u16, trimmed)
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let hostport = authority.rsplit('@').next().unwrap_or(authority);
    if hostport.is_empty() {
        return None;
    }
    if let Some(after_bracket) = hostport.strip_prefix('[') {
        let (host, tail) = after_bracket.split_once(']')?;
        let port = if tail.is_empty() {
            default_port
        } else {
            tail.strip_prefix(':')?.parse::<u16>().ok()?
        };
        return Some((host.to_string(), port));
    }
    match hostport.rsplit_once(':') {
        Some((host, port_str)) if !host.is_empty() => {
            Some((host.to_string(), port_str.parse::<u16>().ok()?))
        }
        _ => Some((hostport.to_string(), default_port)),
    }
}

fn is_loopback_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn resolve_loopback_addr(host: &str, port: u16) -> Option<SocketAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Some(SocketAddr::new(ip, port));
    }
    if host.eq_ignore_ascii_case("localhost") {
        return Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port));
    }
    let _ = Ipv6Addr::LOCALHOST;
    (host, port)
        .to_socket_addrs()
        .ok()?
        .find(|addr| addr.ip().is_loopback())
}

fn parse_http_response(raw: &str) -> Option<(u16, &str)> {
    let (head, body) = raw
        .split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"))?;
    let status_line = head.lines().next()?;
    let mut parts = status_line.split_whitespace();
    let proto = parts.next()?;
    if !proto.starts_with("HTTP/") {
        return None;
    }
    let code = parts.next()?.parse::<u16>().ok()?;
    Some((code, body.trim()))
}

fn matches_service_health(kind: LocalServiceKind, body: &str) -> bool {
    let Ok(val) = serde_json::from_str::<Value>(body) else {
        return false;
    };
    let Some(obj) = val.as_object() else {
        return false;
    };
    match kind {
        LocalServiceKind::Kora => {
            obj.contains_key("kora_home")
                || obj.contains_key("active_memory_count")
                || obj.contains_key("embedder_model")
        }
        LocalServiceKind::WhisperFlow => [
            "status", "model", "models", "whisper", "asr", "engine", "ok", "ready", "healthy",
            "device",
        ]
        .iter()
        .any(|key| obj.contains_key(*key)),
    }
}

/// Inspect SQLite metadata and aggregate counts in strict read-only mode (never creates DB).
#[must_use]
pub(crate) fn probe_vault_readonly(
    paths: &KoraPaths,
    expected_dim: usize,
    is_neural: bool,
) -> VaultDiagnostics {
    let db_path = paths.db_path.display().to_string();
    if !paths.db_path.is_file() {
        return VaultDiagnostics {
            db_exists: false,
            db_path,
            journal_mode: None,
            schema_version: None,
            needs_embedding_reindex: false,
            note_count: 0,
            active_memory_count: 0,
            inbox_count: 0,
            superseded_count: 0,
            pending_l0_count: 0,
            error: None,
        };
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = match Connection::open_with_flags(&paths.db_path, flags) {
        Ok(conn) => conn,
        Err(err) => {
            return VaultDiagnostics {
                db_exists: true,
                db_path,
                journal_mode: None,
                schema_version: None,
                needs_embedding_reindex: false,
                note_count: 0,
                active_memory_count: 0,
                inbox_count: 0,
                superseded_count: 0,
                pending_l0_count: 0,
                error: Some(err.to_string()),
            };
        }
    };
    let _ = conn.busy_timeout(Duration::from_millis(1000));
    let journal_mode = conn
        .query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
        .ok();
    let schema_version = conn
        .query_row(
            "SELECT value FROM schema_meta WHERE key = 'schema_version'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten();
    let note_count = query_count(&conn, "SELECT COUNT(*) FROM documents");
    let active_memory_count = query_count(
        &conn,
        "SELECT COUNT(*) FROM memories WHERE status = 'active'",
    );
    let inbox_count = query_count(&conn, "SELECT COUNT(*) FROM memories WHERE status = 'inbox'");
    let superseded_count = query_count(
        &conn,
        "SELECT COUNT(*) FROM memories WHERE status = 'superseded'",
    );
    let pending_l0_count = query_count(
        &conn,
        "SELECT COUNT(*) FROM raw_events WHERE consolidated = 0",
    );
    let needs_embedding_reindex = check_needs_reindex(&conn, expected_dim, is_neural);

    VaultDiagnostics {
        db_exists: true,
        db_path,
        journal_mode,
        schema_version,
        needs_embedding_reindex,
        note_count,
        active_memory_count,
        inbox_count,
        superseded_count,
        pending_l0_count,
        error: None,
    }
}

fn query_count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |row| row.get::<_, i64>(0))
        .unwrap_or(0)
}

fn check_needs_reindex(conn: &Connection, expected_dim: usize, is_neural: bool) -> bool {
    let expected = i64::try_from(expected_dim.saturating_mul(4)).unwrap_or(i64::MAX);
    let empty_chunk: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM chunk_vectors WHERE length(vector) = 0 LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    if empty_chunk.is_some() {
        return true;
    }
    let empty_mem: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM memories WHERE vector IS NOT NULL AND length(vector) = 0 LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    if empty_mem.is_some() {
        return true;
    }
    let stored: Option<i64> = conn
        .query_row(
            "SELECT length(vector) FROM chunk_vectors WHERE length(vector) != ?1 LIMIT 1",
            [expected],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()
        .or_else(|| {
            conn.query_row(
                "SELECT length(vector) FROM memories WHERE vector IS NOT NULL AND length(vector) != ?1 LIMIT 1",
                [expected],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten()
        });
    match stored {
        None => false,
        Some(len) if !is_neural && len > expected => false,
        Some(_) => true,
    }
}

/// Run `<command> --kora-home <home> --self-check` with strict timeout and cleanup.
#[must_use]
pub(crate) fn probe_command_self_check(
    command: &str,
    kora_home: &Path,
    timeout: Duration,
) -> ClientSelfCheckResult {
    let mut cmd = Command::new(command);
    cmd.arg("--kora-home").arg(kora_home).arg("--self-check");
    apply_no_window(&mut cmd);
    let Some((code, stdout, stderr)) = run_command_bounded(&mut cmd, timeout) else {
        return ClientSelfCheckResult {
            status: "timeout".to_string(),
            stdout_clean_json: false,
            detail: format!("--self-check exceeded {} ms or failed to spawn", timeout.as_millis()),
        };
    };
    if code != 0 {
        let hint = stderr.lines().next().unwrap_or("non-zero exit").trim();
        return ClientSelfCheckResult {
            status: "failed".to_string(),
            stdout_clean_json: false,
            detail: format!("exit={code}: {hint}"),
        };
    }
    match serde_json::from_str::<Value>(stdout.trim()) {
        Ok(val) if val.get("ok").and_then(Value::as_bool) == Some(true) => ClientSelfCheckResult {
            status: "ok".to_string(),
            stdout_clean_json: true,
            detail: "Clean JSON self-check response".to_string(),
        },
        Ok(_) => ClientSelfCheckResult {
            status: "failed".to_string(),
            stdout_clean_json: true,
            detail: "Self-check JSON did not report ok=true".to_string(),
        },
        Err(_) => ClientSelfCheckResult {
            status: "invalid_stdout".to_string(),
            stdout_clean_json: false,
            detail: "Stdout was not clean JSON (check wrappers or startup banners)".to_string(),
        },
    }
}

fn run_command_bounded(cmd: &mut Command, timeout: Duration) -> Option<(i32, String, String)> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child: Child = cmd.spawn().ok()?;
    let stdout_handle = child
        .stdout
        .take()
        .map(|mut r| std::thread::spawn(move || read_limited(&mut r, MAX_CHILD_CAPTURE_BYTES)));
    let stderr_handle = child
        .stderr
        .take()
        .map(|mut r| std::thread::spawn(move || read_limited(&mut r, MAX_CHILD_CAPTURE_BYTES)));

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.map(std::thread::JoinHandle::join);
                    let _ = stderr_handle.map(std::thread::JoinHandle::join);
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let stdout_bytes = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    Some((
        status.code().unwrap_or(-1),
        String::from_utf8_lossy(&stdout_bytes).into_owned(),
        String::from_utf8_lossy(&stderr_bytes).into_owned(),
    ))
}

fn read_limited(reader: &mut impl Read, max_bytes: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 1024];
    while out.len() < max_bytes {
        let limit = buf.len().min(max_bytes - out.len());
        match reader.read(&mut buf[..limit]) {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
        }
    }
    out
}

#[cfg(windows)]
fn apply_no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn apply_no_window(_cmd: &mut Command) {}
