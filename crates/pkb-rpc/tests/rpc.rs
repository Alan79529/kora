use std::io::{BufRead, BufReader, Write};
use std::thread;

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
