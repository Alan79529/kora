//! MCP method handlers over [`kora_core::KoraEngine`].

use std::collections::HashMap;
use std::path::Path;

use kora_core::{
    KoraEngine, LocalBilingualEmbedder, MemoryBriefing, NoteInput, ProposeMemoryInput, SearchMode,
    SearchQuery,
};
use serde_json::{json, Map, Value};

use crate::protocol::{self, ParsedLine};
use crate::{PROTOCOL_VERSION, SERVER_NAME, SERVER_VERSION};

/// Shared anti-conflict sentence appended to every tool description.
const ANTI_CONFLICT: &str = " Do not store or retrieve repo-local coding style, build commands, or IDE-native rules and memories here; keep those in the editor's project rules. Kora only holds personal cross-agent context, the domain vault, and human-approved memories.";

const PROPOSE_RULE: &str = "Do NOT store repo-local coding style or build commands here (keep those in IDE rules). Only propose durable personal preferences, methodology, or cross-project conclusions; proposals stage into Inbox for user approval.";

const BRIEFING_URI: &str = "kora://profile/briefing";
const SPACES_URI: &str = "kora://spaces";
const GLOSSARY_URI: &str = "kora://glossary";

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
        let engine = KoraEngine::open(kora_home, Box::new(LocalBilingualEmbedder))
            .map_err(|err| anyhow::anyhow!(err))?;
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
        "initialize" => Ok(initialize_result()),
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

fn initialize_result() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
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

fn resources_list() -> Value {
    json!({
        "resources": [
            {
                "uri": BRIEFING_URI,
                "name": "Profile briefing",
                "description": "Markdown briefing of pinned and active personal context from compile_briefing. Inbox and superseded memory text is omitted. A trailing HTML comment reports inbox_pending.",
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
                "description": "JSON domain glossary (terms and Whisper prompt) shared with whisper-cs-asr.",
                "mimeType": "application/json"
            }
        ]
    })
}

