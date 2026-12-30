//! Privacy-by-construction sanitizers and Markdown renderer for diagnostic reports.

use std::path::Path;

use crate::ingest::redact_secrets;

use super::{DoctorOverallStatus, DoctorReport, DoctorSeverity};

const REDACTED: &str = "[REDACTED]";

/// Collect unique user-home directory prefixes to mask as `~`, ordered longest-first.
#[must_use]
pub(crate) fn collect_home_prefixes(extra_homes: &[&Path]) -> Vec<String> {
    let mut raw = Vec::new();
    for var in ["USERPROFILE", "HOME"] {
        if let Some(val) = std::env::var_os(var) {
            let text = val.to_string_lossy();
            push_prefix_variants(&mut raw, text.as_ref());
        }
    }
    for path in extra_homes {
        let text = path.to_string_lossy();
        if looks_like_user_home(&text) {
            push_prefix_variants(&mut raw, &text);
        }
    }
    raw.sort_by_key(|item| std::cmp::Reverse(item.len()));
    raw.dedup();
    raw
}

fn push_prefix_variants(out: &mut Vec<String>, raw: &str) {
    let trimmed = strip_extended(raw.trim()).trim_end_matches(['/', '\\']);
    if trimmed.len() < 4 {
        return;
    }
    let slash = trimmed.replace('\\', "/");
    let backslash = trimmed.replace('/', "\\");
    for candidate in [trimmed.to_string(), slash, backslash] {
        if !candidate.is_empty() && !out.contains(&candidate) {
            out.push(candidate);
        }
    }
}

fn looks_like_user_home(text: &str) -> bool {
    let norm = strip_extended(text).replace('\\', "/");
    let norm = norm.trim_end_matches('/');
    let parts: Vec<&str> = norm.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() == 3 && parts[0].len() == 2 && parts[0].ends_with(':') {
        return parts[1].eq_ignore_ascii_case("Users");
    }
    parts.len() == 2 && (parts[0] == "Users" || parts[0] == "home")
}

