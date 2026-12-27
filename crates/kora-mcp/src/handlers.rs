//! MCP method handlers over [`kora_core::KoraEngine`].

use std::collections::HashMap;
use std::path::Path;

use kora_core::{
    DreamCommitInput, DreamProposalInput, DreamPullOptions, FindScope, KoraEngine,
    LocalBilingualEmbedder, NoteInput, ProposeMemoryInput, SafetyLabel, UnifiedFindQuery,
    DEFAULT_CONTEXT_TOKENS, DEFAULT_GLOSSARY_TOKENS, HASH_CONFLICT_THRESHOLD,
    NEURAL_CONFLICT_THRESHOLD,
};
use serde_json::{json, Map, Value};

use crate::protocol::{self, ParsedLine};
use crate::{PROTOCOL_VERSION, SERVER_NAME, SERVER_VERSION};

const CONTEXT_URI: &str = "kora://context";
const SPACES_URI: &str = "kora://spaces";
const GLOSSARY_URI: &str = "kora://glossary";
const FIND_DEFAULT_LIMIT: usize = 8;
const FIND_MAX_LIMIT: usize = 50;
const READ_MAX_IDS: usize = 5;
const DREAM_DEFAULT_MAX_EVENTS: usize = 60;
const DREAM_MAX_EVENTS: usize = 200;
const DREAM_DEFAULT_BUDGET_TOKENS: usize = 3_000;
const DREAM_MAX_BUDGET_TOKENS: usize = 12_000;
const DREAM_DEFAULT_AGENT: &str = "kora-dream";
const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];

struct ProtocolError {
    code: i64,
    message: String,
}

impl ProtocolError {
    fn method_not_found(message: impl Into<String>) -> Self {
        Self {
            code: protocol::METHOD_NOT_FOUND,
            message: message.into(),
        }
    }

    fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: protocol::INVALID_PARAMS,
            message: message.into(),
        }
    }

    fn internal(message: impl Into<String>) -> Self {
        Self {
            code: protocol::INTERNAL_ERROR,
            message: message.into(),
        }
    }
}

/// Process-local MCP server bound to one Kora home.
pub struct McpServer {
    engine: KoraEngine,
}

impl McpServer {
    /// Open the vault at `kora_home`, or the resolved default when `kora_home` is `None`.
    ///
    /// # Errors
    ///
    /// Returns an error when the vault directory or SQLite index cannot be opened.
    pub fn open(kora_home: Option<&Path>) -> anyhow::Result<Self> {
        let engine = KoraEngine::open_auto_lazy(kora_home).map_err(|err| anyhow::anyhow!(err))?;
        Ok(Self { engine })
    }

    /// Handle one JSON-RPC line.
    ///
    /// Returns `None` for blank lines and notifications so the caller writes nothing.
    #[must_use]
    pub fn handle_line(&self, line: &str) -> Option<String> {
        match protocol::parse_line(line) {
            ParsedLine::Empty | ParsedLine::Notification => None,
            ParsedLine::Error { id, code, message } => {
                Some(protocol::encode_error(id, code, message))
            }
            ParsedLine::Request { id, method, params } => {
                Some(dispatch(&self.engine, id, &method, params))
            }
        }
    }
}

fn dispatch(engine: &KoraEngine, id: Value, method: &str, params: Value) -> String {
    let result = match method {
        "initialize" => Ok(initialize_result(&params)),
        "ping" => Ok(json!({})),
        "resources/list" => Ok(resources_list()),
        "resources/read" => read_resource(engine, &params),
        "tools/list" => Ok(tools_list()),
        "tools/call" => call_tool(engine, &params),
        "prompts/list" => Ok(prompts_list()),
        "prompts/get" => get_prompt(&params),
        other => Err(ProtocolError::method_not_found(format!(
            "Method not found: {other}"
        ))),
    };
    match result {
        Ok(value) => protocol::encode_result(id, value),
        Err(err) => protocol::encode_error(id, err.code, &err.message),
    }
}

