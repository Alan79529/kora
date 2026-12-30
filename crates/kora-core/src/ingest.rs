//! L0 passive transcript ingest: secret redaction, read-only parsers, and raw event storage.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::SecondsFormat;
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::db::with_immediate_tx;
use crate::{KoraError, KoraResult};

const MAX_EVENT_CHARS: usize = 4_000;
const REDACTED: &str = "[REDACTED]";

/// One parsed L0 event ready to commit. Filesystem work happens before any DB lock.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NewRawEvent {
    pub id: String,
    pub source: String,
    pub session_id: String,
    pub seq: i64,
    pub role: String,
    pub space: String,
    pub content: String,
    pub content_hash: String,
    pub metadata_json: String,
    pub event_time: String,
    pub ingested_at: String,
    #[serde(default)]
    pub secrets_redacted: usize,
}

/// Stored L0 event row.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RawEvent {
    pub id: String,
    pub source: String,
    pub session_id: String,
    pub seq: i64,
    pub role: String,
    pub space: String,
    pub content: String,
    pub content_hash: String,
    pub metadata_json: String,
    pub event_time: String,
    pub ingested_at: String,
    pub consolidated: bool,
}

/// Outcome of committing a parsed L0 batch.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct IngestReport {
    pub scanned: usize,
    pub inserted: usize,
    pub skipped_duplicates: usize,
    pub secrets_redacted: usize,
}

/// Optional on-disk sources for [`crate::KoraEngine::ingest_l0`].
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct L0IngestConfig {
    pub antigravity_brain_dir: Option<PathBuf>,
    pub cursor_projects_dir: Option<PathBuf>,
    pub whisperflow_history_json: Option<PathBuf>,
    pub whisperflow_feedback_jsonl: Option<PathBuf>,
    pub codex_sessions_dir: Option<PathBuf>,
    pub claude_projects_dir: Option<PathBuf>,
    pub workbuddy_projects_dir: Option<PathBuf>,
}

impl L0IngestConfig {
    /// Discover default on-disk L0 sources that currently exist on this machine.
    #[must_use]
    pub fn discover_default() -> Self {
        let home = env_path("USERPROFILE").or_else(|| env_path("HOME"));
        let local_appdata = env_path("LOCALAPPDATA");
        let hf_home = resolve_hf_home();

        let antigravity_brain_dir = home.as_ref().and_then(|root| {
            let path = root.join(".gemini").join("antigravity").join("brain");
            path.is_dir().then_some(path)
        });
        let cursor_projects_dir = home.as_ref().and_then(|root| {
            let path = root.join(".cursor").join("projects");
            path.is_dir().then_some(path)
        });
        let whisperflow_history_json = local_appdata
            .as_ref()
            .map(|root| root.join("WhisperFlow").join("history.json"))
            .filter(|path| path.is_file())
            .or_else(|| {
                home.as_ref()
                    .map(|root| root.join(".whisperflow").join("history.json"))
                    .filter(|path| path.is_file())
            });
        let whisperflow_feedback_jsonl = hf_home
            .as_ref()
            .map(|root| root.join("personal_feedback").join("records.jsonl"))
            .filter(|path| path.is_file())
            .or_else(|| {
                cfg!(windows)
                    .then(|| PathBuf::from(r"D:\hf_cache\personal_feedback\records.jsonl"))
                    .filter(|path| path.is_file())
            });
        let codex_sessions_dir = home.as_ref().and_then(|root| {
            let path = root.join(".codex").join("sessions");
            path.is_dir().then_some(path)
        });
        let claude_projects_dir = home.as_ref().and_then(|root| {
            let path = root.join(".claude").join("projects");
            path.is_dir().then_some(path)
        });
        let workbuddy_projects_dir = home.as_ref().and_then(|root| {
            let path = root.join(".workbuddy").join("projects");
            path.is_dir().then_some(path)
        });

        Self {
            antigravity_brain_dir,
            cursor_projects_dir,
            whisperflow_history_json,
            whisperflow_feedback_jsonl,
            codex_sessions_dir,
            claude_projects_dir,
            workbuddy_projects_dir,
        }
    }
}

/// Per-source L0 ingest counters for the HTTP status surface.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IngestSourceStatus {
    pub source: String,
    pub detected: bool,
    pub event_count: usize,
    pub pending_count: usize,
    pub last_event_at: Option<String>,
}

/// Aggregate L0 ingest status across the six canonical sources.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct L0IngestStatus {
    pub total_events: usize,
    pub pending_dream_events: usize,
    pub secrets_redacted_total: usize,
    pub sources: Vec<IngestSourceStatus>,
}

/// Replace secret material with `[REDACTED]` and return how many spans were removed.
pub fn redact_secrets(input: &str) -> (String, usize) {
    let mut spans = Vec::new();
    collect_pem_spans(input, &mut spans);
    collect_prefixed_token_spans(input, "sk-", is_openai_key_char, 16, &mut spans);
    collect_github_token_spans(input, &mut spans);
    collect_prefixed_token_spans(input, "hf_", is_alnum, 20, &mut spans);
    collect_aws_key_spans(input, &mut spans);
    collect_bearer_jwt_spans(input, &mut spans);
    collect_env_assignment_spans(input, &mut spans);
    apply_spans(input, spans)
}

