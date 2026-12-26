//! Four `kora-mcp` stdio sessions plus one live `kora-server` HTTP instance
//! hammer the same `KORA_HOME` SQLite WAL directory concurrently.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use kora_core::{KoraEngine, LocalBilingualEmbedder};
use kora_server::{build_router, ServerConfig};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

const AGENT_COUNT: usize = 4;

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
        assert_no_sqlite_busy(&response.to_string());
        assert_no_sqlite_busy(&self.stderr_text());
        assert!(
            response.get("error").is_none(),
            "unexpected jsonrpc error {response}; stderr: {}",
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

    fn init_mcp(&mut self) {
        self.call(
            "initialize",
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "concurrent-agents", "version": "0.0.0"}
            }),
        );
        self.notify("notifications/initialized");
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

struct LiveServer {
    base_url: String,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl LiveServer {
    fn spawn(home: &Path) -> Self {
        let home = home.to_path_buf();
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<String>(1);
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            runtime.block_on(async move {
                let engine = Arc::new(
                    KoraEngine::open(Some(&home), Box::new(LocalBilingualEmbedder))
                        .expect("server engine"),
                );
                let listener = TcpListener::bind("127.0.0.1:0")
                    .await
                    .expect("bind kora-server");
                let port = listener.local_addr().expect("addr").port();
                let base = format!("http://127.0.0.1:{port}");
                let app = build_router(
                    engine,
                    ServerConfig {
                        host: "127.0.0.1".to_string(),
                        port,
                        asr_server_url: "http://127.0.0.1:9".to_string(),
                        allow_loopback_clips: false,
                    },
                );
                ready_tx.send(base.clone()).expect("ready");
                axum::serve(listener, app)
                    .with_graceful_shutdown(async {
                        let _ = shutdown_rx.await;
                    })
                    .await
                    .expect("serve");
            });
        });
        let base_url = ready_rx
            .recv_timeout(Duration::from_secs(30))
            .expect("server url");
        Self {
            base_url,
            shutdown: Some(shutdown_tx),
            thread: Some(thread),
        }
    }
}

impl Drop for LiveServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn tool_json(result: &Value) -> Value {
    assert_eq!(result["content"][0]["type"], "text");
    let text = result["content"][0]["text"].as_str().expect("tool text");
    assert_no_sqlite_busy(text);
    assert_eq!(result["isError"], false, "{result}");
    serde_json::from_str(text)
        .unwrap_or_else(|err| panic!("tool text was not JSON ({err}): {text}"))
}

fn assert_no_sqlite_busy(text: &str) {
    let lower = text.to_ascii_lowercase();
    assert!(
        !lower.contains("sqlite_busy")
            && !lower.contains("database is locked")
            && !lower.contains("sqlite remained busy"),
        "sqlite busy surfaced: {text}"
    );
}

fn http_post_json(base: &str, path: &str, body: &Value) -> (u16, Value) {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .expect("http client");
    let response = client
        .post(format!("{base}{path}"))
        .json(body)
        .send()
        .expect("post");
    let status = response.status().as_u16();
    let bytes = response.bytes().expect("body");
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({ "_raw": String::from_utf8_lossy(&bytes) }))
    };
    assert_no_sqlite_busy(&value.to_string());
    (status, value)
}

fn http_get_json(base: &str, path: &str) -> (u16, Value) {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .expect("http client");
    let response = client.get(format!("{base}{path}")).send().expect("get");
    let status = response.status().as_u16();
    let bytes = response.bytes().expect("body");
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({ "_raw": String::from_utf8_lossy(&bytes) }))
    };
    assert_no_sqlite_busy(&value.to_string());
    (status, value)
}

#[derive(Clone)]
struct AgentOutcome {
    agent_id: usize,
    note_id: String,
    note_token: String,
    memory_id: String,
    memory_token: String,
}