fn initialize_result(params: &Value) -> Value {
    json!({
        "protocolVersion": negotiated_protocol_version(params),
        "capabilities": {
            "tools": {},
            "resources": {},
            "prompts": {}
        },
        "serverInfo": {
            "name": SERVER_NAME,
            "version": SERVER_VERSION
        }
    })
}

fn negotiated_protocol_version(params: &Value) -> &'static str {
    let requested = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or("");
    SUPPORTED_PROTOCOL_VERSIONS
        .iter()
        .copied()
        .find(|version| *version == requested)
        .unwrap_or(PROTOCOL_VERSION)
}

fn resources_list() -> Value {
    json!({
        "resources": [
            {
                "uri": CONTEXT_URI,
                "name": "Personal context",
                "description": "Markdown profile of approved personal context. Inbox and superseded memory text is omitted. A trailing HTML comment reports inbox_pending.",
                "mimeType": "text/markdown"
            },
            {
                "uri": SPACES_URI,
                "name": "Spaces",
                "description": "JSON list of domain spaces and note counts.",
                "mimeType": "application/json"
            },
            {
                "uri": GLOSSARY_URI,
                "name": "Domain glossary",
                "description": "JSON dual-channel glossary with terms, prompt, hotwords, and token_estimate.",
                "mimeType": "application/json"
            }
        ]
    })
}

fn read_resource(engine: &KoraEngine, params: &Value) -> Result<Value, ProtocolError> {
    let uri = required_str(params, "uri").map_err(ProtocolError::invalid_params)?;
    match uri {
        CONTEXT_URI => context_resource(engine).map_err(ProtocolError::internal),
        SPACES_URI => {
            let spaces = engine
                .list_spaces()
                .map_err(|err| ProtocolError::internal(err.to_string()))?;
            let text = serde_json::to_string(&spaces)
                .map_err(|err| ProtocolError::internal(err.to_string()))?;
            Ok(resource_contents(SPACES_URI, "application/json", text))
        }
        GLOSSARY_URI => {
            let glossary = engine
                .export_glossary(None, DEFAULT_GLOSSARY_TOKENS)
                .map_err(|err| ProtocolError::internal(err.to_string()))?;
            let text = serde_json::to_string(&glossary)
                .map_err(|err| ProtocolError::internal(err.to_string()))?;
            Ok(resource_contents(GLOSSARY_URI, "application/json", text))
        }
        other => Err(ProtocolError::method_not_found(format!(
            "unknown resource: {other}"
        ))),
    }
}

fn context_resource(engine: &KoraEngine) -> Result<Value, String> {
    let context = engine
        .compile_context(None, None, DEFAULT_CONTEXT_TOKENS)
        .map_err(|err| err.to_string())?;
    Ok(resource_contents(
        CONTEXT_URI,
        "text/markdown",
        context_markdown(&context.profile_markdown, context.pending_inbox_count),
    ))
}

/// Profile markdown plus a machine-readable pending count.
///
/// The comment is not inbox text. Unapproved proposals stay out of the body.
fn context_markdown(profile_markdown: &str, pending_inbox_count: i64) -> String {
    let mut text = profile_markdown.to_string();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("<!-- inbox_pending: {pending_inbox_count} -->\n"));
    text
}

fn resource_contents(uri: &str, mime: &str, text: String) -> Value {
    json!({
        "contents": [{
            "uri": uri,
            "mimeType": mime,
            "text": text
        }]
    })
}