/// Walk `<brain_dir>/*/.system_generated/logs/transcript.jsonl`.
pub fn parse_antigravity_dir(brain_dir: &Path) -> KoraResult<Vec<NewRawEvent>> {
    if !brain_dir.exists() {
        return Ok(Vec::new());
    }
    if !brain_dir.is_dir() {
        return Err(KoraError::invalid(format!(
            "antigravity brain path is not a directory: {}",
            brain_dir.display()
        )));
    }
    let mut events = Vec::new();
    for entry in read_dir(brain_dir)? {
        let session_dir = entry.path();
        if !session_dir.is_dir() {
            continue;
        }
        let session_id = file_name(&session_dir);
        if session_id.is_empty() {
            continue;
        }
        let transcript = session_dir
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        if !transcript.is_file() {
            continue;
        }
        parse_antigravity_file(&transcript, &session_id, &mut events)?;
    }
    Ok(events)
}

/// Walk `<projects_dir>/*/agent-transcripts/*/*.jsonl`.
pub fn parse_cursor_dir(projects_dir: &Path) -> KoraResult<Vec<NewRawEvent>> {
    if !projects_dir.exists() {
        return Ok(Vec::new());
    }
    if !projects_dir.is_dir() {
        return Err(KoraError::invalid(format!(
            "cursor projects path is not a directory: {}",
            projects_dir.display()
        )));
    }
    let mut events = Vec::new();
    for project in read_dir(projects_dir)? {
        let project_dir = project.path();
        if !project_dir.is_dir() {
            continue;
        }
        let space = space_from_folder(&file_name(&project_dir));
        let transcripts = project_dir.join("agent-transcripts");
        if !transcripts.is_dir() {
            continue;
        }
        for session in read_dir(&transcripts)? {
            let session_dir = session.path();
            if !session_dir.is_dir() {
                continue;
            }
            for file in read_dir(&session_dir)? {
                let path = file.path();
                if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
                    continue;
                }
                let session_id = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("session")
                    .to_string();
                parse_cursor_file(&path, &session_id, &space, &mut events)?;
            }
        }
    }
    Ok(events)
}

/// Recursively walk Codex `sessions_dir` for `*.jsonl` transcripts.
pub fn parse_codex_dir(sessions_dir: &Path) -> KoraResult<Vec<NewRawEvent>> {
    if !sessions_dir.exists() {
        return Ok(Vec::new());
    }
    if !sessions_dir.is_dir() {
        return Err(KoraError::invalid(format!(
            "codex sessions path is not a directory: {}",
            sessions_dir.display()
        )));
    }
    let mut events = Vec::new();
    for path in walk_jsonl_files(sessions_dir, 5, &[]) {
        parse_codex_file(&path, &mut events);
    }
    Ok(events)
}

/// Recursively walk Claude Code `projects_dir` for `*.jsonl` transcripts.
pub fn parse_claude_dir(projects_dir: &Path) -> KoraResult<Vec<NewRawEvent>> {
    if !projects_dir.exists() {
        return Ok(Vec::new());
    }
    if !projects_dir.is_dir() {
        return Err(KoraError::invalid(format!(
            "claude projects path is not a directory: {}",
            projects_dir.display()
        )));
    }
    let mut events = Vec::new();
    for path in walk_jsonl_files(projects_dir, 4, &["subagents", "tool-results"]) {
        parse_claude_file(&path, &mut events);
    }
    Ok(events)
}

/// Recursively walk WorkBuddy `projects_dir` for `*.jsonl` transcripts.
pub fn parse_workbuddy_dir(projects_dir: &Path) -> KoraResult<Vec<NewRawEvent>> {
    if !projects_dir.exists() {
        return Ok(Vec::new());
    }
    if !projects_dir.is_dir() {
        return Err(KoraError::invalid(format!(
            "workbuddy projects path is not a directory: {}",
            projects_dir.display()
        )));
    }
    let mut events = Vec::new();
    for path in walk_jsonl_files(
        projects_dir,
        3,
        &["tool-results", "connectors-marketplace-sources", "blobs"],
    ) {
        parse_workbuddy_file(&path, &mut events);
    }
    Ok(events)
}

/// Parse WhisperFlow `history.json` and correction `records.jsonl`.
pub fn parse_whisperflow_sources(
    history_json: Option<&Path>,
    feedback_jsonl: Option<&Path>,
) -> KoraResult<Vec<NewRawEvent>> {
    let mut events = Vec::new();
    if let Some(path) = history_json {
        if path.is_file() {
            parse_whisperflow_history(path, &mut events)?;
        } else if path.exists() {
            return Err(KoraError::invalid(format!(
                "whisperflow history path is not a file: {}",
                path.display()
            )));
        }
    }
    if let Some(path) = feedback_jsonl {
        if path.is_file() {
            parse_whisperflow_records(path, &mut events)?;
        } else if path.exists() {
            return Err(KoraError::invalid(format!(
                "whisperflow feedback path is not a file: {}",
                path.display()
            )));
        }
    }
    Ok(events)
}