fn read_resource(engine: &KoraEngine, params: &Value) -> Result<Value, ProtocolError> {
    let uri = required_str(params, "uri").map_err(ProtocolError::invalid_params)?;
    match uri {
        BRIEFING_URI => briefing_resource(engine).map_err(ProtocolError::internal),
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
                .export_glossary(None, 180)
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

fn briefing_resource(engine: &KoraEngine) -> Result<Value, String> {
    let briefing = engine
        .compile_briefing(500, None)
        .map_err(|err| err.to_string())?;
    Ok(resource_contents(
        BRIEFING_URI,
        "text/markdown",
        briefing_markdown(&briefing),
    ))
}

/// Briefing markdown plus a machine-readable pending count.
///
/// The comment is not inbox text. Unapproved proposals stay out of the body.
fn briefing_markdown(briefing: &MemoryBriefing) -> String {
    let mut text = briefing.markdown.clone();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!(
        "<!-- inbox_pending: {} -->\n",
        briefing.inbox_pending
    ));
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
                "kora_briefing",
                "Returns a personal context briefing under the token budget (default 500) of pinned and active cross-agent preferences and principles. Never includes inbox or superseded memories. The JSON result includes markdown and inbox_pending.",
                schema(
                    &[
                        ("budget_tokens", int_prop("Maximum briefing tokens. Default 500.")),
                        ("space", string_prop("Optional domain space filter.")),
                    ],
                    &[],
                ),
            ),
            tool_def(
                "kora_search",
                "Bilingual CJK and English hybrid reciprocal-rank-fusion search over personal vault notes.",
                schema(
                    &[
                        ("query", string_prop("Search text in Chinese, English, or mixed technical language.")),
                        ("space", string_prop("Optional domain space filter.")),
                        ("mode", json!({"type": "string", "enum": ["hybrid", "bm25", "vector"], "description": "Retrieval mode. Default hybrid."})),
                        ("limit", int_prop("Maximum hits. Default 10.")),
                    ],
                    &["query"],
                ),
            ),
            tool_def(
                "kora_read_note",
                "Reads the full Markdown body, metadata, and wikilinks of one personal vault note.",
                schema(&[("doc_id", string_prop("Note id returned by kora_save_note or kora_search."))], &["doc_id"]),
            ),
            tool_def(
                "kora_list_notes",
                "Lists personal vault notes with titles, spaces, tags, and timestamps.",
                schema(
                    &[
                        ("space", string_prop("Optional domain space filter.")),
                        ("limit", int_prop("Page size. Default 50.")),
                        ("offset", int_prop("Number of notes to skip. Default 0.")),
                    ],
                    &[],
                ),
            ),
            tool_def(
                "kora_save_note",
                "Saves a note into the L1 vault. The note is indexed and graph-linked immediately.",
                schema(
                    &[
                        ("title", string_prop("Note title.")),
                        ("body", string_prop("Markdown body. Wikilinks and tags are indexed.")),
                        ("space", string_prop("Domain space. Default general.")),
                        ("tags", json!({"type": "array", "items": {"type": "string"}, "description": "Optional tags."})),
                        ("source", string_prop("Optional provenance label. Default kora-mcp.")),
                    ],
                    &["title", "body"],
                ),
            ),
            tool_def(
                "kora_recall_memory",
                "Recalls active evolving memories and applies Ebbinghaus reinforcement. Inbox memories are excluded unless a person has approved them. Superseded memories stay hidden unless include_superseded is true.",
                schema(
                    &[
                        ("query", string_prop("What to recall from active personal memory.")),
                        ("space", string_prop("Optional domain space filter.")),
                        ("include_superseded", json!({"type": "boolean", "description": "Include superseded memories. Default false."})),
                        ("limit", int_prop("Maximum hits. Default 10.")),
                    ],
                    &["query"],
                ),
            ),
            tool_def(
                "kora_propose_memory",
                &format!("Proposes a cross-project personal preference, principle, or conclusion into Kora's Memory Inbox for human review in Kora. {PROPOSE_RULE}"),
                schema(
                    &[
                        ("text", string_prop("Durable personal preference, methodology, or cross-project conclusion.")),
                        ("kind", string_prop("Optional kind: profile, preference, principle, conclusion, or fact.")),
                        ("space", string_prop("Optional domain space. Default general.")),
                        ("importance", json!({"type": "number", "description": "Importance from 0.1 to 1.0."})),
                        ("source_agent", string_prop("Optional agent name that authored the proposal.")),
                        ("source_doc_ids", json!({"type": "array", "items": {"type": "string"}, "description": "Note ids that support the proposal."})),
                        ("supersedes_hint", string_prop("Optional id or hint of an older memory this proposal should replace after approval.")),
                    ],
                    &["text"],
                ),
            ),
            tool_def(
                "kora_graph_neighbors",
                "1-hop or 2-hop traversal over Kora's personal knowledge graph. Returns connected entities, docs, and memories.",
                schema(
                    &[
                        ("entity", string_prop("Entity name or substring, such as MAPPO or a wikilink target.")),
                        ("hops", int_prop("Traversal depth, 1 or 2. Default 1.")),
                        ("limit", int_prop("Maximum neighbor nodes. Default 20.")),
                    ],
                    &["entity"],
                ),
            ),
            tool_def(
                "kora_get_glossary",
                "Exports prioritized domain terms and the Whisper prompt string used by local whisper-cs-asr.",
                schema(
                    &[
                        ("space", string_prop("Optional domain space filter.")),
                        ("budget_tokens", int_prop("Token budget for the Whisper prompt. Default 180.")),
                    ],
                    &[],
                ),
            ),
        ]
    })
}

