//! Offline Dreaming consolidator: pull unconsolidated L0 events, commit Inbox
//! proposals, and export WhisperFlow correction pairs.

use std::collections::HashMap;

use rusqlite::{params, Connection};
use serde_json::Value;

use crate::db::with_immediate_tx;
use crate::ingest::redact_secrets;
use crate::memory::list_memories;
use crate::tokenizer::estimate_tokens;
use crate::KoraResult;

const DEFAULT_MAX_EVENTS: usize = 60;
const DEFAULT_BUDGET_TOKENS: usize = 3_000;
const MEMORY_PREVIEW_LIMIT: usize = 20;
const MEMORY_SNIPPET_CHARS: usize = 160;
const BLOCKED_PREVIEW_CHARS: usize = 80;
const MAX_DREAM_EVENT_CHARS: usize = 900;
const MAX_PROPOSAL_CHARS: usize = 420;
const MIN_SIGNAL_CHARS: usize = 6;
const DREAM_PULL_GUIDANCE: &str = "Distill ONLY durable personal takeaways (1-2 concise standalone sentences, <= 220 chars) classified into profile, preference, principle, conclusion, or fact. Skip code snippets, LaTeX/article pastes, tool logs, one-off tasks, and casual chat. Always pass all returned event_ids (including auto-skipped noise) to commit so backlog drains cleanly.";

/// Options for [`dream_pull`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DreamPullOptions {
    pub source: Option<String>,
    pub space: Option<String>,
    pub max_events: usize,
    pub budget_tokens: usize,
}

impl Default for DreamPullOptions {
    fn default() -> Self {
        Self {
            source: None,
            space: None,
            max_events: DEFAULT_MAX_EVENTS,
            budget_tokens: DEFAULT_BUDGET_TOKENS,
        }
    }
}

/// One L0 event inside a dreaming episode.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DreamEventItem {
    pub id: String,
    pub source: String,
    pub session_id: String,
    pub occurred_at: String,
    pub role: String,
    pub text: String,
}

/// Chronological events that share a source and session.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DreamEpisode {
    pub source: String,
    pub session_id: String,
    pub events: Vec<DreamEventItem>,
}

/// Batch returned to a System-2 agent for consolidation.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DreamPullBatch {
    pub episodes: Vec<DreamEpisode>,
    pub event_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_noise_ids: Vec<String>,
    pub pending_raw_count: i64,
    pub token_estimate: usize,
    pub existing_memories_preview: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub guidance: String,
}

/// One structured memory candidate produced by a System-2 agent.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DreamProposalInput {
    pub text: String,
    pub kind: String,
    pub space: String,
    pub replaces_hint: Option<String>,
    pub rationale: Option<String>,
}

/// Commit payload for a completed dreaming pass.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DreamCommitInput {
    pub event_ids: Vec<String>,
    pub proposals: Vec<DreamProposalInput>,
    pub agent: String,
}

/// Proposal rejected by Kora-Gate safety checks.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DreamBlockedProposal {
    pub text_preview: String,
    pub reason: String,
    pub p_unsafe: f32,
}

/// Outcome of [`crate::KoraEngine::dream_commit`].
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DreamCommitReport {
    pub events_marked_processed: usize,
    pub proposals_created: Vec<String>,
    pub relations_recorded: usize,
    pub blocked_unsafe: Vec<DreamBlockedProposal>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected_low_quality: Vec<DreamBlockedProposal>,
}

/// Human-corrected WhisperFlow pair for ASR flywheel export.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WhisperCorrectionPair {
    pub event_id: String,
    pub occurred_at: String,
    pub raw_asr: String,
    pub corrected: String,
    pub domain_terms: Vec<String>,
}