/// Insert parsed events with `INSERT OR IGNORE` inside a short immediate transaction.
pub fn commit_raw_events(conn: &Connection, events: &[NewRawEvent]) -> KoraResult<IngestReport> {
    with_immediate_tx(conn, |tx| {
        let mut report = IngestReport {
            scanned: events.len(),
            ..IngestReport::default()
        };
        for event in events {
            report.secrets_redacted = report
                .secrets_redacted
                .saturating_add(event.secrets_redacted);
            let metadata_json = metadata_with_secrets(event);
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO raw_events (
                    id, source, session_id, seq, role, space, content, content_hash,
                    metadata_json, event_time, ingested_at, consolidated
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0)",
                params![
                    event.id,
                    event.source,
                    event.session_id,
                    event.seq,
                    event.role,
                    event.space,
                    event.content,
                    event.content_hash,
                    metadata_json,
                    event.event_time,
                    event.ingested_at,
                ],
            )?;
            if inserted == 0 {
                report.skipped_duplicates += 1;
            } else {
                report.inserted += 1;
            }
        }
        Ok(report)
    })
}

/// Unconsolidated L0 events, newest first.
pub fn list_unconsolidated_events(conn: &Connection, limit: usize) -> KoraResult<Vec<RawEvent>> {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut stmt = conn.prepare(
        "SELECT id, source, session_id, seq, role, space, content, content_hash,
                metadata_json, event_time, ingested_at, consolidated
         FROM raw_events
         WHERE consolidated = 0
         ORDER BY event_time DESC, id ASC
         LIMIT ?1",
    )?;
    let rows = stmt.query_map([limit], map_raw_event)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(KoraError::from)
}

/// Mark the given event ids as consolidated. Returns the number of rows updated.
pub fn mark_events_consolidated(conn: &Connection, ids: &[String]) -> KoraResult<usize> {
    if ids.is_empty() {
        return Ok(0);
    }
    with_immediate_tx(conn, |tx| {
        let mut updated = 0usize;
        for id in ids {
            updated += tx.execute(
                "UPDATE raw_events SET consolidated = 1 WHERE id = ?1 AND consolidated = 0",
                [id],
            )?;
        }
        Ok(updated)
    })
}

/// `(total, unconsolidated)` raw event counts.
pub fn count_raw_events(conn: &Connection) -> KoraResult<(usize, usize)> {
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM raw_events", [], |row| row.get(0))?;
    let unconsolidated: i64 = conn.query_row(
        "SELECT COUNT(*) FROM raw_events WHERE consolidated = 0",
        [],
        |row| row.get(0),
    )?;
    Ok((
        usize::try_from(total.max(0)).unwrap_or(usize::MAX),
        usize::try_from(unconsolidated.max(0)).unwrap_or(usize::MAX),
    ))
}

/// Aggregate L0 ingest counters. `discovered` supplies the `detected` flags.
pub fn ingest_status(conn: &Connection, discovered: &L0IngestConfig) -> KoraResult<L0IngestStatus> {
    let total_events = count_query(conn, "SELECT COUNT(*) FROM raw_events")?;
    let pending_sql = if table_has_column(conn, "raw_events", "processed_at")? {
        "SELECT COUNT(*) FROM raw_events WHERE processed_at IS NULL"
    } else {
        "SELECT COUNT(*) FROM raw_events WHERE consolidated = 0"
    };
    let pending_dream_events = count_query(conn, pending_sql)?;
    let secrets_redacted_total = secrets_redacted_total(conn)?;
    let sources = [
        (
            "antigravity",
            discovered.antigravity_brain_dir.is_some(),
        ),
        ("cursor", discovered.cursor_projects_dir.is_some()),
        (
            "whisperflow",
            discovered.whisperflow_history_json.is_some()
                || discovered.whisperflow_feedback_jsonl.is_some(),
        ),
        ("codex", discovered.codex_sessions_dir.is_some()),
        ("claude_code", discovered.claude_projects_dir.is_some()),
        ("workbuddy", discovered.workbuddy_projects_dir.is_some()),
    ]
    .into_iter()
    .map(|(source, detected)| source_status(conn, source, detected))
    .collect::<KoraResult<Vec<_>>>()?;
    Ok(L0IngestStatus {
        total_events,
        pending_dream_events,
        secrets_redacted_total,
        sources,
    })
}

/// Parse every configured source. Callers must not hold the SQLite mutex.
pub fn collect_l0_events(config: &L0IngestConfig) -> KoraResult<Vec<NewRawEvent>> {
    let mut events = Vec::new();
    if let Some(dir) = config.antigravity_brain_dir.as_deref() {
        events.extend(parse_antigravity_dir(dir)?);
    }
    if let Some(dir) = config.cursor_projects_dir.as_deref() {
        events.extend(parse_cursor_dir(dir)?);
    }
    events.extend(parse_whisperflow_sources(
        config.whisperflow_history_json.as_deref(),
        config.whisperflow_feedback_jsonl.as_deref(),
    )?);
    if let Some(dir) = config.codex_sessions_dir.as_deref() {
        events.extend(parse_codex_dir(dir)?);
    }
    if let Some(dir) = config.claude_projects_dir.as_deref() {
        events.extend(parse_claude_dir(dir)?);
    }
    if let Some(dir) = config.workbuddy_projects_dir.as_deref() {
        events.extend(parse_workbuddy_dir(dir)?);
    }
    Ok(events)
}