#[test]
fn four_mcp_agents_and_server_share_wal_without_busy() {
    let home = tempfile::tempdir().expect("tempdir");
    let home_path: PathBuf = home.path().to_path_buf();
    {
        let _seed = KoraEngine::open(Some(&home_path), Box::new(LocalBilingualEmbedder))
            .expect("seed vault");
    }

    let _server = LiveServer::spawn(&home_path);
    let base = _server.base_url.clone();

    let barrier = Arc::new(Barrier::new(AGENT_COUNT));
    let outcomes = Arc::new(Mutex::new(Vec::<AgentOutcome>::new()));
    let failed = Arc::new(AtomicBool::new(false));

    let mut handles = Vec::with_capacity(AGENT_COUNT);
    for agent_id in 0..AGENT_COUNT {
        let home = home_path.clone();
        let base = base.clone();
        let barrier = Arc::clone(&barrier);
        let outcomes = Arc::clone(&outcomes);
        let failed = Arc::clone(&failed);
        handles.push(std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_agent(agent_id, &home, &base, &barrier)
            }));
            match result {
                Ok(outcome) => outcomes.lock().expect("outcomes").push(outcome),
                Err(_) => failed.store(true, Ordering::SeqCst),
            }
        }));
    }

    for handle in handles {
        handle.join().expect("agent thread join");
    }
    assert!(!failed.load(Ordering::SeqCst), "an agent thread panicked");

    let outcomes = outcomes.lock().expect("outcomes").clone();
    assert_eq!(outcomes.len(), AGENT_COUNT);

    let engine = KoraEngine::open(Some(&home_path), Box::new(LocalBilingualEmbedder))
        .expect("verify engine");
    for outcome in &outcomes {
        let note = engine
            .get_note(&outcome.note_id)
            .unwrap_or_else(|err| panic!("note {} missing: {err}", outcome.note_id));
        assert!(
            note.body.contains(&outcome.note_token),
            "note body inconsistent: {}",
            note.body
        );

        let memories = engine
            .list_memories(Some("active"), Some("uav-mec-rl"), false, 200)
            .expect("list memories");
        let record = memories
            .iter()
            .find(|item| item.id == outcome.memory_id)
            .unwrap_or_else(|| panic!("memory {} not active: {memories:?}", outcome.memory_id));
        assert!(
            record.text.contains(&format!("agent {}", outcome.agent_id)),
            "memory text inconsistent: {}",
            record.text
        );
    }

    let (status, inbox) = http_get_json(&base, "/v1/inbox?limit=50");
    assert_eq!(status, 200, "{inbox}");
    let inbox_rows = inbox.as_array().cloned().unwrap_or_default();
    let pending: Vec<_> = inbox_rows
        .iter()
        .filter(|row| {
            outcomes
                .iter()
                .any(|out| row["memory"]["id"].as_str() == Some(out.memory_id.as_str()))
        })
        .collect();
    assert!(
        pending.is_empty(),
        "inbox still holds agent proposals: {pending:?}"
    );

    for outcome in &outcomes {
        let recalled = engine
            .recall_memories(&outcome.memory_token, Some("uav-mec-rl"), false, 10)
            .expect("recall");
        let blob = serde_json::to_string(&recalled).expect("recall json");
        assert!(
            blob.contains(&format!("agent {}", outcome.agent_id))
                || blob.contains(&outcome.memory_token),
            "approved memory missing from recall: {blob}"
        );
    }

    let (status, listed) = http_get_json(&base, "/v1/notes?limit=100&offset=0");
    assert_eq!(status, 200, "{listed}");
    let notes = listed.as_array().expect("notes array");
    for outcome in &outcomes {
        // GET /v1/notes returns Vec<NoteRecord> (`id` at the top level, no `meta`/`body`).
        let found = notes.iter().any(|item| {
            item.get("id").and_then(Value::as_str) == Some(outcome.note_id.as_str())
                || item
                    .get("meta")
                    .and_then(|meta| meta.get("id"))
                    .and_then(Value::as_str)
                    == Some(outcome.note_id.as_str())
        });
        assert!(
            found,
            "HTTP list missing agent {} note {}; response: {listed}",
            outcome.agent_id, outcome.note_id
        );
    }
}

fn run_agent(agent_id: usize, home: &Path, base: &str, barrier: &Barrier) -> AgentOutcome {
    let note_token = format!("CONCURRENT_NOTE_A{agent_id}_7f3c");
    let memory_token = format!("CONCURRENT_MEM_A{agent_id}_7f3c");
    let mut session = Session::spawn(home);
    session.init_mcp();
    barrier.wait();

    let saved = tool_json(&session.tool(
        "kora_write",
        json!({
            "title": format!("Agent {agent_id} WAL stress"),
            "body": format!("{note_token} — MAPPO [[WAL]] 并发笔记."),
            "space": "uav-mec-rl",
            "tags": ["concurrent", format!("agent-{agent_id}")],
            "source": "concurrent-agents-test"
        }),
    ));
    let note_id = saved["meta"]["id"].as_str().expect("note id").to_string();

    let hits = tool_json(&session.tool(
        "kora_find",
        json!({
            "query": note_token,
            "space": "uav-mec-rl",
            "limit": 8
        }),
    ));
    assert!(
        hits["notes"]
            .as_array()
            .expect("notes")
            .iter()
            .any(|hit| hit["doc_id"] == note_id),
        "find missed saved note: {hits}"
    );

    let proposed = tool_json(&session.tool(
        "kora_remember",
        json!({
            "content": format!("{memory_token} agent {agent_id} concurrent inbox proposal"),
            "category": "principle",
            "space": "uav-mec-rl",
            "agent": format!("agent-{agent_id}"),
            "sources": [note_id.clone()],
        }),
    ));
    assert_eq!(proposed["status"], "inbox");
    let memory_id = proposed["id"].as_str().expect("memory id").to_string();

    let context = tool_json(&session.tool("kora_context", json!({"budget_tokens": 600})));
    let markdown = context["profile_markdown"].as_str().unwrap_or("");
    assert!(
        !markdown.contains(&memory_token),
        "context leaked inbox memory: {context}"
    );
    assert!(
        !context.to_string().contains(&memory_token),
        "context leaked inbox memory: {context}"
    );

    let (status, approve_body) = http_post_json(
        base,
        &format!("/v1/inbox/{memory_id}/approve"),
        &json!({
            "text": format!("approved via HTTP during concurrent load agent {agent_id}"),
        }),
    );
    assert_eq!(status, 200, "{approve_body}");
    assert_eq!(approve_body["status"], "active");

    let after = tool_json(&session.tool("kora_context", json!({"budget_tokens": 600})));
    let after_md = after["profile_markdown"].as_str().unwrap_or("");
    assert!(
        after_md.contains(&format!("agent {agent_id}")),
        "approved memory should appear in context: {after}"
    );

    assert_no_sqlite_busy(&session.stderr_text());

    AgentOutcome {
        agent_id,
        note_id,
        note_token,
        memory_id,
        memory_token,
    }
}