fn tool_def(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": format!("{description}{ANTI_CONFLICT}"),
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
        "kora_briefing" => kora_briefing(engine, &arguments),
        "kora_search" => kora_search(engine, &arguments),
        "kora_read_note" => kora_read_note(engine, &arguments),
        "kora_list_notes" => kora_list_notes(engine, &arguments),
        "kora_save_note" => kora_save_note(engine, &arguments),
        "kora_recall_memory" => kora_recall_memory(engine, &arguments),
        "kora_propose_memory" => kora_propose_memory(engine, &arguments),
        "kora_graph_neighbors" => kora_graph_neighbors(engine, &arguments),
        "kora_get_glossary" => kora_get_glossary(engine, &arguments),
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

fn kora_briefing(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let budget = optional_usize(args, "budget_tokens", 500)?;
    let space = optional_space(args)?;
    let briefing = engine
        .compile_briefing(budget, space)
        .map_err(|err| err.to_string())?;
    serde_json::to_value(briefing).map_err(|err| err.to_string())
}

fn kora_search(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let query = required_arg_str(args, "query")?;
    let mut request = SearchQuery::new(query);
    request.space = optional_space(args)?.map(str::to_string);
    request.mode = parse_mode(args)?;
    request.limit = optional_limit(args, "limit", 10)?;
    request.dedup_by_doc = true;
    let hits = engine.search(&request).map_err(|err| err.to_string())?;
    serde_json::to_value(hits).map_err(|err| err.to_string())
}

fn kora_read_note(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let doc_id = required_arg_str(args, "doc_id")?;
    let note = engine.get_note(doc_id).map_err(|err| err.to_string())?;
    serde_json::to_value(note).map_err(|err| err.to_string())
}

fn kora_list_notes(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let space = optional_space(args)?;
    let limit = i64::try_from(optional_limit(args, "limit", 50)?).unwrap_or(i64::MAX);
    let offset = i64::try_from(optional_usize(args, "offset", 0)?).unwrap_or(i64::MAX);
    let notes = engine
        .list_notes(space, limit, offset)
        .map_err(|err| err.to_string())?;
    serde_json::to_value(notes).map_err(|err| err.to_string())
}

fn kora_save_note(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let input = NoteInput {
        title: required_arg_str(args, "title")?.to_string(),
        body: required_arg_str(args, "body")?.to_string(),
        space: optional_space(args)?.unwrap_or("general").to_string(),
        tags: optional_string_array(args, "tags")?.unwrap_or_default(),
        source: optional_str(args, "source")?
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("kora-mcp")
            .to_string(),
    };
    let record = engine.create_note(&input).map_err(|err| err.to_string())?;
    serde_json::to_value(record).map_err(|err| err.to_string())
}

fn kora_recall_memory(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let query = required_arg_str(args, "query")?;
    let space = optional_space(args)?;
    let include_superseded = optional_bool(args, "include_superseded")?.unwrap_or(false);
    let limit = optional_limit(args, "limit", 10)?;
    let hits = engine
        .recall_memories(query, space, include_superseded, limit)
        .map_err(|err| err.to_string())?;
    serde_json::to_value(hits).map_err(|err| err.to_string())
}

fn kora_propose_memory(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let input = ProposeMemoryInput {
        text: required_arg_str(args, "text")?.to_string(),
        kind: optional_owned(args, "kind")?,
        space: optional_owned(args, "space")?,
        importance: optional_f64(args, "importance")?,
        source_agent: optional_owned(args, "source_agent")?,
        source_doc_ids: optional_string_array(args, "source_doc_ids")?.unwrap_or_default(),
        supersedes_hint: optional_owned(args, "supersedes_hint")?,
    };
    let record = engine
        .propose_memory(&input)
        .map_err(|err| err.to_string())?;
    serde_json::to_value(record).map_err(|err| err.to_string())
}

fn kora_graph_neighbors(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let entity = required_arg_str(args, "entity")?;
    let hops = optional_usize(args, "hops", 1)?;
    if hops == 0 {
        return Err("hops must be 1 or 2".to_string());
    }
    let limit = optional_limit(args, "limit", 20)?;
    let neighborhood = engine
        .graph_neighbors(entity, hops.min(2), limit)
        .map_err(|err| err.to_string())?;
    serde_json::to_value(neighborhood).map_err(|err| err.to_string())
}

fn kora_get_glossary(engine: &KoraEngine, args: &Value) -> Result<Value, String> {
    let space = optional_space(args)?;
    let budget = optional_usize(args, "budget_tokens", 180)?;
    let glossary = engine
        .export_glossary(space, budget)
        .map_err(|err| err.to_string())?;
    serde_json::to_value(glossary).map_err(|err| err.to_string())
}

fn prompts_list() -> Value {
    json!({
        "prompts": [
            {
                "name": "distill-space",
                "description": "Read recent notes in a space, synthesize 3-5 durable personal principles, check active memories for conflicts, and submit Inbox proposals.",
                "arguments": [{
                    "name": "space",
                    "description": "Domain space whose recent notes should be distilled.",
                    "required": true
                }]
            },
            {
                "name": "audit-memory-conflicts",
                "description": "Review active memories, detect contradictions or outdated decisions, and propose superseding replacements into the Inbox.",
                "arguments": [{
                    "name": "space",
                    "description": "Optional domain space. Omit to review the whole vault.",
                    "required": false
                }]
            },
            {
                "name": "session-briefing",
                "description": "Fetch the personal briefing and optional space memories before starting work.",
                "arguments": [{
                    "name": "space",
                    "description": "Optional domain space to recall before work starts.",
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
        "distill-space" => {
            let space = arguments
                .get("space")
                .map(String::as_str)
                .unwrap_or("")
                .trim();
            if space.is_empty() {
                return Err(ProtocolError::invalid_params(
                    "distill-space requires a space argument",
                ));
            }
            (
                "Distill durable personal principles from one Kora space into the Inbox.",
                distill_space_prompt(space),
            )
        }
        "audit-memory-conflicts" => {
            let space = arguments.get("space").map(String::as_str);
            (
                "Audit active memories and propose superseding Inbox replacements.",
                audit_prompt(space),
            )
        }
        "session-briefing" => {
            let space = arguments.get("space").map(String::as_str);
            (
                "Align with the user's personal briefing before starting work.",
                session_prompt(space),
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

fn distill_space_prompt(space: &str) -> String {
    format!(
        "Distill durable personal knowledge from the Kora space \"{space}\". \
Repo-local coding style and build commands stay in IDE rules; do not propose them.\n\
1. Call kora_list_notes with space \"{space}\" and read the recent notes with kora_read_note.\n\
2. Synthesize 3-5 durable personal principles or conclusions grounded in those notes.\n\
3. Call kora_recall_memory for this space and check for conflicts with active memories.\n\
4. Submit each principle with kora_propose_memory, setting source_doc_ids to the note ids you used and supersedes_hint when a new conclusion should replace an older memory after the user approves it.\n\
Proposals stay in the Memory Inbox until the user approves them in Kora. Do not treat unapproved inbox text as active guidance."
    )
}

fn audit_prompt(space: Option<&str>) -> String {
    let scope = match space.map(str::trim).filter(|value| !value.is_empty()) {
        Some(space) => format!(" in space \"{space}\""),
        None => String::new(),
    };
    format!(
        "Review active Kora memories{scope}. Detect contradictions or outdated decisions. \
Propose a superseding replacement into the Inbox with kora_propose_memory and set supersedes_hint to the older memory. \
Use kora_recall_memory to inspect active memories. Do not rewrite IDE repo rules, and do not treat inbox or superseded text as current guidance until the user approves the replacement in Kora."
    )
}

fn session_prompt(space: Option<&str>) -> String {
    let recall = match space.map(str::trim).filter(|value| !value.is_empty()) {
        Some(space) => format!(
            "Also call kora_recall_memory for space \"{space}\" when the task depends on that domain."
        ),
        None => "If a domain space matters for the task, also call kora_recall_memory for that space.".to_string(),
    };
    format!(
        "Before starting work, call kora_briefing to load the user's pinned and active personal context. \
The briefing stays under 500 tokens and does not include inbox or superseded memories. {recall} \
Align with the user's background and preferences. IDE-native repo rules still govern this repository's coding style and build commands."
    )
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

fn optional_bool(args: &Value, key: &str) -> Result<Option<bool>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(format!("{key} must be a boolean")),
    }
}

fn optional_f64(args: &Value, key: &str) -> Result<Option<f64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => number
            .as_f64()
            .map(Some)
            .ok_or_else(|| format!("{key} must be a number")),
        Some(_) => Err(format!("{key} must be a number")),
    }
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

fn optional_limit(args: &Value, key: &str, default: usize) -> Result<usize, String> {
    Ok(optional_usize(args, key, default)?.min(100))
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

fn parse_mode(args: &Value) -> Result<SearchMode, String> {
    match optional_str(args, "mode")?.map(str::trim) {
        None | Some("") => Ok(SearchMode::Hybrid),
        Some("hybrid") => Ok(SearchMode::Hybrid),
        Some("bm25") => Ok(SearchMode::Bm25),
        Some("vector") => Ok(SearchMode::Vector),
        Some(other) => Err(format!(
            "mode must be hybrid, bm25, or vector (got {other})"
        )),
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