fn parse_antigravity_file(
    path: &Path,
    session_id: &str,
    events: &mut Vec<NewRawEvent>,
) -> KoraResult<()> {
    let text = read_to_string(path)?;
    for (line_no, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let source = value
            .get("source")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let role = match source {
            "USER" | "USER_EXPLICIT" => "user",
            "MODEL" => "assistant",
            _ => continue,
        };
        let Some(content) = value.get("content").and_then(serde_json::Value::as_str) else {
            continue;
        };
        if content.trim().is_empty() {
            continue;
        }
        let seq = value
            .get("step_index")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(i64::try_from(line_no).unwrap_or(0));
        let event_time = value
            .get("created_at")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string();
        let metadata = serde_json::json!({
            "type": value.get("type").cloned().unwrap_or(serde_json::Value::Null),
            "source": source,
            "path": path.display().to_string(),
        });
        if let Some(event) = finish_event(
            "antigravity",
            session_id,
            seq,
            role,
            "general",
            content,
            metadata,
            event_time,
        ) {
            events.push(event);
        }
    }
    Ok(())
}

fn parse_cursor_file(
    path: &Path,
    session_id: &str,
    space: &str,
    events: &mut Vec<NewRawEvent>,
) -> KoraResult<()> {
    let text = read_to_string(path)?;
    for (line_no, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let role = value
            .get("role")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if role != "user" && role != "assistant" {
            continue;
        }
        let Some(message) = value.get("message") else {
            continue;
        };
        let Some(content) = extract_cursor_text(message) else {
            continue;
        };
        if content.trim().is_empty() {
            continue;
        }
        let seq = i64::try_from(line_no).unwrap_or(i64::MAX);
        let metadata = serde_json::json!({
            "path": path.display().to_string(),
        });
        if let Some(event) = finish_event(
            "cursor",
            session_id,
            seq,
            role,
            space,
            &content,
            metadata,
            String::new(),
        ) {
            events.push(event);
        }
    }
    Ok(())
}

fn parse_whisperflow_history(path: &Path, events: &mut Vec<NewRawEvent>) -> KoraResult<()> {
    let text = read_to_string(path)?;
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Ok(());
    };
    let Some(rows) = value.as_array() else {
        return Ok(());
    };
    for (index, row) in rows.iter().enumerate() {
        let edited = row
            .get("edited_text")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let raw = row
            .get("text")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let Some(content) = edited.or(raw) else {
            continue;
        };
        let session_id = row
            .get("id")
            .and_then(json_id)
            .unwrap_or_else(|| format!("history-{index}"));
        let event_time = row
            .get("created_at")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string();
        let metadata = serde_json::json!({
            "id": row.get("id").cloned().unwrap_or(serde_json::Value::Null),
            "duration_ms": row.get("duration_ms").cloned().unwrap_or(serde_json::Value::Null),
            "model": row.get("model").cloned().unwrap_or(serde_json::Value::Null),
        });
        if let Some(event) = finish_event(
            "whisperflow",
            &session_id,
            0,
            "voice",
            "general",
            content,
            metadata,
            event_time,
        ) {
            events.push(event);
        }
    }
    Ok(())
}

fn parse_whisperflow_records(path: &Path, events: &mut Vec<NewRawEvent>) -> KoraResult<()> {
    let text = read_to_string(path)?;
    for (line_no, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(mut row) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let asr_raw = row
            .get("asr_raw")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim();
        let corrected = row
            .get("user_corrected")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim();
        if asr_raw.is_empty() && corrected.is_empty() {
            continue;
        }
        let content = format!("{asr_raw} -> {corrected}");
        let session_id = row
            .get("record_id")
            .and_then(json_id)
            .unwrap_or_else(|| format!("record-{line_no}"));
        let event_time = row
            .get("created_at")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string();
        // Sanitize metadata string fields in place without double-counting content spans.
        redact_json_value(&mut row);
        if let Some(event) = finish_event(
            "whisperflow",
            &session_id,
            0,
            "correction",
            "general",
            &content,
            row,
            event_time,
        ) {
            events.push(event);
        }
    }
    Ok(())
}

fn redact_json_value(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => {
            let (redacted, count) = redact_secrets(text);
            if count > 0 {
                *text = redacted;
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                redact_json_value(item);
            }
        }
        serde_json::Value::Object(map) => {
            for (key, entry) in map.iter_mut() {
                if is_secret_key_name(key) {
                    if let serde_json::Value::String(text) = entry {
                        if text != REDACTED && is_secret_value(text) {
                            *text = REDACTED.to_string();
                            continue;
                        }
                    }
                }
                redact_json_value(entry);
            }
        }
        _ => {}
    }
}