/// Pull unconsolidated L0 events, grouped by session, under a token budget.
pub fn dream_pull(conn: &Connection, opts: &DreamPullOptions) -> KoraResult<DreamPullBatch> {
    let max_events = if opts.max_events == 0 {
        DEFAULT_MAX_EVENTS
    } else {
        opts.max_events
    };
    let budget_tokens = if opts.budget_tokens == 0 {
        DEFAULT_BUDGET_TOKENS
    } else {
        opts.budget_tokens
    };
    let source = opts
        .source
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let space = opts
        .space
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let pending_raw_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM raw_events WHERE consolidated = 0",
        [],
        |row| row.get(0),
    )?;

    let scan_limit = i64::try_from(max_events.saturating_mul(4).max(max_events)).unwrap_or(i64::MAX);
    let mut stmt = conn.prepare(
        "SELECT id, source, session_id, role, content, event_time
         FROM raw_events
         WHERE consolidated = 0
           AND (?1 IS NULL OR source = ?1)
         ORDER BY CASE WHEN role IN ('user', 'correction', 'voice') THEN 0 ELSE 1 END ASC,
                  event_time ASC,
                  id ASC
         LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![source, scan_limit], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
        ))
    })?;

    let mut selected = Vec::new();
    let mut skipped_noise_ids = Vec::new();
    let mut token_estimate = 0usize;
    for row in rows {
        if selected.len() >= max_events {
            break;
        }
        let (id, event_source, session_id, role, content, event_time) = row?;
        let (redacted, _) = redact_secrets(&content);
        let sanitized = sanitize_dream_event_text(&redacted);
        if is_low_signal_dream_noise(&role, &redacted, &sanitized) {
            skipped_noise_ids.push(id);
            continue;
        }
        let tokens = estimate_tokens(&sanitized);
        if !selected.is_empty() && token_estimate.saturating_add(tokens) > budget_tokens {
            break;
        }
        token_estimate = token_estimate.saturating_add(tokens);
        selected.push(DreamEventItem {
            id,
            source: event_source,
            session_id,
            occurred_at: event_time,
            role,
            text: sanitized,
        });
    }

    let mut event_ids: Vec<String> = selected.iter().map(|event| event.id.clone()).collect();
    event_ids.extend(skipped_noise_ids.iter().cloned());
    let episodes = group_episodes(selected);
    let existing_memories_preview = active_memory_preview(conn, space)?;

    Ok(DreamPullBatch {
        episodes,
        event_ids,
        skipped_noise_ids,
        pending_raw_count,
        token_estimate,
        existing_memories_preview,
        guidance: DREAM_PULL_GUIDANCE.to_string(),
    })
}

/// Mark the given event ids consolidated. Returns the number of rows updated.
pub fn mark_events_processed(
    conn: &Connection,
    event_ids: &[String],
    _now_rfc3339: &str,
) -> KoraResult<usize> {
    if event_ids.is_empty() {
        return Ok(0);
    }
    with_immediate_tx(conn, |tx| {
        let mut updated = 0usize;
        for id in event_ids {
            updated += tx.execute(
                "UPDATE raw_events SET consolidated = 1 WHERE id = ?1 AND consolidated = 0",
                [id],
            )?;
        }
        Ok(updated)
    })
}

/// Export WhisperFlow `(raw_asr, corrected)` pairs whose texts differ.
pub fn export_whisper_correction_pairs(
    conn: &Connection,
    limit: usize,
) -> KoraResult<Vec<WhisperCorrectionPair>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut stmt = conn.prepare(
        "SELECT id, event_time, metadata_json
         FROM raw_events
         WHERE source = 'whisperflow'
         ORDER BY event_time DESC, id ASC
         LIMIT ?1",
    )?;
    let rows = stmt.query_map([limit], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;

    let mut pairs = Vec::new();
    for row in rows {
        let (event_id, occurred_at, metadata_json) = row?;
        let Some(pair) = correction_pair_from_metadata(&event_id, &occurred_at, &metadata_json)
        else {
            continue;
        };
        pairs.push(pair);
    }
    Ok(pairs)
}

/// Stable relation name stored on `memory_relations.relation`.
#[must_use]
pub fn relation_label_name(label: crate::RelationLabel) -> &'static str {
    match label {
        crate::RelationLabel::Contradict => "CONTRADICT",
        crate::RelationLabel::Supersede => "SUPERSEDE",
        crate::RelationLabel::Duplicate => "DUPLICATE",
        crate::RelationLabel::Complement => "COMPLEMENT",
        crate::RelationLabel::Unrelated => "UNRELATED",
    }
}

/// Short preview used when a proposal is blocked.
#[must_use]
pub fn blocked_text_preview(text: &str) -> String {
    truncate_chars(text.trim(), BLOCKED_PREVIEW_CHARS)
}

