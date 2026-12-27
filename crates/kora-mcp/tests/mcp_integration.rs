//! End-to-end stdio sessions against the real `kora-mcp` binary.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use kora_core::{CreateMemoryInput, KoraEngine, LocalBilingualEmbedder};
use serde_json::{json, Value};

const SECRET: &str = "INBOX_SHOULD_NOT_LEAK_7f3a";
const SUPERSEDED: &str = "SUPERSEDED_SHOULD_NOT_LEAK_7f3a";

const TOOLS: [&str; 6] = [
    "kora_context",
    "kora_find",
    "kora_read",
    "kora_write",
    "kora_remember",
    "kora_dream",
];

struct Session {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    stdout: Option<BufReader<std::process::ChildStdout>>,
    stderr: Arc<Mutex<String>>,
    stderr_thread: Option<JoinHandle<()>>,
    next_id: i64,
}

impl Session {
    fn spawn(home: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_kora-mcp"))
            .arg("--kora-home")
            .arg(home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn kora-mcp");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        let stderr = child.stderr.take().expect("stderr");
        let log = Arc::new(Mutex::new(String::new()));
        let log_thread = Arc::clone(&log);
        let stderr_thread = std::thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                let mut guard = log_thread.lock().expect("stderr lock");
                guard.push_str(&line);
                guard.push('\n');
            }
        });
        Self {
            child: Some(child),
            stdin: Some(stdin),
            stdout: Some(stdout),
            stderr: log,
            stderr_thread: Some(stderr_thread),
            next_id: 0,
        }
    }

    fn stderr_text(&self) -> String {
        self.stderr.lock().expect("stderr lock").clone()
    }

    fn send_raw(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin");
        writeln!(stdin, "{line}").expect("write stdin");
        stdin.flush().expect("flush stdin");
    }

    fn read_json(&mut self) -> Value {
        let mut line = String::new();
        let read = self
            .stdout
            .as_mut()
            .expect("stdout")
            .read_line(&mut line)
            .expect("read stdout");
        assert!(
            read > 0,
            "kora-mcp closed stdout; stderr: {}",
            self.stderr_text()
        );
        serde_json::from_str(line.trim()).unwrap_or_else(|err| {
            panic!(
                "stdout was not one JSON value ({err}): {line:?}; stderr: {}",
                self.stderr_text()
            )
        })
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        let body = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.send_raw(&serde_json::to_string(&body).expect("request json"));
        let response = self.read_json();
        assert_eq!(
            response["id"],
            id,
            "response id mismatch: {response}; stderr: {}",
            self.stderr_text()
        );
        response
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let response = self.request(method, params);
        assert!(
            response.get("error").is_none(),
            "unexpected error {response}; stderr: {}",
            self.stderr_text()
        );
        response["result"].clone()
    }

    fn notify(&mut self, method: &str) {
        let body = json!({"jsonrpc": "2.0", "method": method});
        self.send_raw(&serde_json::to_string(&body).expect("notify json"));
    }

    fn tool(&mut self, name: &str, arguments: Value) -> Value {
        self.call(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.stdin.take());
        drop(self.stdout.take());
        if let Some(mut child) = self.child.take() {
            if child.try_wait().ok().flatten().is_none() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
    }
}

fn tool_text(result: &Value) -> &str {
    assert_eq!(result["content"][0]["type"], "text");
    result["content"][0]["text"].as_str().expect("tool text")
}

fn tool_json(result: &Value) -> Value {
    assert_eq!(result["isError"], false, "{result}");
    serde_json::from_str(tool_text(result))
        .unwrap_or_else(|err| panic!("tool text was not JSON ({err}): {}", tool_text(result)))
}

fn resource_text(result: &Value) -> &str {
    assert_eq!(result["contents"][0]["mimeType"], "text/markdown");
    result["contents"][0]["text"]
        .as_str()
        .expect("resource text")
}

fn resource_inbox_pending(text: &str) -> u64 {
    let marker = "<!-- inbox_pending: ";
    let start = text
        .find(marker)
        .unwrap_or_else(|| panic!("missing inbox_pending in {text}"))
        + marker.len();
    let rest = &text[start..];
    let end = rest
        .find(" -->")
        .unwrap_or_else(|| panic!("unterminated inbox_pending in {text}"));
    rest[..end]
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("bad inbox_pending in {text}"))
}

fn note_id(note: &Value) -> String {
    note["meta"]["id"]
        .as_str()
        .or_else(|| note["id"].as_str())
        .expect("note id")
        .to_string()
}