fn tools_list() -> Value {
    json!({
        "tools": [
            tool_def(
                "kora_context",
                "Load the user's approved personal profile, relevant active memories for the current space or topic, and available spaces. Call at the start of a session or when switching domains. Never returns unapproved inbox or superseded items.",
                schema(
                    &[
                        ("space", string_prop("Domain space to focus on.")),
                        ("topic", string_prop("Current task or topic used to surface relevant active memories.")),
                        ("budget_tokens", int_prop("Token budget for the profile section. Default 600.")),
                    ],
                    &[],
                ),
            ),
            tool_def(
                "kora_find",
                "Unified bilingual (CJK + English) search and browse across personal vault notes, active memories, and optional knowledge-graph neighbors.",
                schema(
                    &[
                        ("query", string_prop("Search query. Omit to browse recent notes and active memories.")),
                        ("scope", json!({"type": "string", "enum": ["all", "notes", "memories"], "description": "Which collections to search. Default all."})),
                        ("space", string_prop("Domain space filter.")),
                        ("related_to", string_prop("Entity or wikilink term for 1-hop graph neighbor expansion.")),
                        ("limit", int_prop("Maximum hits. Default 8, max 50.")),
                    ],
                    &[],
                ),
            ),
            tool_def(
                "kora_read",
                "Read full Markdown content, metadata, wikilinks, and backlinks of one or more notes by id or title.",
                schema(
                    &[
                        ("id", string_prop("Single note ID.")),
                        ("ids", json!({"type": "array", "items": {"type": "string"}, "description": "Up to 5 note IDs to read in one call."})),
                        ("title", string_prop("Lookup a note by exact or partial title when its ID is unknown.")),
                    ],
                    &[],
                ),
            ),
            tool_def(
                "kora_write",
                "Create a new note or update/append to an existing note in the personal vault. Indexed and graph-linked immediately.",
                schema(
                    &[
                        ("title", string_prop("Note title. Required when creating; omitted updates keep the existing title.")),
                        ("body", string_prop("Markdown content to write or append.")),
                        ("id", string_prop("Existing note ID to update or append to.")),
                        ("mode", json!({"type": "string", "enum": ["create", "replace", "append"], "description": "Defaults to create when id is absent, replace when id is present."})),
                        ("space", string_prop("Domain space. Default general on create; omitted updates keep the existing space.")),
                        ("tags", json!({"type": "array", "items": {"type": "string"}, "description": "Tags. Omitted updates keep existing tags."})),
                        ("source", string_prop("Provenance label. Default kora-mcp.")),
                    ],
                    &["body"],
                ),
            ),
            tool_def(
                "kora_remember",
                "Propose a durable personal preference, principle, habit, or cross-project conclusion into Kora's Memory Inbox for human confirmation. Never store repo-local lint rules, build commands, or secrets.",
                schema(
                    &[
                        ("content", string_prop("Concise standalone takeaway (1-2 sentences).")),
                        ("category", json!({"type": "string", "enum": ["profile", "preference", "principle", "conclusion", "fact"], "description": "Memory category."})),
                        ("space", string_prop("Domain space. Default general.")),
                        ("replaces", string_prop("Older memory ID or hint that this memory should supersede after human approval.")),
                        ("sources", json!({"type": "array", "items": {"type": "string"}, "description": "Supporting note IDs."})),
                        ("agent", string_prop("Originating agent label, such as cursor, claude-code, or antigravity.")),
                    ],
                    &["content"],
                ),
            ),
            tool_def(
                "kora_dream",
                "Offline memory dreaming over local L0 session records. Call action='pull' to get noise-filtered, human-first episodes (code blocks collapsed; bulk dumps listed in skipped_noise_ids), then call action='commit' with ALL returned event_ids and ONLY concise (1-2 sentence, <= 220 char) durable memories strictly classified into profile/preference/principle/conclusion/fact. Never commit code snippets, LaTeX/article pastes, logs, or one-off tasks. Proposals always stage in Inbox for human review.",
                schema(
                    &[
                        ("action", json!({"type": "string", "enum": ["pull", "commit"], "description": "pull returns noise-filtered episodes + event_ids; commit marks event_ids processed and stages concise Inbox proposals."})),
                        ("source", string_prop("Optional L0 source filter for pull, such as antigravity, cursor, or whisperflow.")),
                        ("space", string_prop("Optional domain space filter for pull memory preview.")),
                        ("max_events", int_prop("Maximum high-signal events to pull. Default 60, max 200.")),
                        ("budget_tokens", int_prop("Token budget for pulled event text. Default 3000, max 12000.")),
                        ("event_ids", json!({"type": "array", "items": {"type": "string"}, "description": "All event IDs returned by pull (including skipped_noise_ids) to mark processed on commit."})),
                        ("proposals", json!({"type": "array", "items": {"type": "object", "additionalProperties": false, "properties": {"text": {"type": "string", "description": "1-2 concise standalone sentences (<= 220 chars), no code blocks or raw pastes."}, "kind": {"type": "string", "enum": ["profile", "preference", "principle", "conclusion", "fact"]}, "space": {"type": "string"}, "replaces_hint": {"type": "string"}, "rationale": {"type": "string"}}, "required": ["text"]}, "description": "Distilled durable memory proposals for commit. Omit or pass [] when a batch contains no lasting memories."})),
                        ("agent", string_prop("Originating agent label. Default kora-dream.")),
                    ],
                    &["action"],
                ),
            ),
        ]
    })
}

