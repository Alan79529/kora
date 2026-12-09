use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::thread;

use pkb_engine::knowledge::IngestKind;
use pkb_engine::paths::Paths;
use pkb_engine::Engine;
use serde_json::{json, Value};
use tempfile::tempdir;

fn spawn_server(engine: Engine) -> (std::io::PipeWriter, BufReader<std::io::PipeReader>) {
    let (server_read, client_write) = std::io::pipe().expect("client->server pipe");
    let (client_read, server_write) = std::io::pipe().expect("server->client pipe");
    thread::spawn(move || {
        pkb_rpc::serve(BufReader::new(server_read), server_write, engine).expect("rpc serve");
    });
    (client_write, BufReader::new(client_read))
}

fn call(
    writer: &mut std::io::PipeWriter,
    reader: &mut BufReader<std::io::PipeReader>,
    id: u64,
    method: &str,
    params: Value,
) -> Value {
    let request = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    writeln!(writer, "{request}").expect("write request");
    writer.flush().expect("flush");
    let mut line = String::new();
    reader.read_line(&mut line).expect("read response");
    serde_json::from_str(&line).expect("parse response json")
}

fn open_engine() -> (tempfile::TempDir, Engine) {
    let dir = tempdir().expect("temp vault");
    let paths = Paths::project(dir.path());
    paths.ensure_layout().expect("layout");
    let engine = Engine::open(paths).expect("open engine");
    (dir, engine)
}

#[test]
fn status_returns_ok_true() {
    let (_dir, engine) = open_engine();
    let (mut writer, mut reader) = spawn_server(engine);
    let response = call(&mut writer, &mut reader, 1, "status", json!({}));
    assert_eq!(response["jsonrpc"], "2.0");
    assert_eq!(response["id"], 1);
    assert_eq!(
        response["result"]["ok"], true,
        "status result.ok should be true: {response}"
    );
}

#[test]
fn remember_then_memory_digest_on_same_connection() {
    let (_dir, engine) = open_engine();
    let (mut writer, mut reader) = spawn_server(engine);

    let remembered = call(
        &mut writer,
        &mut reader,
        2,
        "remember",
        json!({
            "scope": "global",
            "text": "prefer conventional commits"
        }),
    );
    assert!(
        remembered["error"].is_null(),
        "remember failed: {remembered}"
    );
    assert_eq!(remembered["result"]["text"], "prefer conventional commits");

    let digest = call(
        &mut writer,
        &mut reader,
        3,
        "memory_digest",
        json!({ "budget_chars": 200 }),
    );
    assert!(digest["error"].is_null(), "digest failed: {digest}");
    let text = digest["result"]["text"]
        .as_str()
        .expect("digest text string");
    assert!(
        text.contains("prefer conventional commits"),
        "digest should contain remembered text: {digest}"
    );
}

#[test]
fn domain_glossary_defaults_clamps_and_returns_an_empty_zero_budget() {
    let (_dir, engine) = open_engine();
    let (mut writer, mut reader) = spawn_server(engine);

    let zero = call(
        &mut writer,
        &mut reader,
        11,
        "domain_glossary",
        json!({ "budget_tokens": 0 }),
    );
    assert!(zero["error"].is_null(), "zero budget failed: {zero}");
    assert_eq!(zero["result"]["prompt"], "");
    assert_eq!(zero["result"]["terms"], json!([]));
    assert_eq!(zero["result"]["estimated_tokens"], 0);
    assert_eq!(zero["result"]["budget_tokens"], 0);

    let clamped = call(
        &mut writer,
        &mut reader,
        12,
        "domain_glossary",
        json!({ "budget_tokens": 999 }),
    );
    assert!(clamped["error"].is_null(), "clamp failed: {clamped}");
    assert_eq!(clamped["result"]["budget_tokens"], 220);
    assert!(
        clamped["result"]["estimated_tokens"]
            .as_u64()
            .unwrap_or(999)
            <= 220
    );

    let defaulted = call(&mut writer, &mut reader, 13, "domain_glossary", json!({}));
    assert!(defaulted["error"].is_null(), "default failed: {defaulted}");
    assert_eq!(defaulted["result"]["budget_tokens"], 180);
}

#[test]
fn promote_to_memory_round_trips_and_rejects_bad_paths() {
    let (dir, engine) = open_engine();
    let note = dir.path().join("voice.md");
    fs::write(&note, "hello from vault").expect("write note");
    engine.ingest(&note, IngestKind::Note).expect("ingest note");
    let (mut writer, mut reader) = spawn_server(engine);

    let promoted = call(
        &mut writer,
        &mut reader,
        21,
        "promote_to_memory",
        json!({
            "path": "notes/voice.md",
            "text": "  remember Tantivy  "
        }),
    );
    assert!(promoted["error"].is_null(), "promote failed: {promoted}");
    assert_eq!(promoted["result"]["text"], "remember Tantivy");
    assert_eq!(promoted["result"]["source"], "doc:notes/voice.md");
    assert_eq!(promoted["result"]["scope"], "project");

    let digest = call(
        &mut writer,
        &mut reader,
        22,
        "memory_digest",
        json!({ "budget_chars": 200 }),
    );
    let text = digest["result"]["text"].as_str().unwrap_or("");
    assert!(
        text.contains("remember Tantivy"),
        "digest should contain promoted memory: {digest}"
    );

    let blank = call(
        &mut writer,
        &mut reader,
        23,
        "promote_to_memory",
        json!({ "path": "notes/voice.md", "text": "   " }),
    );
    assert_eq!(blank["error"]["code"], -32602, "blank text: {blank}");

    let missing = call(
        &mut writer,
        &mut reader,
        24,
        "promote_to_memory",
        json!({ "path": "notes/missing.md", "text": "nope" }),
    );
    assert!(missing["error"].is_object(), "missing path: {missing}");

    let escaped = call(
        &mut writer,
        &mut reader,
        25,
        "promote_to_memory",
        json!({ "path": "../secret.md", "text": "nope" }),
    );
    assert!(escaped["error"].is_object(), "escaping path: {escaped}");

    let bad_scope = call(
        &mut writer,
        &mut reader,
        26,
        "promote_to_memory",
        json!({ "path": "notes/voice.md", "text": "x", "scope": "nope" }),
    );
    assert_eq!(bad_scope["error"]["code"], -32602, "bad scope: {bad_scope}");
}

#[test]
fn unknown_method_returns_jsonrpc_error() {
    let (_dir, engine) = open_engine();
    let (mut writer, mut reader) = spawn_server(engine);
    let response = call(&mut writer, &mut reader, 9, "not_a_method", json!({}));
    assert!(
        response["error"].is_object(),
        "unknown method must be a JSON-RPC error: {response}"
    );
    assert_eq!(response["error"]["code"], -32601);
}