#[test]
fn help_and_unknown_flag_leave_stdout_empty() {
    let help = Command::new(env!("CARGO_BIN_EXE_kora-mcp"))
        .arg("--help")
        .output()
        .expect("help");
    assert!(help.status.success());
    assert!(help.stdout.is_empty());
    let err = String::from_utf8(help.stderr).expect("stderr utf-8");
    assert!(err.contains("--kora-home"), "{err}");

    let unknown = Command::new(env!("CARGO_BIN_EXE_kora-mcp"))
        .arg("--nope")
        .output()
        .expect("unknown");
    assert_eq!(unknown.status.code(), Some(2));
    assert!(unknown.stdout.is_empty());
}

#[test]
fn handshake_lists_tools_resources_and_prompts() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut session = Session::spawn(home.path());

    let initialized = session.call(
        "initialize",
        json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "kora-mcp-test", "version": "0.0.0"}
        }),
    );
    assert_eq!(initialized["protocolVersion"], "2024-11-05");
    assert_eq!(initialized["capabilities"]["tools"], json!({}));
    assert_eq!(initialized["capabilities"]["resources"], json!({}));
    assert_eq!(initialized["capabilities"]["prompts"], json!({}));
    assert_eq!(initialized["serverInfo"]["name"], "kora-mcp");
    assert_eq!(initialized["serverInfo"]["version"], kora_mcp::SERVER_VERSION);

    session.notify("notifications/initialized");
    assert_eq!(session.call("ping", json!({})), json!({}));

    let resources = session.call("resources/list", json!({}))["resources"]
        .as_array()
        .expect("resources")
        .clone();
    assert_eq!(resources.len(), 3);
    assert_eq!(resources[0]["uri"], "kora://context");
    assert_eq!(resources[0]["mimeType"], "text/markdown");
    assert_eq!(resources[1]["uri"], "kora://spaces");
    assert_eq!(resources[1]["mimeType"], "application/json");
    assert_eq!(resources[2]["uri"], "kora://glossary");
    assert_eq!(resources[2]["mimeType"], "application/json");

    let tools = session.call("tools/list", json!({}))["tools"]
        .as_array()
        .expect("tools")
        .clone();
    assert_eq!(tools.len(), TOOLS.len());
    for (tool, expected) in tools.iter().zip(TOOLS) {
        assert_eq!(tool["name"], expected);
        let description = tool["description"].as_str().expect("description");
        assert!(
            !description.contains("Do not store or retrieve repo-local"),
            "{expected} still has the legacy boilerplate suffix: {description}"
        );
    }
    let remember = tools
        .iter()
        .find(|tool| tool["name"] == "kora_remember")
        .expect("remember tool");
    assert!(
        remember["description"]
            .as_str()
            .expect("description")
            .contains("Memory Inbox"),
        "{}",
        remember["description"]
    );
    assert!(remember["inputSchema"]["required"]
        .as_array()
        .expect("required")
        .iter()
        .any(|item| item == "content"));
    let write = tools
        .iter()
        .find(|tool| tool["name"] == "kora_write")
        .expect("write tool");
    let write_required = write["inputSchema"]["required"]
        .as_array()
        .expect("required");
    assert!(write_required.iter().any(|item| item == "body"));
    assert!(!write_required.iter().any(|item| item == "title"));

    let prompts = session.call("prompts/list", json!({}))["prompts"]
        .as_array()
        .expect("prompts")
        .clone();
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[0]["name"], "distill-notes");
    assert_eq!(prompts[0]["arguments"][0]["name"], "space");
    assert_eq!(prompts[0]["arguments"][0]["required"], true);
    assert_eq!(prompts[1]["name"], "review-conflicts");
    assert_eq!(prompts[1]["arguments"][0]["required"], false);

    let distill = session.call(
        "prompts/get",
        json!({"name": "distill-notes", "arguments": {"space": "uav-mec-rl"}}),
    );
    let distill_text = distill["messages"][0]["content"]["text"]
        .as_str()
        .expect("prompt");
    for needle in ["kora_find", "kora_read", "kora_remember", "uav-mec-rl"] {
        assert!(
            distill_text.contains(needle),
            "{needle} missing in {distill_text}"
        );
    }

    let review = session.call("prompts/get", json!({"name": "review-conflicts"}));
    let review_text = review["messages"][0]["content"]["text"]
        .as_str()
        .expect("prompt");
    assert!(review_text.contains("kora_find"), "{review_text}");
    assert!(review_text.contains("scope"), "{review_text}");
    assert!(review_text.contains("memories"), "{review_text}");
    assert!(review_text.contains("kora_remember"), "{review_text}");
    assert!(review_text.contains("replaces"), "{review_text}");

    assert!(
        !session.stderr_text().contains("jsonrpc"),
        "diagnostics leaked onto stderr: {}",
        session.stderr_text()
    );
}