fn tool_def(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
    })
}

fn schema(properties: &[(&str, Value)], required: &[&str]) -> Value {
    let mut map = Map::new();
    for (name, value) in properties {
        map.insert((*name).to_string(), value.clone());
    }
    json!({
        "type": "object",
        "properties": map,
        "required": required,
        "additionalProperties": false
    })
}

fn string_prop(description: &str) -> Value {
    json!({"type": "string", "description": description})
}

fn int_prop(description: &str) -> Value {
    json!({"type": "integer", "description": description})
}

fn call_tool(engine: &KoraEngine, params: &Value) -> Result<Value, ProtocolError> {
    let object = expect_object(params).map_err(ProtocolError::invalid_params)?;
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtocolError::invalid_params("tools/call requires a string name"))?;
    let arguments = match object.get("arguments") {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(Value::Object(map)) => Value::Object(map.clone()),
        Some(_) => return Ok(tool_content("arguments must be an object", true)),
    };
    let outcome = match name {
        "kora_context" => kora_context(engine, &arguments),
        "kora_find" => kora_find(engine, &arguments),
        "kora_read" => kora_read(engine, &arguments),
        "kora_write" => kora_write(engine, &arguments),
        "kora_remember" => kora_remember(engine, &arguments),
        "kora_dream" => kora_dream(engine, &arguments),
        other => {
            return Err(ProtocolError::method_not_found(format!(
                "unknown tool: {other}"
            )));
        }
    };
    match outcome {
        Ok(value) => {
            let text = serde_json::to_string(&value)
                .map_err(|err| ProtocolError::internal(err.to_string()))?;
            Ok(tool_content(&text, false))
        }
        Err(message) => Ok(tool_content(&message, true)),
    }
}

fn tool_content(text: &str, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": is_error
    })
}

fn kora_context(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let budget = optional_usize(args, "budget_tokens", DEFAULT_CONTEXT_TOKENS)?;
    let space = optional_space(args)?;
    let topic = optional_owned(args, "topic")?;
    let context = engine
        .compile_context(space, topic.as_deref(), budget)
        .map_err(|err| err.to_string())?;
    serde_json::to_value(context).map_err(|err| err.to_string())
}

fn kora_find(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let query = optional_owned(args, "query")?;
    let scope = parse_find_scope(args)?;
    let space = optional_owned(args, "space")?;
    let related_to = optional_owned(args, "related_to")?;
    let limit = optional_find_limit(args)?;
    let result = engine
        .unified_find(&UnifiedFindQuery {
            query,
            scope,
            space,
            related_to,
            limit,
        })
        .map_err(|err| err.to_string())?;
    serde_json::to_value(result).map_err(|err| err.to_string())
}