fn parse_codex_file(path: &Path, events: &mut Vec<NewRawEvent>) {
    let Ok(text) = fs::read_to_string(path) else {
        return;
    };
    let fallback_time = file_mtime_rfc3339(path);
    let mut session_id = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("session")
        .to_string();
    let mut has_event_msg_turns = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if value.get("type").and_then(serde_json::Value::as_str) == Some("session_meta") {
            if let Some(id) = value
                .get("payload")
                .and_then(|payload| payload.get("id"))
                .and_then(json_id)
            {
                session_id = id;
            }
        }
        if is_codex_event_msg_turn(&value) {
            has_event_msg_turns = true;
        }
    }

    for (line_no, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let event_type = value
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if matches!(
            event_type,
            "reasoning" | "token_count" | "turn_context" | "world_state" | "task_started"
                | "task_complete" | "thread_settings_applied"
        ) {
            continue;
        }
        let Some(payload) = value.get("payload") else {
            continue;
        };
        let payload_type = payload
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if matches!(
            payload_type,
            "reasoning"
                | "token_count"
                | "turn_context"
                | "world_state"
                | "task_started"
                | "task_complete"
                | "thread_settings_applied"
        ) {
            continue;
        }
        let (role, content) = if has_event_msg_turns {
            if event_type != "event_msg" {
                continue;
            }
            match payload_type {
                "user_message" => {
                    let Some(content) = payload.get("message").and_then(extract_codex_message) else {
                        continue;
                    };
                    ("user", content)
                }
                "agent_message" => {
                    let Some(content) = payload.get("message").and_then(extract_codex_message) else {
                        continue;
                    };
                    ("assistant", content)
                }
                _ => continue,
            }
        } else {
            if event_type != "response_item" || payload_type != "message" {
                continue;
            }
            let role = payload
                .get("role")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if role != "user" && role != "assistant" {
                continue;
            }
            let Some(content) = payload.get("content").and_then(extract_codex_message) else {
                continue;
            };
            (role, content)
        };
        let seq = i64::try_from(line_no).unwrap_or(i64::MAX);
        let event_time = json_timestamp(value.get("timestamp")).unwrap_or_else(|| fallback_time.clone());
        let metadata = serde_json::json!({
            "type": event_type,
            "payload_type": payload_type,
            "path": path.display().to_string(),
        });
        if let Some(event) = finish_event(
            "codex",
            &session_id,
            seq,
            role,
            "general",
            &content,
            metadata,
            event_time,
        ) {
            events.push(event);
        }
    }
}

fn parse_claude_file(path: &Path, events: &mut Vec<NewRawEvent>) {
    let Ok(text) = fs::read_to_string(path) else {
        return;
    };
    let fallback_session = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("session")
        .to_string();
    let fallback_time = file_mtime_rfc3339(path);
    for (line_no, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let event_type = value
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if matches!(
            event_type,
            "api-request"
                | "api-request-blob"
                | "api-request-route"
                | "api-request-shape"
                | "cost-state"
                | "queue-operation"
                | "attachment"
                | "atis-latch"
                | "last-prompt"
        ) {
            continue;
        }
        if event_type != "user" && event_type != "assistant" {
            continue;
        }
        let Some(message) = value.get("message") else {
            continue;
        };
        let role = message
            .get("role")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if role != "user" && role != "assistant" {
            continue;
        }
        let Some(content) = message.get("content").and_then(|content| {
            extract_typed_blocks(content, &["text"])
        }) else {
            continue;
        };
        let session_id = value
            .get("sessionId")
            .and_then(json_id)
            .unwrap_or_else(|| fallback_session.clone());
        let seq = i64::try_from(line_no).unwrap_or(i64::MAX);
        let event_time =
            json_timestamp(value.get("timestamp")).unwrap_or_else(|| fallback_time.clone());
        let metadata = serde_json::json!({
            "type": event_type,
            "path": path.display().to_string(),
        });
        if let Some(event) = finish_event(
            "claude_code",
            &session_id,
            seq,
            role,
            "general",
            &content,
            metadata,
            event_time,
        ) {
            events.push(event);
        }
    }
}

fn parse_workbuddy_file(path: &Path, events: &mut Vec<NewRawEvent>) {
    let Ok(text) = fs::read_to_string(path) else {
        return;
    };
    let fallback_session = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("session")
        .to_string();
    let fallback_time = file_mtime_rfc3339(path);
    for (line_no, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let event_type = value
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if matches!(
            event_type,
            "session-meta"
                | "file-history-snapshot"
                | "ai-title"
                | "reasoning"
                | "function_call"
                | "function_call_result"
        ) {
            continue;
        }
        if event_type != "message" {
            continue;
        }
        let message = value.get("message");
        let role = value
            .get("role")
            .and_then(serde_json::Value::as_str)
            .or_else(|| {
                message.and_then(|item| item.get("role").and_then(serde_json::Value::as_str))
            })
            .unwrap_or("");
        if role != "user" && role != "assistant" {
            continue;
        }
        let content_value = value
            .get("content")
            .or_else(|| message.and_then(|item| item.get("content")));
        let Some(content) = content_value
            .and_then(|content| extract_typed_blocks(content, &["text", "output_text", "input_text"]))
        else {
            continue;
        };
        let session_id = value
            .get("sessionId")
            .and_then(json_id)
            .unwrap_or_else(|| fallback_session.clone());
        let seq = i64::try_from(line_no).unwrap_or(i64::MAX);
        let event_time =
            json_timestamp(value.get("timestamp")).unwrap_or_else(|| fallback_time.clone());
        let metadata = serde_json::json!({
            "type": event_type,
            "path": path.display().to_string(),
        });
        if let Some(event) = finish_event(
            "workbuddy",
            &session_id,
            seq,
            role,
            "general",
            &content,
            metadata,
            event_time,
        ) {
            events.push(event);
        }
    }
}

fn is_codex_event_msg_turn(value: &serde_json::Value) -> bool {
    if value.get("type").and_then(serde_json::Value::as_str) != Some("event_msg") {
        return false;
    }
    matches!(
        value
            .get("payload")
            .and_then(|payload| payload.get("type"))
            .and_then(serde_json::Value::as_str),
        Some("user_message" | "agent_message")
    )
}

fn extract_codex_message(value: &serde_json::Value) -> Option<String> {
    extract_typed_blocks(value, &["text", "input_text", "output_text"])
}

