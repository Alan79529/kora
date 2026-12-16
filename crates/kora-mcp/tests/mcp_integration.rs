//! End-to-end stdio sessions against the real `kora-mcp` binary.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use kora_core::{KoraEngine, LocalBilingualEmbedder};
use serde_json::{json, Value};

const SECRET: &str = "INBOX_SHOULD_NOT_LEAK_7f3a";
const PROPOSE_RULE: &str = "Do NOT store repo-local coding style or build commands here (keep those in IDE rules). Only propose durable personal preferences, methodology, or cross-project conclusions; proposals stage into Inbox for user approval.";

const TOOLS: [&str; 9] = [
    "kora_briefing",
    "kora_search",
    "kora_read_note",
    "kora_list_notes",
    "kora_save_note",
    "kora_recall_memory",
    "kora_propose_memory",
    "kora_graph_neighbors",
    "kora_get_glossary",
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
    assert_eq!(initialized["serverInfo"]["version"], "0.6.0");

    session.notify("notifications/initialized");
    assert_eq!(session.call("ping", json!({})), json!({}));

    let resources = session.call("resources/list", json!({}))["resources"]
        .as_array()
        .expect("resources")
        .clone();
    assert_eq!(resources.len(), 3);
    assert_eq!(resources[0]["uri"], "kora://profile/briefing");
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
            description.contains("repo-local") && description.contains("IDE"),
            "{expected} description missing the anti-conflict boundary: {description}"
        );
    }
    let propose = tools
        .iter()
        .find(|tool| tool["name"] == "kora_propose_memory")
        .expect("propose tool");
    assert!(
        propose["description"]
            .as_str()
            .expect("description")
            .contains(PROPOSE_RULE),
        "{}",
        propose["description"]
    );
    assert!(propose["inputSchema"]["required"]
        .as_array()
        .expect("required")
        .iter()
        .any(|item| item == "text"));

    let prompts = session.call("prompts/list", json!({}))["prompts"]
        .as_array()
        .expect("prompts")
        .clone();
    assert_eq!(prompts.len(), 3);
    assert_eq!(prompts[0]["name"], "distill-space");
    assert_eq!(prompts[0]["arguments"][0]["name"], "space");
    assert_eq!(prompts[0]["arguments"][0]["required"], true);
    assert_eq!(prompts[1]["name"], "audit-memory-conflicts");
    assert_eq!(prompts[1]["arguments"][0]["required"], false);
    assert_eq!(prompts[2]["name"], "session-briefing");
    assert_eq!(prompts[2]["arguments"][0]["required"], false);

    let distill = session.call(
        "prompts/get",
        json!({"name": "distill-space", "arguments": {"space": "uav-mec-rl"}}),
    );
    let distill_text = distill["messages"][0]["content"]["text"]
        .as_str()
        .expect("prompt");
    for needle in [
        "kora_list_notes",
        "kora_read_note",
        "kora_recall_memory",
        "kora_propose_memory",
        "source_doc_ids",
        "supersedes_hint",
        "uav-mec-rl",
    ] {
        assert!(
            distill_text.contains(needle),
            "{needle} missing in {distill_text}"
        );
    }

    let audit = session.call("prompts/get", json!({"name": "audit-memory-conflicts"}));
    let audit_text = audit["messages"][0]["content"]["text"]
        .as_str()
        .expect("prompt");
    assert!(audit_text.contains("contradict"), "{audit_text}");
    assert!(audit_text.contains("supersedes_hint"), "{audit_text}");

    let session_prompt = session.call(
        "prompts/get",
        json!({"name": "session-briefing", "arguments": {"space": "uav-mec-rl"}}),
    );
    let session_text = session_prompt["messages"][0]["content"]["text"]
        .as_str()
        .expect("prompt");
    assert!(session_text.contains("kora_briefing"), "{session_text}");
    assert!(
        session_text.contains("kora_recall_memory"),
        "{session_text}"
    );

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
        "kora_save_note",
        json!({
            "title": "MAPPO 轨迹笔记",
            "body": "无人机轨迹优化采用 MAPPO 进行多机协同。MAPPO coordinates [[GRPO]].",
            "space": "uav-mec-rl",
            "tags": ["uav", "mappo"],
            "source": "integration-test"
        }),
    ));
    let doc_id = saved["id"].as_str().expect("doc id").to_string();

    let notes = tool_json(&session.tool(
        "kora_list_notes",
        json!({"space": "uav-mec-rl", "limit": 10, "offset": 0}),
    ));
    assert!(notes
        .as_array()
        .expect("notes")
        .iter()
        .any(|note| note["id"] == doc_id));

    let hits = tool_json(&session.tool(
        "kora_search",
        json!({
            "query": "无人机轨迹优化 MAPPO",
            "space": "uav-mec-rl",
            "mode": "hybrid",
            "limit": 5
        }),
    ));
    assert!(hits
        .as_array()
        .expect("hits")
        .iter()
        .any(|hit| hit["doc_id"] == doc_id));

    let note = tool_json(&session.tool("kora_read_note", json!({"doc_id": doc_id})));
    assert!(note["body"].as_str().expect("body").contains("MAPPO"));
    assert!(note["wikilinks"]
        .as_array()
        .expect("wikilinks")
        .iter()
        .any(|link| link == "GRPO"));

    let graph = tool_json(&session.tool(
        "kora_graph_neighbors",
        json!({"entity": "MAPPO", "hops": 1, "limit": 20}),
    ));
    assert_eq!(graph["matched"]["name"], "MAPPO");
    assert!(graph["doc_ids"]
        .as_array()
        .expect("doc ids")
        .iter()
        .any(|id| id == &doc_id));

    let glossary = tool_json(&session.tool(
        "kora_get_glossary",
        json!({"space": "uav-mec-rl", "budget_tokens": 180}),
    ));
    let prompt = glossary["prompt"].as_str().expect("whisper prompt");
    assert!(
        prompt.contains("GRPO"),
        "glossary prompt missing the note's wikilink: {glossary}"
    );

    let proposed = tool_json(&session.tool(
        "kora_propose_memory",
        json!({
            "text": SECRET,
            "kind": "principle",
            "space": "uav-mec-rl",
            "importance": 0.9,
            "source_agent": "integration-test",
            "source_doc_ids": [doc_id],
            "supersedes_hint": "older-principle"
        }),
    ));
    assert_eq!(proposed["status"], "inbox");
    let memory_id = proposed["id"].as_str().expect("memory id").to_string();
    assert!(proposed["source_doc_ids"]
        .as_array()
        .expect("source docs")
        .iter()
        .any(|id| id == &doc_id));

    let recalled = tool_json(&session.tool(
        "kora_recall_memory",
        json!({
            "query": SECRET,
            "space": "uav-mec-rl",
            "include_superseded": false,
            "limit": 5
        }),
    ));
    assert!(
        !recalled.to_string().contains(SECRET),
        "recall leaked inbox text: {recalled}"
    );

    let briefing_result = session.tool("kora_briefing", json!({"budget_tokens": 500}));
    let briefing_text = tool_text(&briefing_result).to_string();
    let briefing = tool_json(&briefing_result);
    assert_eq!(briefing["inbox_pending"], 1);
    assert!(!briefing["markdown"].as_str().unwrap_or("").contains(SECRET));
    assert!(!briefing_text.contains(SECRET), "{briefing_text}");

    let profile = session.call("resources/read", json!({"uri": "kora://profile/briefing"}));
    let profile_text = resource_text(&profile);
    assert_eq!(resource_inbox_pending(profile_text), 1);
    assert!(!profile_text.contains(SECRET), "{profile_text}");

    let engine = KoraEngine::open(Some(&home_path), Box::new(LocalBilingualEmbedder))
        .expect("open vault from the test process");
    engine
        .approve_inbox_item(&memory_id, None, None, None, Some(true), None)
        .expect("approve inbox memory");
    drop(engine);

    let approved = tool_json(&session.tool("kora_briefing", json!({"budget_tokens": 500})));
    assert_eq!(approved["inbox_pending"], 0);
    assert!(
        approved["markdown"]
            .as_str()
            .expect("markdown")
            .contains(SECRET),
        "approved memory missing from briefing: {approved}"
    );
    let approved_profile =
        session.call("resources/read", json!({"uri": "kora://profile/briefing"}));
    let approved_text = resource_text(&approved_profile);
    assert_eq!(resource_inbox_pending(approved_text), 0);
    assert!(approved_text.contains(SECRET), "{approved_text}");

    let recalled_after = tool_json(&session.tool(
        "kora_recall_memory",
        json!({"query": SECRET, "space": "uav-mec-rl", "limit": 5}),
    ));
    assert!(
        recalled_after.to_string().contains(SECRET),
        "approved memory missing from recall: {recalled_after}"
    );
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

    let missing = session.tool("kora_read_note", json!({"doc_id": "doc_missing_note"}));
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

    let missing_space = session.request("prompts/get", json!({"name": "distill-space"}));
    assert_eq!(missing_space["error"]["code"], -32602, "{missing_space}");
}