fn kora_read(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let ids = optional_string_array(args, "ids")?;
    let id = optional_owned(args, "id")?;
    let title = optional_owned(args, "title")?;
    if let Some(ids) = ids.filter(|items| !items.is_empty()) {
        let ids: Vec<String> = ids.into_iter().take(READ_MAX_IDS).collect();
        let mut notes = Vec::with_capacity(ids.len());
        for note_id in ids {
            let note = engine
                .get_note(&note_id)
                .map_err(|err| format!("note not found: {note_id} ({err})"))?;
            notes.push(note);
        }
        return Ok(json!({ "notes": notes }));
    }
    if let Some(id) = id {
        let note = engine.get_note(&id).map_err(|err| err.to_string())?;
        return serde_json::to_value(note).map_err(|err| err.to_string());
    }
    if let Some(title) = title {
        let record = engine
            .find_note_by_title(&title)
            .map_err(|err| err.to_string())?
            .ok_or_else(|| format!("note not found for title: {title}"))?;
        let note = engine.get_note(&record.id).map_err(|err| err.to_string())?;
        return serde_json::to_value(note).map_err(|err| err.to_string());
    }
    Err("provide id, ids, or title".to_string())
}

fn kora_write(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let body = required_arg_str(args, "body")?;
    let id = optional_owned(args, "id")?;
    let mode = parse_write_mode(args, id.is_some())?;
    match mode {
        WriteMode::Append => {
            let id = id.ok_or_else(|| "append requires id".to_string())?;
            let note = engine
                .append_to_note(&id, body)
                .map_err(|err| err.to_string())?;
            serde_json::to_value(note).map_err(|err| err.to_string())
        }
        WriteMode::Replace => {
            let id = id.ok_or_else(|| "replace requires id".to_string())?;
            let existing = engine.get_note(&id).map_err(|err| err.to_string())?;
            let input = NoteInput {
                title: optional_owned(args, "title")?.unwrap_or(existing.meta.title),
                body: body.to_string(),
                space: optional_owned(args, "space")?.unwrap_or(existing.meta.space),
                tags: optional_string_array(args, "tags")?.unwrap_or(existing.meta.tags),
                source: optional_owned(args, "source")?.unwrap_or(existing.meta.source),
            };
            engine
                .update_note(&id, &input)
                .map_err(|err| err.to_string())?;
            let note = engine.get_note(&id).map_err(|err| err.to_string())?;
            serde_json::to_value(note).map_err(|err| err.to_string())
        }
        WriteMode::Create => {
            if id.is_some() {
                return Err("create does not take id; omit id or use replace/append".to_string());
            }
            let title = required_arg_str(args, "title")?;
            let input = NoteInput {
                title: title.to_string(),
                body: body.to_string(),
                space: optional_space(args)?.unwrap_or("general").to_string(),
                tags: optional_string_array(args, "tags")?.unwrap_or_default(),
                source: optional_owned(args, "source")?.unwrap_or_else(|| "kora-mcp".to_string()),
            };
            let record = engine.create_note(&input).map_err(|err| err.to_string())?;
            let note = engine.get_note(&record.id).map_err(|err| err.to_string())?;
            serde_json::to_value(note).map_err(|err| err.to_string())
        }
    }
}