/// Reject raw code dumps, terminal logs, LaTeX preambles, or un-distilled pastes
/// before they can pollute the user's Memory Inbox.
#[must_use]
pub fn reject_low_quality_proposal(text: &str) -> Option<&'static str> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().filter(|c| !c.is_whitespace()).count() < MIN_SIGNAL_CHARS {
        return Some("low_quality_too_short");
    }
    if trimmed.chars().count() > MAX_PROPOSAL_CHARS {
        return Some("low_quality_too_long");
    }
    if trimmed.contains("```")
        || trimmed.contains("diff --git ")
        || trimmed.contains("Traceback (most recent call last):")
        || trimmed.contains("Command exited with code")
        || trimmed.contains("\\documentclass")
        || trimmed.contains("\\begin{document}")
        || trimmed.contains("\\usepackage")
        || count_tree_glyphs(trimmed) >= 3
    {
        return Some("low_quality_code_or_dump");
    }
    None
}

fn sanitize_dream_event_text(raw: &str) -> String {
    let unwrapped = strip_agent_envelope_markup(raw);
    let collapsed = collapse_fenced_code_blocks(&unwrapped);
    let trimmed = collapsed.trim();
    if trimmed.chars().count() <= MAX_DREAM_EVENT_CHARS {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(MAX_DREAM_EVENT_CHARS).collect();
    out.push_str(" ... [truncated]");
    out
}

/// Strip agent host envelope blocks such as `<ADDITIONAL_METADATA>...</ADDITIONAL_METADATA>`
/// and unwrap `<USER_REQUEST>...</USER_REQUEST>` so Dreaming sees only clean human/agent prose.
fn strip_agent_envelope_markup(input: &str) -> String {
    let mut text = strip_xml_section(input, "<ADDITIONAL_METADATA>", "</ADDITIONAL_METADATA>");
    text = strip_xml_section(&text, "<SYSTEM_MESSAGE>", "</SYSTEM_MESSAGE>");
    text = strip_xml_section(&text, "<CONTEXT_SUMMARY>", "</CONTEXT_SUMMARY>");
    text = text
        .replace("<USER_REQUEST>", "")
        .replace("</USER_REQUEST>", "");
    text
}

fn strip_xml_section(input: &str, open_tag: &str, close_tag: &str) -> String {
    if !input.contains(open_tag) {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find(open_tag) {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + open_tag.len()..];
        if let Some(end) = after_open.find(close_tag) {
            rest = &after_open[end + close_tag.len()..];
        } else {
            // Unclosed trailing metadata block — drop the tail.
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

fn is_trivial_ack(prose: &str) -> bool {
    let compact: String = prose
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '。' | '，' | '！' | '？' | '、' | '.' | ',' | '!' | '?' | '~' | '…'
                )
        })
        .collect::<String>()
        .to_ascii_lowercase();
    if compact.chars().count() > 12 {
        return false;
    }
    matches!(
        compact.as_str(),
        "可以"
            | "可以你可以改"
            | "可以改"
            | "好的"
            | "好吧"
            | "好呀"
            | "行"
            | "行吧"
            | "嗯"
            | "嗯嗯"
            | "没问题"
            | "这次没问题了"
            | "开始吧"
            | "继续"
            | "继续吧"
            | "可以开干"
            | "编译吧"
            | "谢谢"
            | "感谢"
            | "ok"
            | "okay"
            | "yes"
            | "yep"
            | "sure"
            | "goahead"
            | "continue"
            | "proceed"
            | "done"
            | "thanks"
            | "thankyou"
            | "lgtm"
    )
}

fn collapse_fenced_code_blocks(input: &str) -> String {
    if !input.contains("```") {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len().min(MAX_DREAM_EVENT_CHARS + 64));
    let mut in_fence = false;
    for line in input.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            if !in_fence {
                in_fence = true;
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str("[code block omitted]\n");
            } else {
                in_fence = false;
            }
            continue;
        }
        if !in_fence {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn is_low_signal_dream_noise(role: &str, raw: &str, sanitized: &str) -> bool {
    let prose = sanitized
        .replace("[code block omitted]", "")
        .replace("... [truncated]", "");
    let non_ws_chars = prose.chars().filter(|c| !c.is_whitespace()).count();
    if non_ws_chars < MIN_SIGNAL_CHARS || is_trivial_ack(&prose) {
        return true;
    }
    let raw_trimmed = raw.trim();
    // Skip raw JSON/array payloads or terminal/diff/directory dumps.
    if raw_trimmed.len() > 300
        && ((raw_trimmed.starts_with('{') && raw_trimmed.ends_with('}'))
            || (raw_trimmed.starts_with('[') && raw_trimmed.ends_with(']')))
    {
        return true;
    }
    if count_tree_glyphs(raw_trimmed) >= 5 {
        return true;
    }
    if raw_trimmed.contains("Command exited with code")
        || raw_trimmed.contains("Traceback (most recent call last):")
        || raw_trimmed.contains("diff --git ")
    {
        return true;
    }
    let latex_macros = count_latex_macros(raw_trimmed);
    if latex_macros >= 4 && !role.eq_ignore_ascii_case("correction") && non_ws_chars > 250 {
        return true;
    }
    // Assistant replies that are mostly code dumps have minimal memory signal.
    if role.eq_ignore_ascii_case("assistant")
        && raw_trimmed.contains("```")
        && raw_trimmed.len() > 500
        && non_ws_chars * 3 < raw_trimmed.chars().count()
    {
        return true;
    }
    false
}

fn count_tree_glyphs(text: &str) -> usize {
    text.matches("├──").count() + text.matches("└──").count()
}

fn count_latex_macros(text: &str) -> usize {
    text.matches("\\begin{").count()
        + text.matches("\\section{").count()
        + text.matches("\\subsection{").count()
        + text.matches("\\usepackage").count()
        + text.matches("\\documentclass").count()
}

fn group_episodes(events: Vec<DreamEventItem>) -> Vec<DreamEpisode> {
    let mut episodes: Vec<DreamEpisode> = Vec::new();
    let mut index: HashMap<(String, String), usize> = HashMap::new();
    for event in events {
        let key = (event.source.clone(), event.session_id.clone());
        if let Some(&slot) = index.get(&key) {
            episodes[slot].events.push(event);
            continue;
        }
        index.insert(key, episodes.len());
        episodes.push(DreamEpisode {
            source: event.source.clone(),
            session_id: event.session_id.clone(),
            events: vec![event],
        });
    }
    episodes
}

fn active_memory_preview(conn: &Connection, space: Option<&str>) -> KoraResult<Vec<String>> {
    let memories = list_memories(conn, Some("active"), space, false, MEMORY_PREVIEW_LIMIT)?;
    Ok(memories
        .into_iter()
        .map(|memory| {
            format!(
                "{}: {}",
                memory.id,
                truncate_chars(memory.text.trim(), MEMORY_SNIPPET_CHARS)
            )
        })
        .collect())
}

fn correction_pair_from_metadata(
    event_id: &str,
    occurred_at: &str,
    metadata_json: &str,
) -> Option<WhisperCorrectionPair> {
    let value: Value = serde_json::from_str(metadata_json).ok()?;
    let raw = json_first_str(&value, &["raw_text", "raw_asr", "asr_raw"])?;
    let corrected = json_first_str(
        &value,
        &[
            "corrected_text",
            "corrected",
            "final_text",
            "user_corrected",
        ],
    )?;
    if raw.trim().is_empty() || corrected.trim().is_empty() {
        return None;
    }
    if raw.trim() == corrected.trim() {
        return None;
    }
    let (raw_asr, _) = redact_secrets(raw.trim());
    let (corrected, _) = redact_secrets(corrected.trim());
    if raw_asr.trim().is_empty() || corrected.trim().is_empty() {
        return None;
    }
    Some(WhisperCorrectionPair {
        event_id: event_id.to_string(),
        occurred_at: occurred_at.to_string(),
        raw_asr,
        corrected,
        domain_terms: json_string_array(&value, &["hotwords", "domain_terms", "diff_terms"]),
    })
}

fn json_first_str<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(text) = value.get(*key).and_then(Value::as_str) {
            if !text.trim().is_empty() {
                return Some(text);
            }
        }
    }
    None
}

fn json_string_array(value: &Value, keys: &[&str]) -> Vec<String> {
    for key in keys {
        let Some(items) = value.get(*key).and_then(Value::as_array) else {
            continue;
        };
        let mut out = Vec::new();
        for item in items {
            if let Some(text) = item.as_str() {
                let text = text.trim();
                if !text.is_empty() {
                    out.push(text.to_string());
                }
            }
        }
        return out;
    }
    Vec::new()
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