#[test]
fn agent_workflow_hides_inbox_until_approved() {
    let home = tempfile::tempdir().expect("tempdir");
    let home_path = home.path().to_path_buf();
    let mut session = Session::spawn(&home_path);
    session.call("initialize", json!({}));
    session.notify("notifications/initialized");

    let saved = tool_json(&session.tool(
        "kora_write",
        json!({
            "title": "MAPPO 轨迹笔记",
            "body": "无人机轨迹优化采用 MAPPO 进行多机协同。MAPPO coordinates [[GRPO]].",
            "space": "uav-mec-rl",
            "tags": ["uav", "mappo"],
            "source": "integration-test"
        }),
    ));
    let doc_id = note_id(&saved);

    let found = tool_json(&session.tool(
        "kora_find",
        json!({
            "query": "无人机轨迹优化 MAPPO",
            "space": "uav-mec-rl",
            "related_to": "MAPPO",
            "limit": 8
        }),
    ));
    assert!(found["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .any(|hit| hit["doc_id"] == doc_id));

    let note = tool_json(&session.tool("kora_read", json!({"id": doc_id})));
    assert!(note["body"].as_str().expect("body").contains("MAPPO"));
    assert!(note["wikilinks"]
        .as_array()
        .expect("wikilinks")
        .iter()
        .any(|link| link == "GRPO"));
    assert!(note["backlinks"].as_array().is_some());

    let by_title = tool_json(&session.tool("kora_read", json!({"title": "MAPPO"})));
    assert_eq!(note_id(&by_title), doc_id);

    let glossary = session.call("resources/read", json!({"uri": "kora://glossary"}));
    assert_eq!(glossary["contents"][0]["mimeType"], "application/json");
    let glossary_json: Value = serde_json::from_str(
        glossary["contents"][0]["text"]
            .as_str()
            .expect("glossary text"),
    )
    .expect("glossary json");
    assert!(glossary_json["terms"].as_array().is_some());
    assert!(glossary_json["prompt"].as_str().is_some());
    assert!(glossary_json["hotwords"].as_str().is_some());
    assert!(glossary_json["token_estimate"].as_u64().is_some());

    let proposed = tool_json(&session.tool(
        "kora_remember",
        json!({
            "content": SECRET,
            "category": "principle",
            "space": "uav-mec-rl",
            "agent": "integration-test",
            "sources": [doc_id],
            "replaces": "older-principle"
        }),
    ));
    assert_eq!(proposed["status"], "inbox");
    assert_eq!(proposed["space"], "uav-mec-rl");
    assert_eq!(proposed["category"], "principle");
    assert!(proposed["conflict_candidates_count"].as_u64().is_some());
    let memory_id = proposed["id"].as_str().expect("memory id").to_string();

    let recalled = tool_json(&session.tool(
        "kora_find",
        json!({
            "query": SECRET,
            "scope": "memories",
            "space": "uav-mec-rl",
            "limit": 5
        }),
    ));
    assert!(
        !recalled.to_string().contains(SECRET),
        "find leaked inbox text: {recalled}"
    );

    let context_result = session.tool(
        "kora_context",
        json!({"budget_tokens": 600, "space": "uav-mec-rl", "topic": SECRET}),
    );
    let context_text = tool_text(&context_result).to_string();
    let context = tool_json(&context_result);
    assert_eq!(context["pending_inbox_count"], 1);
    assert!(!context["profile_markdown"]
        .as_str()
        .unwrap_or("")
        .contains(SECRET));
    assert!(!context_text.contains(SECRET), "{context_text}");

    let profile = session.call("resources/read", json!({"uri": "kora://context"}));
    let profile_text = resource_text(&profile);
    assert_eq!(resource_inbox_pending(profile_text), 1);
    assert!(!profile_text.contains(SECRET), "{profile_text}");

    let engine = KoraEngine::open(Some(&home_path), Box::new(LocalBilingualEmbedder))
        .expect("open vault from the test process");
    engine
        .create_memory(&CreateMemoryInput {
            text: SUPERSEDED.to_string(),
            space: Some("uav-mec-rl".to_string()),
            ..CreateMemoryInput::default()
        })
        .expect("seed superseded source");
    let old = engine
        .list_memories(Some("active"), Some("uav-mec-rl"), false, 20)
        .expect("list")
        .into_iter()
        .find(|item| item.text.contains(SUPERSEDED))
        .expect("superseded source");
    engine
        .supersede_memory(
            &old.id,
            &CreateMemoryInput {
                text: "ACTIVE replacement critic policy".to_string(),
                space: Some("uav-mec-rl".to_string()),
                ..CreateMemoryInput::default()
            },
        )
        .expect("supersede");
    engine
        .approve_inbox_item(&memory_id, None, None, None, Some(true), None)
        .expect("approve inbox memory");
    drop(engine);

    let approved = tool_json(&session.tool("kora_context", json!({"budget_tokens": 600})));
    assert_eq!(approved["pending_inbox_count"], 0);
    assert!(
        approved["profile_markdown"]
            .as_str()
            .expect("markdown")
            .contains(SECRET),
        "approved memory missing from context: {approved}"
    );
    assert!(
        !approved.to_string().contains(SUPERSEDED),
        "context leaked superseded text: {approved}"
    );
    let approved_profile = session.call("resources/read", json!({"uri": "kora://context"}));
    let approved_text = resource_text(&approved_profile);
    assert_eq!(resource_inbox_pending(approved_text), 0);
    assert!(approved_text.contains(SECRET), "{approved_text}");
    assert!(!approved_text.contains(SUPERSEDED), "{approved_text}");

    let recalled_after = tool_json(&session.tool(
        "kora_find",
        json!({"query": SECRET, "scope": "memories", "space": "uav-mec-rl", "limit": 5}),
    ));
    assert!(
        recalled_after.to_string().contains(SECRET),
        "approved memory missing from find: {recalled_after}"
    );
    let superseded_find = tool_json(&session.tool(
        "kora_find",
        json!({"query": SUPERSEDED, "scope": "all", "space": "uav-mec-rl", "limit": 8}),
    ));
    assert!(
        !superseded_find.to_string().contains(SUPERSEDED),
        "find leaked superseded text: {superseded_find}"
    );
}

#[test]
fn write_modes_batch_read_and_remember_conflicts() {
    let home = tempfile::tempdir().expect("tempdir");
    let home_path = home.path().to_path_buf();
    let mut session = Session::spawn(&home_path);
    session.call("initialize", json!({}));
    session.notify("notifications/initialized");

    let first = tool_json(&session.tool(
        "kora_write",
        json!({
            "title": "Flight Plan",
            "body": "Original MAPPO notes.",
            "space": "uav-mec-rl",
            "tags": ["plan"],
            "source": "integration-test"
        }),
    ));
    let first_id = note_id(&first);
    assert_eq!(first["meta"]["title"], "Flight Plan");

    let second = tool_json(&session.tool(
        "kora_write",
        json!({
            "title": "Reward Notes",
            "body": "Sparse penalty details.",
            "space": "uav-mec-rl"
        }),
    ));
    let second_id = note_id(&second);

    let batch = tool_json(&session.tool(
        "kora_read",
        json!({"ids": [first_id.clone(), second_id.clone()]}),
    ));
    let notes = batch["notes"].as_array().expect("notes");
    assert_eq!(notes.len(), 2);
    assert_eq!(note_id(&notes[0]), first_id);
    assert_eq!(note_id(&notes[1]), second_id);

    let replaced = tool_json(&session.tool(
        "kora_write",
        json!({
            "id": first_id,
            "body": "Replaced MAPPO notes with GRPO mention."
        }),
    ));
    assert_eq!(replaced["meta"]["title"], "Flight Plan");
    assert_eq!(replaced["meta"]["space"], "uav-mec-rl");
    assert_eq!(replaced["meta"]["tags"], json!(["plan"]));
    assert!(replaced["body"]
        .as_str()
        .expect("body")
        .contains("Replaced MAPPO"));

    let appended = tool_json(&session.tool(
        "kora_write",
        json!({
            "id": first_id,
            "mode": "append",
            "body": "Appended landing checklist."
        }),
    ));
    let appended_body = appended["body"].as_str().expect("body");
    assert!(appended_body.contains("Replaced MAPPO"), "{appended_body}");
    assert!(
        appended_body.contains("Appended landing checklist."),
        "{appended_body}"
    );

    let engine =
        KoraEngine::open(Some(&home_path), Box::new(LocalBilingualEmbedder)).expect("open vault");
    engine
        .create_memory(&CreateMemoryInput {
            text: "Prefer MAPPO for multi-UAV trajectory planning.".to_string(),
            kind: Some("preference".to_string()),
            space: Some("uav-mec-rl".to_string()),
            pinned: true,
            ..CreateMemoryInput::default()
        })
        .expect("active memory");
    drop(engine);

    let conflicted = tool_json(&session.tool(
        "kora_remember",
        json!({
            "content": "Prefer MAPPO for multi-UAV trajectory planning.",
            "category": "preference",
            "space": "uav-mec-rl"
        }),
    ));
    assert_eq!(conflicted["status"], "inbox");
    assert!(
        conflicted["conflict_candidates_count"]
            .as_u64()
            .expect("count")
            >= 1,
        "expected a conflict candidate: {conflicted}"
    );

    let missing_read = session.tool("kora_read", json!({}));
    assert_eq!(missing_read["isError"], true, "{missing_read}");
    assert!(
        tool_text(&missing_read).contains("provide id, ids, or title"),
        "{missing_read}"
    );

    let missing_title = session.tool("kora_write", json!({"body": "no title"}));
    assert_eq!(missing_title["isError"], true, "{missing_title}");
}

#[test]
fn invalid_json_and_missing_note_are_reported() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut session = Session::spawn(home.path());

    session.send_raw("{");
    let parsed = session.read_json();
    assert!(parsed["id"].is_null(), "{parsed}");
    assert_eq!(parsed["error"]["code"], -32700);

    assert_eq!(session.call("ping", json!({})), json!({}));

    let missing = session.tool("kora_read", json!({"id": "doc_missing_note"}));
    assert_eq!(missing["isError"], true, "{missing}");
    assert!(tool_text(&missing).contains("not found"), "{missing}");
    assert!(missing.get("error").is_none());

    let unknown = session.request("no/such-method", json!({}));
    assert_eq!(unknown["error"]["code"], -32601, "{unknown}");

    let unknown_resource = session.request("resources/read", json!({"uri": "kora://missing"}));
    assert_eq!(
        unknown_resource["error"]["code"], -32601,
        "{unknown_resource}"
    );

    let unknown_prompt = session.request("prompts/get", json!({"name": "missing-prompt"}));
    assert_eq!(unknown_prompt["error"]["code"], -32601, "{unknown_prompt}");

    let missing_space = session.request("prompts/get", json!({"name": "distill-notes"}));
    assert_eq!(missing_space["error"]["code"], -32602, "{missing_space}");

    let legacy = session.request(
        "tools/call",
        json!({"name": "kora_briefing", "arguments": {}}),
    );
    assert_eq!(legacy["error"]["code"], -32601, "{legacy}");
}

#[test]
fn protocol_negotiation_and_strict_tool_schemas() {
    fn assert_strict_schema(schema: &Value, path: &str) {
        assert!(
            schema.get("oneOf").is_none() && schema.get("anyOf").is_none(),
            "ambiguous union at {path}: {schema}"
        );
        let ty = schema["type"]
            .as_str()
            .unwrap_or_else(|| panic!("missing type at {path}: {schema}"));
        if ty == "object" {
            assert_eq!(
                schema["additionalProperties"],
                json!(false),
                "missing additionalProperties=false at {path}: {schema}"
            );
            if let Some(props) = schema.get("properties").and_then(Value::as_object) {
                for (key, prop) in props {
                    assert_strict_schema(prop, &format!("{path}.{key}"));
                }
            }
        } else if ty == "array" {
            let items = schema
                .get("items")
                .unwrap_or_else(|| panic!("array missing items at {path}: {schema}"));
            assert_strict_schema(items, &format!("{path}[]"));
        }
    }

    let home = tempfile::tempdir().expect("tempdir");
    let mut session = Session::spawn(home.path());

    for (req_ver, expected) in [
        ("2024-11-05", "2024-11-05"),
        ("2025-03-26", "2025-03-26"),
        ("2025-06-18", "2025-06-18"),
        ("2099-01-01", "2024-11-05"),
    ] {
        let init = session.call(
            "initialize",
            json!({
                "protocolVersion": req_ver,
                "capabilities": {},
                "clientInfo": {"name": "compat-test", "version": "1.0"}
            }),
        );
        assert_eq!(init["protocolVersion"], expected, "for {req_ver}: {init}");
    }

    let tools = session.call("tools/list", json!({}))["tools"]
        .as_array()
        .expect("tools")
        .clone();
    assert_eq!(tools.len(), 6);
    for tool in &tools {
        let name = tool["name"].as_str().expect("tool name");
        assert_strict_schema(&tool["inputSchema"], name);
    }
}