fn kora_remember(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let category = optional_owned(args, "category")?;
    if let Some(category) = category.as_deref() {
        parse_memory_category(category)?;
    }
    let input = ProposeMemoryInput {
        text: required_arg_str(args, "content")?.to_string(),
        kind: category,
        space: optional_owned(args, "space")?,
        importance: None,
        source_agent: optional_owned(args, "agent")?,
        source_doc_ids: optional_string_array(args, "sources")?.unwrap_or_default(),
        supersedes_hint: optional_owned(args, "replaces")?,
    };
    let analysis = engine
        .analyze_memory_proposal(&input.text, input.space.as_deref(), "agent_proposal")
        .map_err(|err| err.to_string())?;
    if let Some(analysis) = analysis.as_ref() {
        if analysis.safety.label == SafetyLabel::Unsafe && analysis.safety.p_unsafe >= 0.75 {
            return Err(
                "Kora-Gate flagged potential prompt injection / unsafe content; the proposal was not written to the inbox."
                    .to_string(),
            );
        }
    }
    let record = engine
        .propose_memory(&input)
        .map_err(|err| err.to_string())?;
    let threshold = conflict_threshold(engine)?;
    let candidates = engine
        .find_conflict_candidates(&record.text, Some(&record.space), threshold, 3)
        .map_err(|err| err.to_string())?;
    let mut payload = json!({
        "id": record.id,
        "status": "inbox",
        "space": record.space,
        "category": record.kind.as_str(),
        "conflict_candidates_count": candidates.len(),
    });
    if let Some(analysis) = analysis {
        payload["gate_analysis"] = serde_json::to_value(analysis).map_err(|err| err.to_string())?;
    }
    Ok(payload)
}

fn kora_dream(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let action = required_arg_str(args, "action")?.trim();
    match action {
        "pull" => {
            let max_events = optional_usize(args, "max_events", DREAM_DEFAULT_MAX_EVENTS)?;
            let budget_tokens = optional_usize(args, "budget_tokens", DREAM_DEFAULT_BUDGET_TOKENS)?;
            let opts = DreamPullOptions {
                source: optional_owned(args, "source")?,
                space: optional_owned(args, "space")?,
                max_events: if max_events == 0 {
                    DREAM_DEFAULT_MAX_EVENTS
                } else {
                    max_events.min(DREAM_MAX_EVENTS)
                },
                budget_tokens: if budget_tokens == 0 {
                    DREAM_DEFAULT_BUDGET_TOKENS
                } else {
                    budget_tokens.min(DREAM_MAX_BUDGET_TOKENS)
                },
            };
            let batch = engine.dream_pull(&opts).map_err(|err| err.to_string())?;
            serde_json::to_value(batch).map_err(|err| err.to_string())
        }
        "commit" => {
            let input = DreamCommitInput {
                event_ids: optional_string_array(args, "event_ids")?.unwrap_or_default(),
                proposals: optional_dream_proposals(args)?,
                agent: optional_owned(args, "agent")?
                    .unwrap_or_else(|| DREAM_DEFAULT_AGENT.to_string()),
            };
            let report = engine.dream_commit(&input).map_err(|err| err.to_string())?;
            serde_json::to_value(report).map_err(|err| err.to_string())
        }
        other => Err(format!("action must be pull or commit (got {other})")),
    }
}

fn optional_dream_proposals(args: &Value) -> Result<Vec<DreamProposalInput>, String> {
    match args.get("proposals") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Some(object) = item.as_object() else {
                    return Err("proposals must be an array of objects".to_string());
                };
                let text = object
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| "proposal text is required".to_string())?;
                out.push(DreamProposalInput {
                    text: text.to_string(),
                    kind: object
                        .get("kind")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .unwrap_or("conclusion")
                        .to_string(),
                    space: object
                        .get("space")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .unwrap_or("general")
                        .to_string(),
                    replaces_hint: object
                        .get("replaces_hint")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_string),
                    rationale: object
                        .get("rationale")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_string),
                });
            }
            Ok(out)
        }
        Some(_) => Err("proposals must be an array of objects".to_string()),
    }
}

fn conflict_threshold(engine: &KoraEngine) -> Result<f32, String> {
    let model = engine
        .status()
        .map_err(|err| err.to_string())?
        .embedder_model;
    if model == LocalBilingualEmbedder::MODEL {
        Ok(HASH_CONFLICT_THRESHOLD)
    } else {
        Ok(NEURAL_CONFLICT_THRESHOLD)
    }
}