fn extract_typed_blocks(content: &serde_json::Value, allowed: &[&str]) -> Option<String> {
    if let Some(text) = content.as_str() {
        let trimmed = text.trim();
        return if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    let items = content.as_array()?;
    let mut parts = Vec::new();
    for item in items {
        if let Some(text) = item.as_str() {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed.to_string());
            }
            continue;
        }
        let kind = item.get("type").and_then(serde_json::Value::as_str);
        if kind.is_some_and(|value| !allowed.contains(&value)) {
            continue;
        }
        if kind.is_none() && item.get("text").is_none() {
            continue;
        }
        if let Some(text) = item.get("text").and_then(serde_json::Value::as_str) {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed.to_string());
            }
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

fn walk_jsonl_files(root: &Path, max_depth: usize, skip_dirs: &[&str]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    walk_jsonl_files_inner(root, 0, max_depth, skip_dirs, &mut files);
    files.sort();
    files
}

fn walk_jsonl_files_inner(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    skip_dirs: &[&str],
    files: &mut Vec<PathBuf>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let name = file_name(&path);
        if path.is_dir() {
            if skip_dirs
                .iter()
                .any(|skip| name.eq_ignore_ascii_case(skip))
            {
                continue;
            }
            if depth < max_depth {
                walk_jsonl_files_inner(&path, depth + 1, max_depth, skip_dirs, files);
            }
            continue;
        }
        if path.extension().and_then(|ext| ext.to_str()) == Some("jsonl") && path.is_file() {
            files.push(path);
        }
    }
}

fn json_timestamp(value: Option<&serde_json::Value>) -> Option<String> {
    let value = value?;
    if let Some(text) = value.as_str() {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let millis = value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|n| i64::try_from(n).ok()))?;
    epoch_millis_to_rfc3339(millis)
}