/// Remove Windows extended-length prefix (`\\?\`).
#[must_use]
pub(crate) fn strip_extended(path: &str) -> &str {
    path.strip_prefix(r"\\?\").unwrap_or(path)
}

/// Replace known and pattern-matched user home directories with `~`.
#[must_use]
pub(crate) fn mask_home_paths(input: &str, home_prefixes: &[String]) -> String {
    let mut out = input.replace(r"\\?\", "");
    for prefix in home_prefixes {
        out = replace_path_prefix(&out, prefix);
    }
    out = mask_generic_home_patterns(&out);
    out
}

fn replace_path_prefix(input: &str, prefix: &str) -> String {
    if prefix.is_empty() {
        return input.to_string();
    }
    let prefix_bytes = prefix.as_bytes();
    let lower_input = input.to_ascii_lowercase();
    let lower_prefix = prefix.to_ascii_lowercase();
    if !lower_input.contains(&lower_prefix) {
        return input.to_string();
    }
    let mut result = String::with_capacity(input.len());
    let mut cursor = 0;
    while cursor < input.len() {
        let Some(rel) = lower_input[cursor..].find(&lower_prefix) else {
            result.push_str(&input[cursor..]);
            break;
        };
        let start = cursor + rel;
        let end = start + prefix_bytes.len();
        let boundary_ok = match input[end..].chars().next() {
            None => true,
            Some(ch) => !ch.is_alphanumeric() && ch != '_' && ch != '-' && ch != '.',
        };
        let start_ok = match input[..start].chars().next_back() {
            None => true,
            Some(ch) => !ch.is_alphanumeric() && ch != '_' && ch != '-' && ch != '.',
        };
        if boundary_ok && start_ok {
            result.push_str(&input[cursor..start]);
            result.push('~');
            cursor = end;
        } else {
            result.push_str(&input[cursor..=start]);
            cursor = start + input[start..].chars().next().map_or(1, char::len_utf8);
        }
    }
    result
}

fn mask_generic_home_patterns(input: &str) -> String {
    let mut out = mask_named_home_segment(input, "/Users/");
    out = mask_named_home_segment(&out, "/home/");
    out = mask_windows_users_segment(&out);
    out
}

fn mask_named_home_segment(input: &str, marker: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    while cursor < input.len() {
        let Some(rel) = input[cursor..].find(marker) else {
            out.push_str(&input[cursor..]);
            break;
        };
        let start = cursor + rel;
        let start_ok = match input[..start].chars().next_back() {
            None => true,
            Some(ch) => !ch.is_alphanumeric() && ch != '_' && ch != '-' && ch != '.',
        };
        let after_marker = start + marker.len();
        let seg_len = take_home_user_len(&input[after_marker..]);
        if start_ok && seg_len > 0 {
            out.push_str(&input[cursor..start]);
            out.push('~');
            cursor = after_marker + seg_len;
        } else {
            let step = input[start..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&input[cursor..start + step]);
            cursor = start + step;
        }
    }
    out
}

fn mask_windows_users_segment(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 9 <= bytes.len() && bytes[i].is_ascii_alphabetic() && bytes[i + 1] == b':' {
            let sep = bytes[i + 2];
            if (sep == b'\\' || sep == b'/')
                && bytes[i + 3..i + 8].eq_ignore_ascii_case(b"users")
                && bytes[i + 8] == sep
            {
                let start_ok = i == 0
                    || !input[..i]
                        .chars()
                        .next_back()
                        .is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '-');
                let after = i + 9;
                let seg_len = take_home_user_len(&input[after..]);
                if start_ok && seg_len > 0 {
                    out.push('~');
                    i = after + seg_len;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8().max(1);
    }
    out
}

fn take_home_user_len(rest: &str) -> usize {
    let mut len = 0;
    for ch in rest.chars() {
        if matches!(
            ch,
            '/' | '\\' | '"' | '\'' | '`' | ',' | ';' | ')' | ']' | '}' | '>' | ':' | '?' | '#'
        ) || ch.is_whitespace()
        {
            break;
        }
        len += ch.len_utf8();
    }
    len
}

/// Strip `user[:pass]@` credentials from a URL string (preserving scheme, host, port, path).
#[must_use]
pub(crate) fn strip_url_credentials(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let (prefix, rest) = match trimmed.find("://") {
        Some(idx) => (&trimmed[..idx + 3], &trimmed[idx + 3..]),
        None => ("", trimmed),
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let tail = &rest[authority_end..];
    match authority.rfind('@') {
        Some(at_pos) => {
            let host = &authority[at_pos + 1..];
            format!("{prefix}{REDACTED}@{host}{tail}")
        }
        None => trimmed.to_string(),
    }
}

/// Strip credentials from any inline `scheme://user:pass@host` URLs embedded in prose.
#[must_use]
pub(crate) fn strip_inline_url_credentials(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    while cursor < input.len() {
        let Some(rel) = input[cursor..].find("://") else {
            out.push_str(&input[cursor..]);
            break;
        };
        let scheme_end = cursor + rel + 3;
        out.push_str(&input[cursor..scheme_end]);
        let rest = &input[scheme_end..];
        let token_end = rest
            .find(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '\'' | '`' | ')' | ']' | ','))
            .unwrap_or(rest.len());
        let url_tail = &rest[..token_end];
        let auth_end = url_tail.find(['/', '?', '#']).unwrap_or(url_tail.len());
        let authority = &url_tail[..auth_end];
        if let Some(at_pos) = authority.rfind('@') {
            out.push_str(REDACTED);
            out.push('@');
            out.push_str(&authority[at_pos + 1..]);
            out.push_str(&url_tail[auth_end..]);
        } else {
            out.push_str(url_tail);
        }
        cursor = scheme_end + token_end;
    }
    out
}

/// Apply home masking, URL credential stripping, and `redact_secrets()` to any text field.
#[must_use]
pub(crate) fn sanitize_text(input: &str, home_prefixes: &[String]) -> String {
    let masked = mask_home_paths(input, home_prefixes);
    let url_clean = strip_inline_url_credentials(&masked);
    redact_secrets(&url_clean).0
}

fn sanitize_opt(slot: &mut Option<String>, home_prefixes: &[String]) {
    if let Some(text) = slot.as_mut() {
        *text = sanitize_text(text, home_prefixes);
    }
}

/// Enforce privacy sanitization across every string field inside a `DoctorReport`.
pub(crate) fn sanitize_report(report: &mut DoctorReport, home_prefixes: &[String]) {
    report.environment.kora_home = sanitize_text(&report.environment.kora_home, home_prefixes);
    report.proxy.http_proxy = report
        .proxy
        .http_proxy
        .as_deref()
        .map(|s| sanitize_text(&strip_url_credentials(s), home_prefixes));
    report.proxy.https_proxy = report
        .proxy
        .https_proxy
        .as_deref()
        .map(|s| sanitize_text(&strip_url_credentials(s), home_prefixes));
    report.proxy.all_proxy = report
        .proxy
        .all_proxy
        .as_deref()
        .map(|s| sanitize_text(&strip_url_credentials(s), home_prefixes));
    sanitize_opt(&mut report.proxy.no_proxy, home_prefixes);

    for svc in &mut report.services {
        svc.url = sanitize_text(&strip_url_credentials(&svc.url), home_prefixes);
        svc.host = sanitize_text(&svc.host, home_prefixes);
        svc.detail = sanitize_text(&svc.detail, home_prefixes);
    }
    sanitize_opt(&mut report.runtime.onnxruntime_path, home_prefixes);
    sanitize_opt(&mut report.runtime.embedder_model_name, home_prefixes);
    sanitize_opt(&mut report.runtime.gate_model_name, home_prefixes);
    report.vault.db_path = sanitize_text(&report.vault.db_path, home_prefixes);
    sanitize_opt(&mut report.vault.journal_mode, home_prefixes);
    sanitize_opt(&mut report.vault.schema_version, home_prefixes);
    sanitize_opt(&mut report.vault.error, home_prefixes);

    for client in &mut report.clients {
        client.config_path = sanitize_text(&client.config_path, home_prefixes);
        sanitize_opt(&mut client.command_in_use, home_prefixes);
        sanitize_opt(&mut client.configured_kora_home, home_prefixes);
        sanitize_opt(&mut client.skill_path, home_prefixes);
        sanitize_opt(&mut client.parse_error, home_prefixes);
        if let Some(check) = client.self_check.as_mut() {
            check.detail = sanitize_text(&check.detail, home_prefixes);
        }
    }
    for finding in &mut report.findings {
        finding.title = sanitize_text(&finding.title, home_prefixes);
        finding.detail = sanitize_text(&finding.detail, home_prefixes);
        finding.hint = sanitize_text(&finding.hint, home_prefixes);
    }
    report.markdown = sanitize_text(&report.markdown, home_prefixes);
}

/// Render a human-readable, privacy-sanitized Markdown summary of `report`.
#[must_use]
pub(crate) fn render_markdown(report: &DoctorReport, home_prefixes: &[String]) -> String {
    let mut lines = Vec::new();
    let status_label = match report.overall_status {
        DoctorOverallStatus::Ok => "ok",
        DoctorOverallStatus::Warning => "warning",
        DoctorOverallStatus::Error => "error",
    };
    lines.push("# Kora Doctor Report".to_string());
    lines.push(format!("- Overall Status: `{status_label}`"));
    lines.push(format!(
        "- Version: `{}` ({}/{})",
        report.environment.kora_version, report.environment.os, report.environment.arch
    ));
    lines.push(format!("- Home: `{}`", report.environment.kora_home));
    if let Some(free) = report.environment.free_disk_bytes {
        let gib = free as f64 / (1024.0 * 1024.0 * 1024.0);
        lines.push(format!("- Free Disk: `{gib:.2} GiB`"));
    }

    lines.push(String::new());
    lines.push("## Proxy Split".to_string());
    lines.push(format!(
        "- HTTP_PROXY: `{}` | HTTPS_PROXY: `{}` | ALL_PROXY: `{}`",
        report.proxy.http_proxy.as_deref().unwrap_or("unset"),
        report.proxy.https_proxy.as_deref().unwrap_or("unset"),
        report.proxy.all_proxy.as_deref().unwrap_or("unset"),
    ));
    lines.push(format!(
        "- NO_PROXY: `{}` (covers loopback: `{}`)",
        report.proxy.no_proxy.as_deref().unwrap_or("unset"),
        report.proxy.covers_loopback
    ));

    lines.push(String::new());
    lines.push("## Local Services".to_string());
    for svc in &report.services {
        lines.push(format!(
            "- **{}** (`{}`): `{}` — {}",
            svc.name, svc.url, svc.status, svc.detail
        ));
    }

    lines.push(String::new());
    lines.push("## Runtime & Vault".to_string());
    lines.push(format!(
        "- ONNX Runtime: found=`{}` | Embedder: `{}` | Gate: `{}`",
        report.runtime.onnxruntime_found, report.runtime.embedder_mode, report.runtime.gate_mode
    ));
    lines.push(format!(
        "- Vault DB: exists=`{}` journal=`{}` schema=`{}` reindex_needed=`{}`",
        report.vault.db_exists,
        report.vault.journal_mode.as_deref().unwrap_or("n/a"),
        report.vault.schema_version.as_deref().unwrap_or("n/a"),
        report.vault.needs_embedding_reindex
    ));
    lines.push(format!(
        "- Counts: notes={} active_memories={} inbox={} superseded={} pending_l0={}",
        report.vault.note_count,
        report.vault.active_memory_count,
        report.vault.inbox_count,
        report.vault.superseded_count,
        report.vault.pending_l0_count
    ));

    lines.push(String::new());
    lines.push("## MCP Clients".to_string());
    for client in &report.clients {
        let mismatch = if client.kora_home_mismatch {
            " kora_home_mismatch=true"
        } else {
            ""
        };
        let self_check = client
            .self_check
            .as_ref()
            .map(|c| format!(" self_check={}", c.status))
            .unwrap_or_default();
        lines.push(format!(
            "- **{}** (`{}`): status=`{}` runnable=`{}` skill=`{}`{mismatch}{self_check}",
            client.name, client.id, client.status, client.command_runnable, client.skill_status
        ));
    }

    lines.push(String::new());
    lines.push("## Findings".to_string());
    if report.findings.is_empty() {
        lines.push("- No issues found.".to_string());
    } else {
        for finding in &report.findings {
            let sev = match finding.severity {
                DoctorSeverity::Error => "ERROR",
                DoctorSeverity::Warning => "WARN",
                DoctorSeverity::Info => "INFO",
            };
            lines.push(format!(
                "- [{sev}] `{}` **{}**: {} (Hint: {})",
                finding.code, finding.title, finding.detail, finding.hint
            ));
        }
    }

    let rendered = lines.join("\n") + "\n";
    sanitize_text(&rendered, home_prefixes)
}