fn prompts_list() -> Value {
    json!({
        "prompts": [
            {
                "name": "distill-notes",
                "description": "Read recent notes in a space, then propose durable personal takeaways into the Memory Inbox.",
                "arguments": [{
                    "name": "space",
                    "description": "Domain space whose recent notes should be distilled.",
                    "required": true
                }]
            },
            {
                "name": "review-conflicts",
                "description": "Review active memories for outdated or conflicting items and propose replacements into the Inbox.",
                "arguments": [{
                    "name": "space",
                    "description": "Optional domain space. Omit to review the whole vault.",
                    "required": false
                }]
            }
        ]
    })
}

fn get_prompt(params: &Value) -> Result<Value, ProtocolError> {
    let object = expect_object(params).map_err(ProtocolError::invalid_params)?;
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtocolError::invalid_params("prompts/get requires a string name"))?;
    let arguments =
        prompt_arguments(object.get("arguments")).map_err(ProtocolError::invalid_params)?;
    let (description, text) = match name {
        "distill-notes" => {
            let space = arguments
                .get("space")
                .map(String::as_str)
                .unwrap_or("")
                .trim();
            if space.is_empty() {
                return Err(ProtocolError::invalid_params(
                    "distill-notes requires a space argument",
                ));
            }
            (
                "Distill durable personal takeaways from one Kora space into the Inbox.",
                distill_notes_prompt(space),
            )
        }
        "review-conflicts" => {
            let space = arguments.get("space").map(String::as_str);
            (
                "Review active memories and propose Inbox replacements for conflicts.",
                review_conflicts_prompt(space),
            )
        }
        other => {
            return Err(ProtocolError::method_not_found(format!(
                "unknown prompt: {other}"
            )));
        }
    };
    Ok(json!({
        "description": description,
        "messages": [{
            "role": "user",
            "content": { "type": "text", "text": text }
        }]
    }))
}

fn prompt_arguments(value: Option<&Value>) -> Result<HashMap<String, String>, String> {
    let Some(value) = value else {
        return Ok(HashMap::new());
    };
    if value.is_null() {
        return Ok(HashMap::new());
    }
    let Some(object) = value.as_object() else {
        return Err("prompt arguments must be an object".to_string());
    };
    let mut out = HashMap::new();
    for (key, item) in object {
        let Some(text) = item.as_str() else {
            return Err(format!("prompt argument {key} must be a string"));
        };
        out.insert(key.clone(), text.to_string());
    }
    Ok(out)
}

fn distill_notes_prompt(space: &str) -> String {
    format!(
        "Distill durable personal knowledge from the Kora space \"{space}\". \
Repo-local lint rules, build commands, and secrets stay out of Kora.\n\
1. Call kora_find with space \"{space}\" to browse recent notes.\n\
2. Call kora_read on the notes that matter, using id, ids, or title.\n\
3. Synthesize 3-5 durable personal preferences, principles, or conclusions grounded in those notes.\n\
4. Submit each takeaway with kora_remember, setting sources to the note ids you used.\n\
Proposals stay in the Memory Inbox until the user approves them in Kora. Do not treat unapproved inbox text as active guidance."
    )
}

fn review_conflicts_prompt(space: Option<&str>) -> String {
    let scope = match space.map(str::trim).filter(|value| !value.is_empty()) {
        Some(space) => format!(" in space \"{space}\""),
        None => String::new(),
    };
    format!(
        "Review active Kora memories{scope}. Detect contradictions or outdated decisions.\n\
1. Call kora_find with scope \"memories\"{scope} to inspect active memories.\n\
2. When a newer conclusion should replace an older memory after human approval, call kora_remember and set replaces to the older memory id.\n\
Do not rewrite repo-local rules, and do not treat inbox or superseded text as current guidance until the user approves the replacement in Kora."
    )
}

#[derive(Clone, Copy)]
enum WriteMode {
    Create,
    Replace,
    Append,
}