fn epoch_millis_to_rfc3339(millis: i64) -> Option<String> {
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|stamp| stamp.to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn file_mtime_rfc3339(path: &Path) -> String {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .map(|modified| {
            let stamp: chrono::DateTime<chrono::Utc> = modified.into();
            stamp.to_rfc3339_opts(SecondsFormat::Millis, true)
        })
        .unwrap_or_else(utc_now)
}

#[allow(clippy::too_many_arguments)]
fn finish_event(
    source: &str,
    session_id: &str,
    seq: i64,
    role: &str,
    space: &str,
    content: &str,
    metadata: serde_json::Value,
    event_time: String,
) -> Option<NewRawEvent> {
    let truncated = truncate_chars(content.trim(), MAX_EVENT_CHARS);
    if truncated.is_empty() {
        return None;
    }
    let (redacted, secrets_redacted) = redact_secrets(&truncated);
    if redacted.trim().is_empty() {
        return None;
    }
    let content_hash = sha256_hex(redacted.as_bytes());
    let event_time = if event_time.trim().is_empty() {
        utc_now()
    } else {
        event_time
    };
    Some(NewRawEvent {
        id: new_event_id(),
        source: source.to_string(),
        session_id: session_id.to_string(),
        seq,
        role: role.to_string(),
        space: space.to_string(),
        content: redacted,
        content_hash,
        metadata_json: metadata_json_with_secrets(metadata, secrets_redacted),
        event_time,
        ingested_at: utc_now(),
        secrets_redacted,
    })
}

fn source_status(
    conn: &Connection,
    source: &str,
    detected: bool,
) -> KoraResult<IngestSourceStatus> {
    let pending_pred = if table_has_column(conn, "raw_events", "processed_at")? {
        "processed_at IS NULL"
    } else {
        "consolidated = 0"
    };
    let sql = format!(
        "SELECT COUNT(*),
                COALESCE(SUM(CASE WHEN {pending_pred} THEN 1 ELSE 0 END), 0),
                MAX(event_time)
         FROM raw_events
         WHERE source = ?1"
    );
    let (event_count, pending_count, last_event_at): (i64, i64, Option<String>) =
        conn.query_row(&sql, [source], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
    Ok(IngestSourceStatus {
        source: source.to_string(),
        detected,
        event_count: usize_from_i64(event_count),
        pending_count: usize_from_i64(pending_count),
        last_event_at: last_event_at.filter(|value| !value.trim().is_empty()),
    })
}

fn secrets_redacted_total(conn: &Connection) -> KoraResult<usize> {
    if table_has_column(conn, "raw_events", "secrets_redacted")? {
        let total: i64 = conn.query_row(
            "SELECT COALESCE(SUM(secrets_redacted), 0) FROM raw_events",
            [],
            |row| row.get(0),
        )?;
        return Ok(usize_from_i64(total));
    }
    let mut stmt = conn.prepare("SELECT metadata_json FROM raw_events")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut total = 0usize;
    for row in rows {
        total = total.saturating_add(secrets_from_metadata(&row?));
    }
    Ok(total)
}

fn secrets_from_metadata(metadata_json: &str) -> usize {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(metadata_json) else {
        return 0;
    };
    value
        .get("secrets_redacted")
        .and_then(serde_json::Value::as_u64)
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or(0)
}

fn metadata_with_secrets(event: &NewRawEvent) -> String {
    let parsed = serde_json::from_str::<serde_json::Value>(&event.metadata_json)
        .unwrap_or_else(|_| serde_json::json!({ "raw_metadata": event.metadata_json }));
    metadata_json_with_secrets(parsed, event.secrets_redacted)
}

fn metadata_json_with_secrets(mut metadata: serde_json::Value, secrets_redacted: usize) -> String {
    if let Some(object) = metadata.as_object_mut() {
        object
            .entry("secrets_redacted".to_string())
            .or_insert_with(|| serde_json::json!(secrets_redacted));
        metadata.to_string()
    } else {
        serde_json::json!({
            "value": metadata,
            "secrets_redacted": secrets_redacted,
        })
        .to_string()
    }
}

fn table_has_column(conn: &Connection, table: &str, column: &str) -> KoraResult<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    for name in rows {
        if name? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

fn count_query(conn: &Connection, sql: &str) -> KoraResult<usize> {
    let total: i64 = conn.query_row(sql, [], |row| row.get(0))?;
    Ok(usize_from_i64(total))
}

fn usize_from_i64(value: i64) -> usize {
    usize::try_from(value.max(0)).unwrap_or(usize::MAX)
}

fn env_path(key: &str) -> Option<PathBuf> {
    let value = std::env::var_os(key)?;
    if value.is_empty() {
        None
    } else {
        Some(PathBuf::from(value))
    }
}

fn resolve_hf_home() -> Option<PathBuf> {
    if let Some(path) = env_path("HF_HOME") {
        return Some(path);
    }
    if cfg!(windows) {
        let fallback = PathBuf::from(r"D:\hf_cache");
        if fallback.exists() {
            return Some(fallback);
        }
    }
    None
}

fn extract_cursor_text(message: &serde_json::Value) -> Option<String> {
    let content = message.get("content").unwrap_or(message);
    if let Some(text) = content.as_str() {
        let trimmed = text.trim();
        return if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    let items = content.as_array()?;
    let mut parts = Vec::new();
    for item in items {
        let kind = item.get("type").and_then(serde_json::Value::as_str);
        if kind.is_some_and(|value| value != "text") {
            continue;
        }
        if let Some(text) = item.get("text").and_then(serde_json::Value::as_str) {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed.to_string());
            }
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

fn map_raw_event(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawEvent> {
    let consolidated: i64 = row.get(11)?;
    Ok(RawEvent {
        id: row.get(0)?,
        source: row.get(1)?,
        session_id: row.get(2)?,
        seq: row.get(3)?,
        role: row.get(4)?,
        space: row.get(5)?,
        content: row.get(6)?,
        content_hash: row.get(7)?,
        metadata_json: row.get(8)?,
        event_time: row.get(9)?,
        ingested_at: row.get(10)?,
        consolidated: consolidated != 0,
    })
}

fn collect_pem_spans(input: &str, spans: &mut Vec<(usize, usize)>) {
    let bytes = input.as_bytes();
    let mut search_from = 0;
    while let Some(rel) = find_from(bytes, search_from, b"-----BEGIN") {
        let begin = rel;
        let Some(header_end) = find_from(bytes, begin + 5, b"-----") else {
            break;
        };
        let after_begin = header_end + 5;
        let header = &input[begin..after_begin.min(input.len())];
        if !header.contains("PRIVATE KEY") {
            search_from = begin + 5;
            continue;
        }
        let Some(end_rel) = find_from(bytes, after_begin, b"-----END") else {
            break;
        };
        let Some(end_close) = find_from(bytes, end_rel + 8, b"-----") else {
            break;
        };
        let end = end_close + 5;
        if input[end_rel..end.min(input.len())].contains("PRIVATE KEY") {
            spans.push((begin, end.min(input.len())));
            search_from = end.min(input.len());
        } else {
            search_from = end_rel + 8;
        }
    }
}

fn collect_prefixed_token_spans(
    input: &str,
    prefix: &str,
    is_body: fn(u8) -> bool,
    min_body: usize,
    spans: &mut Vec<(usize, usize)>,
) {
    let bytes = input.as_bytes();
    let prefix_bytes = prefix.as_bytes();
    let mut i = 0;
    while i + prefix_bytes.len() <= bytes.len() {
        if bytes[i..].starts_with(prefix_bytes) && is_boundary_before(bytes, i) {
            let body_start = i + prefix_bytes.len();
            let mut end = body_start;
            while end < bytes.len() && is_body(bytes[end]) {
                end += 1;
            }
            if end - body_start >= min_body && is_boundary_after(bytes, end) {
                spans.push((i, end));
                i = end;
                continue;
            }
        }
        i += 1;
    }
}

fn collect_github_token_spans(input: &str, spans: &mut Vec<(usize, usize)>) {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if bytes[i] == b'g'
            && bytes[i + 1] == b'h'
            && matches!(bytes[i + 2], b'p' | b'o' | b'u' | b's' | b'r')
            && bytes[i + 3] == b'_'
            && is_boundary_before(bytes, i)
        {
            let body_start = i + 4;
            let mut end = body_start;
            while end < bytes.len() && is_alnum(bytes[end]) {
                end += 1;
            }
            if end - body_start >= 20 && is_boundary_after(bytes, end) {
                spans.push((i, end));
                i = end;
                continue;
            }
        }
        i += 1;
    }
}

fn collect_aws_key_spans(input: &str, spans: &mut Vec<(usize, usize)>) {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i + 20 <= bytes.len() {
        if bytes[i..].starts_with(b"AKIA") && is_boundary_before(bytes, i) {
            let body = &bytes[i + 4..i + 20];
            if body.iter().copied().all(is_aws_char) && is_boundary_after(bytes, i + 20) {
                spans.push((i, i + 20));
                i += 20;
                continue;
            }
        }
        i += 1;
    }
}

fn collect_bearer_jwt_spans(input: &str, spans: &mut Vec<(usize, usize)>) {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i + 10 <= bytes.len() {
        if bytes[i..].starts_with(b"Bearer") && is_boundary_before(bytes, i) {
            let mut cursor = i + 6;
            let ws_start = cursor;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor > ws_start && cursor + 3 <= bytes.len() && bytes[cursor..].starts_with(b"eyJ")
            {
                let mut end = cursor + 3;
                while end < bytes.len() && is_jwt_char(bytes[end]) {
                    end += 1;
                }
                if end > cursor + 3 {
                    spans.push((i, end));
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
}

fn collect_env_assignment_spans(input: &str, spans: &mut Vec<(usize, usize)>) {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'=' || bytes[i] == b':' {
            if let Some(span) = env_assignment_at(input, bytes, i) {
                spans.push(span);
            }
        }
        i += 1;
    }
}

fn env_assignment_at(input: &str, bytes: &[u8], sep: usize) -> Option<(usize, usize)> {
    let mut key_end = sep;
    while key_end > 0 && bytes[key_end - 1].is_ascii_whitespace() {
        key_end -= 1;
    }
    let mut key_start = key_end;
    while key_start > 0 && is_env_key_char(bytes[key_start - 1]) {
        key_start -= 1;
    }
    if key_start == key_end {
        return None;
    }
    let key = &input[key_start..key_end];
    if !is_secret_key_name(key) {
        return None;
    }
    let mut value_start = sep + 1;
    while value_start < bytes.len() && bytes[value_start].is_ascii_whitespace() {
        value_start += 1;
    }
    if value_start >= bytes.len() {
        return None;
    }
    let quote = match bytes[value_start] {
        b'"' | b'\'' => {
            value_start += 1;
            Some(bytes[value_start - 1])
        }
        _ => None,
    };
    let mut value_end = value_start;
    if let Some(quote) = quote {
        while value_end < bytes.len() && bytes[value_end] != quote {
            value_end += 1;
        }
    } else {
        while value_end < bytes.len()
            && !bytes[value_end].is_ascii_whitespace()
            && bytes[value_end] != b','
            && bytes[value_end] != b';'
        {
            value_end += 1;
        }
    }
    if value_end <= value_start {
        return None;
    }
    let value = &input[value_start..value_end];
    if !is_secret_value(value) {
        return None;
    }
    let redact_end = if quote.is_some() && value_end < bytes.len() {
        value_end + 1
    } else {
        value_end
    };
    let redact_start = if quote.is_some() {
        value_start - 1
    } else {
        value_start
    };
    Some((redact_start, redact_end))
}

fn apply_spans(input: &str, mut spans: Vec<(usize, usize)>) -> (String, usize) {
    spans.retain(|(start, end)| start < end && *end <= input.len());
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in spans {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    if merged.is_empty() {
        return (input.to_string(), 0);
    }
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    for (start, end) in &merged {
        out.push_str(&input[cursor..*start]);
        out.push_str(REDACTED);
        cursor = *end;
    }
    out.push_str(&input[cursor..]);
    (out, merged.len())
}

fn is_secret_key_name(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    upper.contains("API_KEY")
        || upper.contains("TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
}

fn is_secret_value(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.chars().count() < 12 {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    !(lower.starts_with("your_") || trimmed.starts_with('<'))
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    let count = input.chars().count();
    if count <= max_chars {
        return input.to_string();
    }
    let mut out: String = input.chars().take(max_chars).collect();
    out.push_str("...");
    out
}

fn space_from_folder(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('-');
    if cleaned.is_empty() || cleaned.len() > 64 || cleaned.starts_with('-') {
        "general".to_string()
    } else {
        cleaned.to_string()
    }
}

fn json_id(value: &serde_json::Value) -> Option<String> {
    if let Some(text) = value.as_str() {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Some(number) = value.as_i64() {
        return Some(number.to_string());
    }
    None
}

fn read_dir(path: &Path) -> KoraResult<Vec<fs::DirEntry>> {
    let mut entries = Vec::new();
    let iter = fs::read_dir(path).map_err(|source| KoraError::io(path, source))?;
    for entry in iter {
        entries.push(entry.map_err(|source| KoraError::io(path, source))?);
    }
    entries.sort_by_key(|entry| entry.file_name());
    Ok(entries)
}

fn read_to_string(path: &Path) -> KoraResult<String> {
    fs::read_to_string(path).map_err(|source| KoraError::io(path, source))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_string()
}

fn find_from(haystack: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|rel| from + rel)
}

fn is_boundary_before(bytes: &[u8], index: usize) -> bool {
    index == 0 || !is_token_continue(bytes[index - 1])
}

fn is_boundary_after(bytes: &[u8], index: usize) -> bool {
    index >= bytes.len() || !is_token_continue(bytes[index])
}

fn is_token_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
}

fn is_openai_key_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
}

fn is_alnum(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
}

fn is_aws_char(byte: u8) -> bool {
    byte.is_ascii_digit() || byte.is_ascii_uppercase()
}

fn is_jwt_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.' || byte == b'-'
}

fn is_env_key_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn new_event_id() -> String {
    let hex = Uuid::new_v4().simple().to_string();
    format!("evt_{}", &hex[..12])
}

fn utc_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}