fn parse_write_mode(args: &Value, id_present: bool) -> Result<WriteMode, String> {
    match optional_str(args, "mode")?.map(str::trim) {
        None | Some("") => {
            if id_present {
                Ok(WriteMode::Replace)
            } else {
                Ok(WriteMode::Create)
            }
        }
        Some("create") => Ok(WriteMode::Create),
        Some("replace") => Ok(WriteMode::Replace),
        Some("append") => Ok(WriteMode::Append),
        Some(other) => Err(format!(
            "mode must be create, replace, or append (got {other})"
        )),
    }
}

fn parse_find_scope(args: &Value) -> Result<FindScope, String> {
    match optional_str(args, "scope")?.map(str::trim) {
        None | Some("") | Some("all") => Ok(FindScope::All),
        Some("notes") => Ok(FindScope::Notes),
        Some("memories") => Ok(FindScope::Memories),
        Some(other) => Err(format!(
            "scope must be all, notes, or memories (got {other})"
        )),
    }
}

fn parse_memory_category(category: &str) -> Result<(), String> {
    match category {
        "profile" | "preference" | "principle" | "conclusion" | "fact" => Ok(()),
        other => Err(format!(
            "category must be profile, preference, principle, conclusion, or fact (got {other})"
        )),
    }
}

fn optional_find_limit(args: &Value) -> Result<usize, String> {
    let limit = optional_usize(args, "limit", FIND_DEFAULT_LIMIT)?;
    if limit == 0 {
        Ok(FIND_DEFAULT_LIMIT)
    } else {
        Ok(limit.min(FIND_MAX_LIMIT))
    }
}

fn expect_object(params: &Value) -> Result<&Map<String, Value>, String> {
    match params {
        Value::Object(map) => Ok(map),
        _ => Err("params must be an object".to_string()),
    }
}

fn required_str<'a>(params: &'a Value, key: &str) -> Result<&'a str, String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{key} must be a non-empty string"))
}

fn required_arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    match args.get(key) {
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(value),
        Some(Value::String(_)) | None | Some(Value::Null) => Err(format!("{key} is required")),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn optional_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn optional_owned(args: &Value, key: &str) -> Result<Option<String>, String> {
    Ok(optional_str(args, key)?
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string))
}

fn optional_space(args: &Value) -> Result<Option<&str>, String> {
    Ok(optional_str(args, "space")?
        .map(str::trim)
        .filter(|value| !value.is_empty()))
}

fn optional_usize(args: &Value, key: &str, default: usize) -> Result<usize, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Number(number)) => {
            let value = number
                .as_i64()
                .ok_or_else(|| format!("{key} must be an integer"))?;
            if value < 0 {
                return Err(format!("{key} must be >= 0"));
            }
            Ok(usize::try_from(value).unwrap_or(usize::MAX))
        }
        Some(_) => Err(format!("{key} must be an integer")),
    }
}

fn optional_string_array(args: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Some(text) = item.as_str() else {
                    return Err(format!("{key} must be an array of strings"));
                };
                let text = text.trim();
                if !text.is_empty() {
                    out.push(text.to_string());
                }
            }
            Ok(Some(out))
        }
        Some(_) => Err(format!("{key} must be an array of strings")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> (tempfile::TempDir, McpServer) {
        let dir = tempfile::tempdir().expect("tempdir");
        let server = McpServer::open(Some(dir.path())).expect("open");
        (dir, server)
    }

    #[test]
    fn notification_writes_nothing_and_ping_returns_empty_object() {
        let (_dir, server) = server();
        assert!(server
            .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none());
        let line = server
            .handle_line(r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#)
            .expect("ping response");
        let value: Value = serde_json::from_str(&line).expect("json");
        assert_eq!(value["id"], 7);
        assert_eq!(value["result"], json!({}));
        assert!(!line.contains('\n'));
    }

    #[test]
    fn invalid_json_uses_parse_error_code() {
        let (_dir, server) = server();
        let line = server.handle_line("not-json").expect("error");
        let value: Value = serde_json::from_str(&line).expect("json");
        assert!(value["id"].is_null());
        assert_eq!(value["error"]["code"], protocol::PARSE_ERROR);
    }
}
