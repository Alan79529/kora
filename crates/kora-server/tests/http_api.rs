use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Multipart, State};
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use http_body_util::BodyExt;
use kora_core::{
    add_memory_relation, open_db, KoraEngine, KoraPaths, L0IngestConfig, LocalBilingualEmbedder,
    MemoryView,
};
use kora_server::{build_router, ServerConfig};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tower::ServiceExt;

const OLD_POLICY: &str = "OLD_POLICY keep the centralized MAPPO critic";
const LEAK: &str = "INBOX_SHOULD_NOT_LEAK pasta recipe for tuesday";
const NEW_POLICY: &str = "NEW_POLICY switch to a decentralized critic";

struct Harness {
    app: Router,
    home: TempDir,
}

struct MockAsr {
    base: String,
    captured: Arc<Mutex<Captured>>,
}

#[derive(Default)]
struct Captured {
    prompt: String,
    hotwords: String,
    glossary_postprocess: String,
    response_format: String,
    speaker_profile: String,
    denoise: String,
    language: String,
    file_name: String,
    feedback: Option<Value>,
    switch: Option<Value>,
    enroll_name: String,
    enroll_files: usize,
    deleted_speaker: String,
}

fn harness(asr_server_url: &str) -> Harness {
    harness_with(asr_server_url, false)
}

fn harness_with(asr_server_url: &str, allow_loopback_clips: bool) -> Harness {
    let home = TempDir::new().expect("temp home");
    let engine = Arc::new(
        KoraEngine::open(Some(home.path()), Box::new(LocalBilingualEmbedder)).expect("engine"),
    );
    let app = build_router(
        engine,
        ServerConfig {
            host: "127.0.0.1".to_string(),
            port: 7788,
            asr_server_url: asr_server_url.to_string(),
            allow_loopback_clips,
        },
    );
    Harness { app, home }
}

async fn spawn_mock_asr() -> MockAsr {
    let captured = Arc::new(Mutex::new(Captured::default()));
    let state = Arc::clone(&captured);
    let app = Router::new()
        .route(
            "/health",
            get(|| async {
                Json(json!({
                    "status": "ok",
                    "loaded": true,
                    "model": "v6-large-v3-pro",
                    "model_path": "D:/hf_cache/exported/v6/exp13_v6_large_v3_grpo/ct2_int8_fp16",
                    "device": "cuda",
                    "compute_type": "int8_float16",
                    "vram_mb": 2040.0,
                    "cold_start_sec": 1.2,
                    "speaker_encoder": "cam++"
                }))
            }),
        )
        .route("/v1/audio/transcriptions", post(mock_transcribe))
        .route("/v1/feedback", post(mock_feedback))
        .route("/v1/feedback/hotwords", get(mock_feedback_hotwords))
        .route("/v1/models/switch", post(mock_switch))
        .route("/v1/speakers", get(mock_list_speakers))
        .route("/v1/speakers/enroll", post(mock_enroll_speaker))
        .route(
            "/v1/speakers/{name}",
            axum::routing::delete(mock_delete_speaker),
        )
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let port = listener.local_addr().expect("mock addr").port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("mock asr");
    });
    MockAsr {
        base: format!("http://127.0.0.1:{port}"),
        captured,
    }
}

async fn mock_transcribe(
    State(captured): State<Arc<Mutex<Captured>>>,
    mut multipart: Multipart,
) -> Json<Value> {
    let mut seen = Captured::default();
    while let Some(field) = multipart.next_field().await.expect("asr field") {
        let name = field.name().unwrap_or("").to_string();
        if name == "file" {
            seen.file_name = field.file_name().unwrap_or("").to_string();
            let _ = field.bytes().await.expect("asr file");
        } else {
            let text = field.text().await.expect("asr text");
            match name.as_str() {
                "prompt" => seen.prompt = text,
                "hotwords" => seen.hotwords = text,
                "glossary_postprocess" => seen.glossary_postprocess = text,
                "response_format" => seen.response_format = text,
                "speaker_profile" => seen.speaker_profile = text,
                "denoise" => seen.denoise = text,
                "language" => seen.language = text,
                _ => {}
            }
        }
    }
    {
        let mut slot = captured.lock().expect("capture");
        seen.feedback = slot.feedback.clone();
        seen.switch = slot.switch.clone();
        seen.enroll_name = slot.enroll_name.clone();
        seen.enroll_files = slot.enroll_files;
        seen.deleted_speaker = slot.deleted_speaker.clone();
        *slot = seen;
    }
    Json(json!({
        "text": "transcribed ZXCVBN utterance",
        "language": "zh",
        "model": "v6-large-v3-pro",
        "segments": [{"text": "transcribed ZXCVBN utterance"}],
        "speaker_segments_kept": 12,
        "speaker_segments_rejected": 4,
        "speaker_mean_similarity": 0.81
    }))
}

async fn mock_feedback_hotwords() -> Json<Value> {
    Json(json!({
        "terms": ["MAPPO", "MEC"],
        "hotwords_string": "MAPPO, MEC",
        "count": 2
    }))
}

async fn mock_switch(
    State(captured): State<Arc<Mutex<Captured>>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    captured.lock().expect("capture").switch = Some(body.clone());
    Json(json!({
        "loaded": true,
        "model": body.get("model_name").and_then(Value::as_str).unwrap_or("v6-large-v3-pro"),
        "model_path": body.get("model_path").cloned().unwrap_or(Value::Null),
        "vram_mb": 2040.0
    }))
}

async fn mock_list_speakers() -> Json<Value> {
    Json(json!({
        "object": "list",
        "data": [{"name": "cam-plus"}]
    }))
}

async fn mock_enroll_speaker(
    State(captured): State<Arc<Mutex<Captured>>>,
    mut multipart: Multipart,
) -> Json<Value> {
    let mut name = String::new();
    let mut files = 0usize;
    while let Some(field) = multipart.next_field().await.expect("enroll field") {
        let field_name = field.name().unwrap_or("").to_string();
        if field_name == "file" || field_name == "files" {
            let bytes = field.bytes().await.expect("enroll audio");
            if !bytes.is_empty() {
                files += 1;
            }
        } else if field_name == "name" {
            name = field.text().await.expect("enroll name");
        }
    }
    {
        let mut slot = captured.lock().expect("capture");
        slot.enroll_name = name.clone();
        slot.enroll_files = files;
    }
    Json(json!({"name": name, "clips": files}))
}

async fn mock_delete_speaker(
    State(captured): State<Arc<Mutex<Captured>>>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Json<Value> {
    captured.lock().expect("capture").deleted_speaker = name.clone();
    Json(json!({"deleted": true, "name": name}))
}

async fn mock_feedback(
    State(captured): State<Arc<Mutex<Captured>>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    captured.lock().expect("capture").feedback = Some(body);
    Json(json!({"accepted": true}))
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let (status, _headers, value) = send_full(app, request).await;
    (status, value)
}

async fn send_full(app: &Router, request: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let response = app.clone().oneshot(request).await.expect("oneshot");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({"_raw": String::from_utf8_lossy(&bytes)}))
    };
    (status, headers, value)
}

async fn get_json(app: &Router, uri: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .uri(uri)
        .body(Body::empty())
        .expect("request");
    send(app, request).await
}

async fn send_json(app: &Router, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).expect("json")))
        .expect("request");
    send(app, request).await
}

fn note(title: &str, body: &str, space: &str) -> Value {
    json!({
        "title": title,
        "body": body,
        "space": space,
        "tags": ["mappo"],
        "source": "human"
    })
}

fn percent_encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

struct FilePart<'a> {
    filename: &'a str,
    content_type: &'a str,
    bytes: &'a [u8],
}

fn post_multipart(uri: &str, fields: &[(&str, &str)], file: Option<FilePart<'_>>) -> Request<Body> {
    let boundary = "----KoraTestBoundary7MA";
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    if let Some(file) = file {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
                file.filename, file.content_type
            )
            .as_bytes(),
        );
        body.extend_from_slice(file.bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .expect("multipart request")
}

fn post_multipart_files(
    uri: &str,
    fields: &[(&str, &str)],
    files: &[(&str, FilePart<'_>)],
) -> Request<Body> {
    let boundary = "----KoraTestBoundary7MA";
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    for (field_name, file) in files {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{field_name}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
                file.filename, file.content_type
            )
            .as_bytes(),
        );
        body.extend_from_slice(file.bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .expect("multipart request")
}

fn delete_request(uri: &str) -> Request<Body> {
    Request::builder()
        .method("DELETE")
        .uri(uri)
        .body(Body::empty())
        .expect("delete request")
}

#[tokio::test]
async fn health_notes_search_and_import() {
    let harness = harness("http://127.0.0.1:9");
    let app = &harness.app;

    let (status, health) = get_json(app, "/health").await;
    assert_eq!(status, StatusCode::OK, "{health}");
    assert_eq!(health["version"], kora_server::SERVER_VERSION);
    assert!(
        health["state_fingerprint"]
            .as_str()
            .is_some_and(|value| !value.is_empty()),
        "health must expose state_fingerprint: {health}"
    );
    assert_eq!(health["indexing"]["active"], false);
    assert_eq!(health["asr_server_url"], "http://127.0.0.1:9");
    assert_eq!(health["asr_ws_url"], "ws://127.0.0.1:9/v1/audio/stream");
    assert_eq!(health["note_count"], 0);

    let (status, stream) = get_json(app, "/v1/asr/stream-url").await;
    assert_eq!(status, StatusCode::OK, "{stream}");
    assert_eq!(stream["asr_ws_url"], "ws://127.0.0.1:9/v1/audio/stream");
    assert_eq!(stream["asr_server_url"], "http://127.0.0.1:9");

    let (status, missing) = get_json(app, "/v1/missing").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    assert_eq!(missing["code"], "not_found");

    let (status, bad) = send_json(app, "POST", "/v1/notes", json!({})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    assert_eq!(bad["code"], "bad_request");

    let (status, created) = send_json(
        app,
        "POST",
        "/v1/notes",
        note(
            "无人机MAPPO",
            "无人机轨迹优化采用 MAPPO 算法进行多机协同。",
            "general",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let note_id = created["meta"]["id"].as_str().expect("id").to_string();
    assert_eq!(created["meta"]["title"], "无人机MAPPO");
    assert!(created["body"].as_str().unwrap().contains("MAPPO"));

    let (status, fetched) = get_json(app, &format!("/v1/notes/{note_id}")).await;
    assert_eq!(status, StatusCode::OK, "{fetched}");
    assert_eq!(fetched["meta"]["id"], note_id);

    let (status, space_note) = send_json(
        app,
        "POST",
        "/v1/notes",
        note(
            "Space Token",
            "SPACEONLYTOKEN lives in this space.",
            "uav-mec-rl",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{space_note}");

    let (status, listed) = get_json(app, "/v1/notes?limit=100&offset=0").await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(listed.as_array().unwrap().len() >= 2);

    let (status, spaces) = get_json(app, "/v1/spaces").await;
    assert_eq!(status, StatusCode::OK, "{spaces}");
    assert!(spaces
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["space"] == "uav-mec-rl"));

    let q = percent_encode("无人机轨迹");
    let (status, found) = get_json(app, &format!("/v1/search?q={q}&mode=hybrid&limit=20")).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["query"], "无人机轨迹");
    assert_eq!(found["mode"], "hybrid");
    assert!(found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .any(|hit| hit["title"] == "无人机MAPPO"));

    let (status, filtered) =
        get_json(app, "/v1/search?q=SPACEONLYTOKEN&space=general&mode=hybrid").await;
    assert_eq!(status, StatusCode::OK, "{filtered}");
    assert!(filtered["hits"]
        .as_array()
        .unwrap()
        .iter()
        .all(|hit| hit["title"] != "Space Token" && hit["space"] == "general"));
    let (status, in_space) = get_json(
        app,
        "/v1/search?q=SPACEONLYTOKEN&space=uav-mec-rl&mode=bm25",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{in_space}");
    assert!(in_space["hits"]
        .as_array()
        .unwrap()
        .iter()
        .any(|hit| hit["title"] == "Space Token"));

    let (status, updated) = send_json(
        app,
        "PUT",
        &format!("/v1/notes/{note_id}"),
        note("无人机MAPPO", "更新后的轨迹笔记", "general"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert!(updated["body"]
        .as_str()
        .unwrap()
        .contains("更新后的轨迹笔记"));

    let (status, imported) = send(
        app,
        post_multipart(
            "/v1/notes/import",
            &[("space", "uav-mec-rl"), ("title", "Imported Note")],
            Some(FilePart {
                filename: "my note.md",
                content_type: "text/markdown",
                bytes: b"imported MAPPO glossary line\n",
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{imported}");
    assert_eq!(imported["meta"]["title"], "Imported Note");
    assert_eq!(imported["meta"]["space"], "uav-mec-rl");
    assert_eq!(imported["meta"]["kind"], "file");
    assert!(imported["body"]
        .as_str()
        .unwrap()
        .contains("imported MAPPO glossary line"));

    let (status, deleted) = send(
        app,
        Request::builder()
            .method("DELETE")
            .uri(format!("/v1/notes/{note_id}"))
            .body(Body::empty())
            .expect("delete"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert_eq!(deleted["deleted"], true);
    assert_eq!(deleted["id"], note_id);

    let (status, gone) = get_json(app, &format!("/v1/notes/{note_id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{gone}");
    assert_eq!(gone["code"], "not_found");
}

#[tokio::test]
async fn inbox_approval_hides_inbox_and_supersedes() {
    let harness = harness("http://127.0.0.1:9");
    let app = &harness.app;
    let memory = json!({
        "text": OLD_POLICY,
        "kind": "conclusion",
        "space": "uav-mec-rl",
        "pinned": false
    });
    let (status, active) = send_json(app, "POST", "/v1/memories", memory).await;
    assert_eq!(status, StatusCode::CREATED, "{active}");
    let active_id = active["id"].as_str().expect("active id").to_string();
    assert_eq!(active["status"], "active");

    let (status, pinned) = send_json(
        app,
        "POST",
        &format!("/v1/memories/{active_id}/pin"),
        json!({"pinned": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{pinned}");
    assert_eq!(pinned["pinned"], true);

    let (status, proposed) = send_json(
        app,
        "POST",
        "/v1/memories/propose",
        json!({"text": OLD_POLICY, "kind": "conclusion", "space": "uav-mec-rl"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{proposed}");
    let proposal_id = proposed["id"].as_str().expect("proposal id").to_string();
    assert_eq!(proposed["status"], "inbox");

    let (status, leak) = send_json(
        app,
        "POST",
        "/v1/memories/propose",
        json!({"text": LEAK, "kind": "fact", "space": "uav-mec-rl"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{leak}");
    let leak_id = leak["id"].as_str().expect("leak id").to_string();

    let (status, inbox) = get_json(app, "/v1/inbox?space=uav-mec-rl").await;
    assert_eq!(status, StatusCode::OK, "{inbox}");
    let conflict = inbox
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["memory"]["text"] == OLD_POLICY)
        .expect("conflict row");
    assert!(conflict["conflict_candidates"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["memory"]["id"] == active_id));

    let (status, briefing) = get_json(app, "/v1/briefing?budget_tokens=500&space=uav-mec-rl").await;
    assert_eq!(status, StatusCode::OK, "{briefing}");
    let markdown = briefing["markdown"].as_str().unwrap();
    assert!(markdown.contains("OLD_POLICY"), "{markdown}");
    assert!(!markdown.contains("INBOX_SHOULD_NOT_LEAK"), "{markdown}");

    let (status, approved) = send_json(
        app,
        "POST",
        &format!("/v1/inbox/{proposal_id}/approve"),
        json!({
            "text": NEW_POLICY,
            "supersedes_id": active_id,
            "pinned": true
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "active");
    assert_eq!(approved["text"], NEW_POLICY);
    assert_eq!(approved["id"], proposal_id);

    let (status, superseded) = get_json(
        app,
        "/v1/memories?status=superseded&include_superseded=true&space=uav-mec-rl",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{superseded}");
    let old = superseded
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == active_id)
        .expect("old memory");
    assert_eq!(old["status"], "superseded");
    assert_eq!(old["superseded_by"], proposal_id);

    let (status, after) = get_json(app, "/v1/briefing?budget_tokens=500&space=uav-mec-rl").await;
    assert_eq!(status, StatusCode::OK, "{after}");
    let markdown = after["markdown"].as_str().unwrap();
    assert!(markdown.contains("NEW_POLICY"), "{markdown}");
    assert!(!markdown.contains("OLD_POLICY"), "{markdown}");
    assert!(!markdown.contains("INBOX_SHOULD_NOT_LEAK"), "{markdown}");
    assert!(after["pinned_count"].as_u64().unwrap() >= 1);

    let (status, recalled) = get_json(app, "/v1/memories/recall?q=NEW_POLICY&limit=10").await;
    assert_eq!(status, StatusCode::OK, "{recalled}");
    let recalled_text = recalled.to_string();
    assert!(recalled_text.contains("NEW_POLICY"), "{recalled}");
    assert!(
        !recalled_text.contains("INBOX_SHOULD_NOT_LEAK"),
        "{recalled}"
    );
    assert!(!recalled_text.contains(OLD_POLICY), "{recalled}");

    let (status, rejected) = send_json(
        app,
        "POST",
        &format!("/v1/inbox/{leak_id}/reject"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rejected}");
    assert_eq!(rejected["rejected"], true);
    assert_eq!(rejected["id"], leak_id);

    let (status, removed) = send(
        app,
        Request::builder()
            .method("DELETE")
            .uri(format!("/v1/memories/{proposal_id}"))
            .body(Body::empty())
            .expect("delete"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert_eq!(removed["deleted"], true);
}

#[tokio::test]
async fn graph_and_glossary_alias() {
    let harness = harness("http://127.0.0.1:9");
    let app = &harness.app;
    for (title, body) in [
        ("MAPPO hop", "[[MAPPO]] trains with GRPO"),
        ("GRPO hop", "[[GRPO]] compares with DPO"),
    ] {
        let (status, created) = send_json(
            app,
            "POST",
            "/v1/notes",
            note(title, body, "small-model-rl"),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
    }
    let (status, memory) = send_json(
        app,
        "POST",
        "/v1/memories",
        json!({
            "text": "ZXCVBN anchors the glossary",
            "kind": "principle",
            "space": "uav-mec-rl",
            "pinned": true
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{memory}");

    let (status, graph) = get_json(app, "/v1/graph?space=small-model-rl&max_nodes=120").await;
    assert_eq!(status, StatusCode::OK, "{graph}");
    assert!(graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|node| node["name"] == "MAPPO"));

    let (status, neighbors) =
        get_json(app, "/v1/graph/neighbors?entity=MAPPO&hops=1&limit=30").await;
    assert_eq!(status, StatusCode::OK, "{neighbors}");
    assert_eq!(neighbors["matched"]["name"], "MAPPO");
    assert!(neighbors["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|node| node["name"] == "GRPO"));

    let (status, glossary) = get_json(app, "/v1/glossary?budget_tokens=180").await;
    assert_eq!(status, StatusCode::OK, "{glossary}");
    let (status, alias) = get_json(app, "/glossary?budget_tokens=180").await;
    assert_eq!(status, StatusCode::OK, "{alias}");
    assert_eq!(glossary["terms"], alias["terms"]);
    assert_eq!(glossary["prompt"], alias["prompt"]);
    assert_eq!(glossary["terms"][0], "ZXCVBN");
    assert_eq!(glossary["entries"][0]["term"], "ZXCVBN");
    assert!(glossary["prompt"].as_str().unwrap().starts_with("ZXCVBN"));
    assert!(glossary["token_estimate"].as_u64().unwrap() <= 180);

    let (status, replaced) = send_json(
        app,
        "POST",
        &format!("/v1/memories/{}/supersede", memory["id"].as_str().unwrap()),
        json!({"text": "ZXCVBN remains the glossary anchor", "space": "uav-mec-rl"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replaced}");
    assert_eq!(replaced["status"], "active");
}

#[tokio::test]
async fn asr_transcribe_injects_glossary_and_saves_note() {
    let mock = spawn_mock_asr().await;
    let harness = harness(&mock.base);
    let app = &harness.app;
    let (status, memory) = send_json(
        app,
        "POST",
        "/v1/memories",
        json!({
            "text": "ZXCVBN anchors the glossary",
            "kind": "principle",
            "space": "uav-mec-rl",
            "pinned": true
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{memory}");

    let (status, health) = get_json(app, "/v1/asr/health").await;
    assert_eq!(status, StatusCode::OK, "{health}");
    assert_eq!(health["reachable"], true);
    assert_eq!(health["asr_server_url"], mock.base);
    assert_eq!(
        health["asr_ws_url"],
        format!(
            "{}/v1/audio/stream",
            mock.base.replacen("http://", "ws://", 1)
        )
    );
    assert_eq!(health["upstream"]["status"], "ok");
    assert_eq!(health["loaded"], true);
    assert_eq!(health["model"], "v6-large-v3-pro");
    assert_eq!(health["device"], "cuda");
    assert_eq!(health["compute_type"], "int8_float16");
    assert_eq!(health["speaker_encoder"], "cam++");

    let (status, transcribed) = send(
        app,
        post_multipart(
            "/v1/asr/transcribe",
            &[
                ("space", "uav-mec-rl"),
                ("prompt", "custom-term, ZXCVBN"),
                ("speaker_profile", "cam-plus"),
                ("denoise", "true"),
                ("language", "zh"),
                ("save_as_note", "true"),
                ("title", "PTT capture"),
            ],
            Some(FilePart {
                filename: "sample.wav",
                content_type: "audio/wav",
                bytes: b"RIFFfake-wav",
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{transcribed}");
    assert_eq!(transcribed["transcript"], "transcribed ZXCVBN utterance");
    let glossary_used = transcribed["glossary_used"].as_str().unwrap();
    assert_eq!(
        glossary_used
            .split(',')
            .map(str::trim)
            .filter(|term| term.eq_ignore_ascii_case("ZXCVBN"))
            .count(),
        1,
        "{glossary_used}"
    );
    assert!(glossary_used.contains("custom-term"), "{glossary_used}");
    assert_eq!(transcribed["saved_note"]["meta"]["source"], "voice");
    assert_eq!(transcribed["saved_note"]["meta"]["space"], "uav-mec-rl");
    assert_eq!(transcribed["saved_note"]["meta"]["title"], "PTT capture");
    assert!(transcribed["saved_note"]["body"]
        .as_str()
        .unwrap()
        .contains("transcribed ZXCVBN utterance"));
    assert_eq!(
        transcribed["saved_note"]["voice_meta"]["asr_raw"],
        "transcribed ZXCVBN utterance"
    );
    assert_eq!(
        transcribed["saved_note"]["voice_meta"]["asr_model"],
        "v6-large-v3-pro"
    );
    assert_eq!(
        transcribed["saved_note"]["voice_meta"]["speaker_profile"],
        "cam-plus"
    );
    assert_eq!(
        transcribed["saved_note"]["voice_meta"]["feedback_sent"],
        false
    );
    let saved_id = transcribed["saved_note"]["meta"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    {
        let captured = mock.captured.lock().expect("capture");
        assert_eq!(captured.response_format, "verbose_json");
        assert_eq!(captured.file_name, "sample.wav");
        assert_eq!(captured.speaker_profile, "cam-plus");
        assert_eq!(captured.denoise, "true");
        assert_eq!(captured.language, "zh");
        assert_eq!(
            captured
                .prompt
                .split(',')
                .map(str::trim)
                .filter(|term| term.eq_ignore_ascii_case("ZXCVBN"))
                .count(),
            1,
            "{}",
            captured.prompt
        );
        assert!(
            captured.prompt.contains("custom-term"),
            "{}",
            captured.prompt
        );
        assert!(
            !captured.hotwords.trim().is_empty(),
            "transcribe must forward hotwords: {}",
            captured.hotwords
        );
        assert_eq!(captured.glossary_postprocess, "true");
    }

    let (status, stored) = get_json(app, &format!("/v1/notes/{saved_id}")).await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    assert_eq!(stored["meta"]["source"], "voice");
    assert!(stored["body"]
        .as_str()
        .unwrap()
        .contains("transcribed ZXCVBN utterance"));

    let (status, feedback) = send_json(
        app,
        "POST",
        "/v1/asr/feedback",
        json!({
            "asr_raw": "transcribed ZXCVBN utterance",
            "user_corrected": "transcribed ZXCVBN utterance corrected",
            "speaker_profile": "cam-plus",
            "domain": "uav-mec-rl"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{feedback}");
    assert_eq!(feedback["ok"], true);
    assert_eq!(feedback["upstream"]["accepted"], true);
    let captured = mock.captured.lock().expect("capture");
    let forwarded = captured.feedback.as_ref().expect("feedback");
    assert_eq!(
        forwarded["user_corrected"],
        "transcribed ZXCVBN utterance corrected"
    );
    assert_eq!(forwarded["domain"], "uav-mec-rl");
}

#[tokio::test]
async fn asr_transcribe_unreachable_is_bad_gateway() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("closed port");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    let base = format!("http://127.0.0.1:{port}");
    let harness = harness(&base);
    let app = &harness.app;

    let (status, health) = get_json(app, "/v1/asr/health").await;
    assert_eq!(status, StatusCode::OK, "{health}");
    assert_eq!(health["reachable"], false);
    assert_eq!(health["asr_server_url"], base);
    assert_eq!(
        health["asr_ws_url"],
        format!("{}/v1/audio/stream", base.replacen("http://", "ws://", 1))
    );

    let (status, failed) = send(
        app,
        post_multipart(
            "/v1/asr/transcribe",
            &[("save_as_note", "false")],
            Some(FilePart {
                filename: "sample.wav",
                content_type: "audio/wav",
                bytes: b"RIFFoffline",
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{failed}");
    assert_eq!(failed["code"], "asr_unreachable");
    let message = failed["error"].as_str().unwrap();
    assert_eq!(message, "Local voice engine is unreachable");
    assert!(
        !message.to_ascii_lowercase().contains("reqwest"),
        "{message}"
    );
}

#[tokio::test]
async fn import_folder_endpoint_is_idempotent() {
    let harness = harness("http://127.0.0.1:9");
    let app = &harness.app;
    let vault = TempDir::new().expect("vault");
    let nested = vault.path().join("uav-mec-rl");
    std::fs::create_dir_all(nested.join(".obsidian")).unwrap();
    std::fs::write(
        nested.join(".obsidian").join("app.md"),
        "skip me [[Hidden]]\n",
    )
    .unwrap();
    std::fs::write(
        nested.join("flight.md"),
        "---\ntitle: HTTP Flight\ntags:\n  - mappo\n---\nSee [[Target Note]] and #http-tag.\n",
    )
    .unwrap();
    std::fs::write(vault.path().join("readme.md"), "root [[Wiki Home]]\n").unwrap();

    let path = vault.path().to_string_lossy().into_owned();
    let (status, missing) = send_json(
        app,
        "POST",
        "/v1/notes/import-folder",
        json!({"path": format!("{path}-missing"), "max_files": 500}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{missing}");
    assert_eq!(missing["code"], "bad_request");

    let (status, report) = send_json(
        app,
        "POST",
        "/v1/notes/import-folder",
        json!({"path": path, "max_files": 500}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["imported"], 2, "{report}");
    assert_eq!(report["skipped_unchanged"], 0);
    assert_eq!(report["failed"], 0, "{report}");
    let ids = report["doc_ids"].as_array().unwrap();
    assert_eq!(ids.len(), 2);

    let mut flight_detail = None;
    for id in ids {
        let id = id.as_str().unwrap();
        let (status, detail) = get_json(app, &format!("/v1/notes/{id}")).await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        if detail["meta"]["title"] == "HTTP Flight" {
            flight_detail = Some(detail);
        }
    }
    let flight = flight_detail.expect("flight note");
    assert_eq!(flight["meta"]["space"], "uav-mec-rl");
    assert!(flight["body"].as_str().unwrap().contains("[[Target Note]]"));
    assert!(flight["wikilinks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|link| link == "Target Note"));
    let tags = flight["meta"]["tags"].as_array().unwrap();
    assert!(tags.iter().any(|tag| tag == "mappo"));
    assert!(tags.iter().any(|tag| tag == "http-tag"));

    let (status, again) = send_json(
        app,
        "POST",
        "/v1/notes/import-folder",
        json!({"path": path, "max_files": 500}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["imported"], 0, "{again}");
    assert_eq!(again["skipped_unchanged"], 2, "{again}");
    assert_eq!(again["failed"], 0, "{again}");
}

async fn spawn_raw_asr(status: StatusCode, body: &'static str) -> String {
    let app = Router::new().route(
        "/v1/audio/transcriptions",
        post(move || async move { (status, body) }),
    );
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind raw asr");
    let port = listener.local_addr().expect("mock addr").port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("raw asr");
    });
    format!("http://127.0.0.1:{port}")
}

async fn spawn_drop_mid_request() -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind drop asr");
    let port = listener.local_addr().expect("drop addr").port();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 256];
            let _ = stream.readable().await;
            let _ = stream.try_read(&mut buf);
        }
    });
    format!("http://127.0.0.1:{port}")
}

async fn post_transcribe_sample(app: &Router) -> (StatusCode, Value) {
    send(
        app,
        post_multipart(
            "/v1/asr/transcribe",
            &[("save_as_note", "false")],
            Some(FilePart {
                filename: "sample.wav",
                content_type: "audio/wav",
                bytes: b"RIFFoffline",
            }),
        ),
    )
    .await
}

#[tokio::test]
async fn asr_transcribe_dropped_connection_is_bad_gateway() {
    let base = spawn_drop_mid_request().await;
    let harness = harness(&base);
    let (status, failed) = post_transcribe_sample(&harness.app).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{failed}");
    assert_eq!(failed["code"], "asr_unreachable");
    let message = failed["error"].as_str().unwrap();
    assert_eq!(message, "Local voice engine is unreachable");
    assert!(
        !message.to_ascii_lowercase().contains("reqwest"),
        "{message}"
    );
}

#[tokio::test]
async fn asr_transcribe_upstream_500_is_bad_gateway() {
    let base = spawn_raw_asr(StatusCode::INTERNAL_SERVER_ERROR, "boom").await;
    let harness = harness(&base);
    let (status, failed) = post_transcribe_sample(&harness.app).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{failed}");
    assert_eq!(failed["code"], "asr_upstream");
    let message = failed["error"].as_str().unwrap();
    assert_eq!(message, "Local voice engine returned an error");
    assert!(!message.contains("boom"), "{message}");
}

#[tokio::test]
async fn asr_transcribe_malformed_json_is_bad_gateway() {
    let base = spawn_raw_asr(StatusCode::OK, "{not-json").await;
    let harness = harness(&base);
    let (status, failed) = post_transcribe_sample(&harness.app).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{failed}");
    assert_eq!(failed["code"], "asr_upstream");
    let message = failed["error"].as_str().unwrap();
    assert_eq!(message, "Local voice engine returned an invalid response");
    assert!(!message.contains("{not-json"), "{message}");
}

#[tokio::test]
async fn asr_config_rebuild_graph_and_note_snapshot() {
    let home = TempDir::new().expect("temp home");
    let engine = Arc::new(
        KoraEngine::open(Some(home.path()), Box::new(LocalBilingualEmbedder)).expect("engine"),
    );
    let app = build_router(
        engine,
        ServerConfig {
            host: "127.0.0.1".to_string(),
            port: 7788,
            asr_server_url: "http://127.0.0.1:9".to_string(),
            allow_loopback_clips: false,
        },
    );

    let (status, config) = get_json(&app, "/v1/asr/config").await;
    assert_eq!(status, StatusCode::OK, "{config}");
    assert_eq!(config["asr_server_url"], "http://127.0.0.1:9");
    assert_eq!(config["asr_ws_url"], "ws://127.0.0.1:9/v1/audio/stream");

    let (status, invalid) = send_json(
        &app,
        "PUT",
        "/v1/asr/config",
        json!({"asr_server_url": "ftp://127.0.0.1:8000"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
    assert_eq!(invalid["code"], "bad_request");

    let (status, updated) = send_json(
        &app,
        "PUT",
        "/v1/asr/config",
        json!({"asr_server_url": "http://127.0.0.1:9001/"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["asr_server_url"], "http://127.0.0.1:9001");
    assert_eq!(updated["asr_ws_url"], "ws://127.0.0.1:9001/v1/audio/stream");

    let (status, health) = get_json(&app, "/health").await;
    assert_eq!(status, StatusCode::OK, "{health}");
    assert_eq!(health["asr_server_url"], "http://127.0.0.1:9001");
    assert_eq!(health["asr_ws_url"], "ws://127.0.0.1:9001/v1/audio/stream");
    assert_eq!(health["version"], kora_server::SERVER_VERSION);

    let persisted = std::fs::read_to_string(home.path().join("asr_config.json")).expect("asr json");
    assert!(persisted.contains("http://127.0.0.1:9001"), "{persisted}");

    if std::env::var("ASR_SERVER_URL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .is_none()
    {
        let engine = Arc::new(
            KoraEngine::open(Some(home.path()), Box::new(LocalBilingualEmbedder)).expect("reload"),
        );
        let reloaded = build_router(
            engine,
            ServerConfig {
                host: "127.0.0.1".to_string(),
                port: 7788,
                asr_server_url: "http://127.0.0.1:9".to_string(),
                allow_loopback_clips: false,
            },
        );
        let (status, health) = get_json(&reloaded, "/health").await;
        assert_eq!(status, StatusCode::OK, "{health}");
        assert_eq!(
            health["asr_server_url"], "http://127.0.0.1:9001",
            "{health}"
        );
    }

    let (status, created) = send_json(
        &app,
        "POST",
        "/v1/notes",
        note("Graph Note", "MAPPO trains with GRPO", "general"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");

    let (status, rebuilt) = send_json(&app, "POST", "/v1/graph/rebuild", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{rebuilt}");
    assert!(rebuilt["notes_indexed"].as_u64().unwrap() >= 1, "{rebuilt}");
    assert!(rebuilt["entity_count"].as_u64().unwrap() >= 1, "{rebuilt}");

    let (status, graph) = get_json(&app, "/v1/graph?include_notes=true&min_mentions=1").await;
    assert_eq!(status, StatusCode::OK, "{graph}");
    let nodes = graph["nodes"].as_array().unwrap();
    assert!(
        nodes
            .iter()
            .any(|node| node["kind"] == "note" && node["name"] == "Graph Note"),
        "{graph}"
    );
    assert!(nodes.iter().any(|node| node["name"] == "MAPPO"), "{graph}");
    assert!(
        graph["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|edge| edge["relation"] == "mentions"),
        "{graph}"
    );
}

const CLIP_HTML: &str = r#"<html>
<head>
<title>UAV Energy Paper</title>
<meta property="og:title" content="OG UAV">
<script>evilTokenShouldVanish()</script>
<style>.x{color:red}</style>
</head>
<body>
<nav>Home nav chrome</nav>
<header>Site header chrome</header>
<article>
<h1>UAV Energy Paper</h1>
<p>CLIPONLYTOKEN trajectory optimization for drones.</p>
<pre><code>fn clip_main() {}</code></pre>
<p>Read the <a href="https://example.com/uav">source paper</a>.</p>
<ul><li>energy</li></ul>
</article>
<footer>copyright chrome</footer>
</body>
</html>"#;

async fn spawn_mock_html() -> String {
    let app = Router::new().route(
        "/paper",
        get(|| async {
            (
                [(axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8")],
                CLIP_HTML,
            )
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock html");
    let port = listener.local_addr().expect("html addr").port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("mock html");
    });
    format!("http://127.0.0.1:{port}")
}

#[tokio::test]
async fn clip_url_strips_chrome_and_note_is_searchable() {
    let html_base = spawn_mock_html().await;
    let harness = harness_with("http://127.0.0.1:9", true);
    let app = &harness.app;
    let url = format!("{html_base}/paper");

    let (status, bad) = send_json(
        app,
        "POST",
        "/v1/notes/clip-url",
        json!({"url": "ftp://example.com"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");

    let (status, clipped) = send_json(
        app,
        "POST",
        "/v1/notes/clip-url",
        json!({
            "url": url,
            "space": "uav-mec-rl",
            "tags": ["uav"]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{clipped}");
    assert_eq!(clipped["url"], url);
    assert_eq!(clipped["title"], "UAV Energy Paper");
    assert!(clipped["char_count"].as_u64().unwrap() > 20, "{clipped}");
    let body = clipped["note"]["body"].as_str().unwrap();
    assert!(body.contains(&format!("> Source: {url}")), "{body}");
    assert!(body.contains("> Clipped:"), "{body}");
    assert!(body.contains("# UAV Energy Paper"), "{body}");
    assert!(body.contains("CLIPONLYTOKEN"), "{body}");
    assert!(body.contains("```"), "{body}");
    assert!(body.contains("fn clip_main() {}"), "{body}");
    assert!(
        body.contains("[source paper](https://example.com/uav)"),
        "{body}"
    );
    assert!(!body.contains("evilTokenShouldVanish"), "{body}");
    assert!(!body.contains("Home nav chrome"), "{body}");
    assert!(!body.contains("copyright chrome"), "{body}");
    assert_eq!(clipped["note"]["meta"]["source"], url);
    assert_eq!(clipped["note"]["meta"]["space"], "uav-mec-rl");
    let tags = clipped["note"]["meta"]["tags"].as_array().unwrap();
    assert!(tags.iter().any(|tag| tag == "web-clip"), "{clipped}");
    assert!(tags.iter().any(|tag| tag == "uav"), "{clipped}");

    let (status, found) = get_json(app, "/v1/search?q=CLIPONLYTOKEN&mode=hybrid&limit=10").await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert!(
        found["hits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|hit| hit["title"] == "UAV Energy Paper"),
        "{found}"
    );
}

#[tokio::test]
async fn embeddings_reindex_rewrites_vectors() {
    let harness = harness("http://127.0.0.1:9");
    let app = &harness.app;
    let (status, created) = send_json(
        app,
        "POST",
        "/v1/notes",
        note(
            "Reindex Target",
            "ZXCVBN reindex token lives here.",
            "general",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let (status, memory) = send_json(
        app,
        "POST",
        "/v1/memories",
        json!({
            "text": "ZXCVBN memory for reindex",
            "kind": "fact",
            "space": "general"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{memory}");

    let (status, report) = send_json(app, "POST", "/v1/embeddings/reindex", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["chunks_reindexed"], 0, "{report}");
    assert_eq!(report["memories_reindexed"], 0, "{report}");

    let conn = open_db(&KoraPaths::from_root(harness.home.path())).expect("db");
    conn.execute("UPDATE chunk_vectors SET vector = X''", [])
        .expect("clear chunks");
    conn.execute("UPDATE memories SET vector = X''", [])
        .expect("clear memories");
    drop(conn);

    let (status, report) = send_json(app, "POST", "/v1/embeddings/reindex", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert!(
        report["chunks_reindexed"].as_u64().unwrap() >= 1,
        "{report}"
    );
    assert!(
        report["memories_reindexed"].as_u64().unwrap() >= 1,
        "{report}"
    );
    assert_eq!(report["dim"], 384);
    assert_eq!(report["embedder_model"], "local-bilingual-hash-384");
}

#[tokio::test]
async fn cors_allowlist_echoes_local_origins_and_hides_foreign() {
    let harness = harness("http://127.0.0.1:9");
    let app = &harness.app;

    let (status, headers, _) = send_full(
        app,
        Request::builder()
            .uri("/health")
            .body(Body::empty())
            .expect("request"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());

    for origin in [
        "tauri://localhost",
        "http://tauri.localhost",
        "https://tauri.localhost",
        "http://localhost:1420",
        "http://127.0.0.1:7788",
    ] {
        let (status, headers, _) = send_full(
            app,
            Request::builder()
                .uri("/health")
                .header("origin", origin)
                .body(Body::empty())
                .expect("request"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{origin}");
        assert_eq!(
            headers
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .and_then(|value| value.to_str().ok()),
            Some(origin),
            "{origin}"
        );
    }

    let (status, headers, _) = send_full(
        app,
        Request::builder()
            .uri("/health")
            .header("origin", "https://evil.example")
            .body(Body::empty())
            .expect("request"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(
        headers
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|value| value.to_str().ok()),
        Some("https://evil.example")
    );
}

#[tokio::test]
async fn m1_find_suggest_update_and_glossary_routes() {
    let harness = harness("http://127.0.0.1:9");
    let app = &harness.app;

    let (status, target) = send_json(
        app,
        "POST",
        "/v1/notes",
        note("MAPPO Planner", "Target note for backlinks.", "uav-mec-rl"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{target}");
    let target_id = target["meta"]["id"].as_str().unwrap().to_string();

    let (status, source) = send_json(
        app,
        "POST",
        "/v1/notes",
        note(
            "Experiment Log",
            "Discuss MAPPO Planner and MAPPO in this log. MAPPO again.",
            "uav-mec-rl",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{source}");

    let (status, suggestions) = send_json(
        app,
        "POST",
        "/v1/notes/suggest-links",
        json!({
            "body": "Please cite MAPPO Planner and MAPPO here.",
            "limit": 8
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{suggestions}");
    assert!(suggestions["suggestions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["term"] == "MAPPO Planner"));

    let (status, memory) = send_json(
        app,
        "POST",
        "/v1/memories",
        json!({
            "text": "ACTIVE_FIND prefer MAPPO.",
            "kind": "preference",
            "space": "uav-mec-rl",
            "pinned": true
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{memory}");
    let memory_id = memory["id"].as_str().unwrap().to_string();

    let (status, updated) = send_json(
        app,
        "PUT",
        &format!("/v1/memories/{memory_id}"),
        json!({
            "text": "ACTIVE_FIND prefer GRPO now.",
            "kind": "principle",
            "pinned": true
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["text"], "ACTIVE_FIND prefer GRPO now.");
    assert_eq!(updated["kind"], "principle");

    let (status, found) =
        get_json(app, "/v1/find?q=MAPPO&scope=all&space=uav-mec-rl&limit=8").await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert!(found["notes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|hit| { hit["title"] == "MAPPO Planner" || hit["title"] == "Experiment Log" }));
    assert!(found["memories"]
        .as_array()
        .unwrap()
        .iter()
        .all(|hit| hit["memory"]["status"] == "active"));

    let (status, glossary) = get_json(
        app,
        &format!("/v1/glossary?budget_tokens=180&active_doc_id={target_id}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{glossary}");
    assert!(glossary["hotwords"].is_string(), "{glossary}");
    assert!(glossary["prompt"].is_string(), "{glossary}");
    assert!(glossary.get("token_estimate").is_some(), "{glossary}");

    let (status, missing) = send_json(
        app,
        "POST",
        &format!("/v1/notes/{target_id}/voice-feedback-sent"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
}

#[tokio::test]
async fn clip_url_rejects_ssrf_targets() {
    let harness = harness("http://127.0.0.1:9");
    let app = &harness.app;
    for url in [
        "http://127.0.0.1:1/",
        "http://localhost/",
        "http://169.254.169.254/",
        "http://10.0.0.1/",
        "http://192.168.1.1/",
        "http://[::1]/",
        "http://100.64.0.1/",
    ] {
        let (status, body) =
            send_json(app, "POST", "/v1/notes/clip-url", json!({ "url": url })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{url} {body}");
        assert_eq!(body["code"], "bad_request", "{url} {body}");
    }
}

#[tokio::test]
async fn asr_v6_switch_speakers_and_dual_channel_transcribe() {
    let mock = spawn_mock_asr().await;
    let harness = harness(&mock.base);
    let app = &harness.app;

    let (status, blank) =
        send_json(app, "POST", "/v1/asr/switch", json!({"model_path": "   "})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{blank}");
    assert_eq!(blank["code"], "asr_bad_request");

    let (status, switched) = send_json(
        app,
        "POST",
        "/v1/asr/switch",
        json!({
            "model_path": "D:/hf_cache/exported/v5/exp10_tech_overlap_sft/ct2_int8_fp16",
            "model_name": "v5-turbo-fast"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{switched}");
    assert_eq!(switched["ok"], true);
    assert_eq!(switched["model"], "v5-turbo-fast");
    assert_eq!(
        switched["model_path"],
        "D:/hf_cache/exported/v5/exp10_tech_overlap_sft/ct2_int8_fp16"
    );
    assert_eq!(switched["vram_mb"], 2040.0);
    {
        let captured = mock.captured.lock().expect("capture");
        let forwarded = captured.switch.as_ref().expect("switch");
        assert_eq!(
            forwarded["model_path"],
            "D:/hf_cache/exported/v5/exp10_tech_overlap_sft/ct2_int8_fp16"
        );
        assert_eq!(forwarded["model_name"], "v5-turbo-fast");
    }

    let (status, speakers) = get_json(app, "/v1/asr/speakers").await;
    assert_eq!(status, StatusCode::OK, "{speakers}");
    assert_eq!(speakers["data"][0]["name"], "cam-plus");

    let (status, enrolled) = send(
        app,
        post_multipart_files(
            "/v1/asr/speakers/enroll",
            &[("name", "author")],
            &[
                (
                    "file",
                    FilePart {
                        filename: "clip-a.wav",
                        content_type: "audio/wav",
                        bytes: b"RIFFenroll-a",
                    },
                ),
                (
                    "files",
                    FilePart {
                        filename: "clip-b.wav",
                        content_type: "audio/wav",
                        bytes: b"RIFFenroll-b",
                    },
                ),
            ],
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{enrolled}");
    assert_eq!(enrolled["name"], "author");
    {
        let captured = mock.captured.lock().expect("capture");
        assert_eq!(captured.enroll_name, "author");
        assert_eq!(captured.enroll_files, 2);
    }

    let (status, deleted) = send(app, delete_request("/v1/asr/speakers/author")).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert_eq!(deleted["deleted"], true);
    assert_eq!(
        mock.captured.lock().expect("capture").deleted_speaker,
        "author"
    );

    let (status, memory) = send_json(
        app,
        "POST",
        "/v1/memories",
        json!({
            "text": "ZXCVBN anchors the glossary",
            "kind": "principle",
            "space": "uav-mec-rl",
            "pinned": true
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{memory}");

    let (status, transcribed) = send(
        app,
        post_multipart(
            "/v1/asr/transcribe",
            &[
                ("space", "uav-mec-rl"),
                ("prompt", "custom-term"),
                ("hotwords", "sqlite-vec"),
                ("speaker_profile", "cam-plus"),
                ("save_as_note", "true"),
                ("title", "V6 capture"),
            ],
            Some(FilePart {
                filename: "sample.wav",
                content_type: "audio/wav",
                bytes: b"RIFFv6-wav",
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{transcribed}");
    assert_eq!(transcribed["transcript"], "transcribed ZXCVBN utterance");
    assert_eq!(transcribed["asr_model"], "v6-large-v3-pro");
    assert_eq!(transcribed["speaker_diagnostics"]["kept"], 12);
    assert_eq!(transcribed["speaker_diagnostics"]["rejected"], 4);
    assert_eq!(transcribed["speaker_diagnostics"]["mean_similarity"], 0.81);
    let hotwords_used = transcribed["hotwords_used"].as_str().unwrap();
    assert!(
        hotwords_used
            .split_whitespace()
            .any(|term| term.eq_ignore_ascii_case("sqlite-vec")),
        "{hotwords_used}"
    );
    assert_eq!(
        transcribed["saved_note"]["voice_meta"]["prompt_used"],
        transcribed["glossary_used"]
    );
    let saved_id = transcribed["saved_note"]["meta"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    {
        let captured = mock.captured.lock().expect("capture");
        assert!(
            captured.prompt.contains("custom-term"),
            "{}",
            captured.prompt
        );
        assert!(
            captured
                .hotwords
                .split_whitespace()
                .any(|term| term.eq_ignore_ascii_case("sqlite-vec")),
            "{}",
            captured.hotwords
        );
        assert_eq!(captured.glossary_postprocess, "true");
        assert_eq!(captured.response_format, "verbose_json");
    }

    let (status, feedback) = send_json(
        app,
        "POST",
        "/v1/asr/feedback",
        json!({
            "asr_raw": "transcribed ZXCVBN utterance",
            "user_corrected": "transcribed ZXCVBN utterance corrected",
            "speaker_profile": "cam-plus",
            "domain": "uav-mec-rl",
            "prompt_used": transcribed["glossary_used"],
            "doc_id": saved_id
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{feedback}");
    {
        let captured = mock.captured.lock().expect("capture");
        let forwarded = captured.feedback.as_ref().expect("feedback");
        assert_eq!(forwarded["prompt_used"], transcribed["glossary_used"]);
        assert!(forwarded.get("doc_id").is_none(), "{forwarded}");
    }
    let (status, stored) = get_json(app, &format!("/v1/notes/{saved_id}")).await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    assert_eq!(stored["voice_meta"]["feedback_sent"], true);
}

#[tokio::test]
async fn asr_transcribe_maps_busy_loading_and_missing_speaker() {
    for (upstream, expected_status, expected_code, expected_message) in [
        (
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::TOO_MANY_REQUESTS,
            "asr_busy",
            "Local voice engine is busy",
        ),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::SERVICE_UNAVAILABLE,
            "asr_loading",
            "Local voice engine is still loading",
        ),
        (
            StatusCode::NOT_FOUND,
            StatusCode::NOT_FOUND,
            "speaker_not_found",
            "Speaker profile was not found",
        ),
        (
            StatusCode::BAD_REQUEST,
            StatusCode::BAD_REQUEST,
            "asr_bad_request",
            "Invalid transcription request",
        ),
    ] {
        let base = spawn_raw_asr(upstream, "busy").await;
        let harness = harness(&base);
        let (status, failed) = post_transcribe_sample(&harness.app).await;
        assert_eq!(status, expected_status, "{failed}");
        assert_eq!(failed["code"], expected_code, "{failed}");
        assert_eq!(failed["error"], expected_message, "{failed}");
    }
}

#[tokio::test]
async fn asr_switch_unsupported_when_upstream_missing() {
    let base = spawn_raw_asr(StatusCode::OK, "{}").await;
    let harness = harness(&base);
    let (status, failed) = send_json(
        &harness.app,
        "POST",
        "/v1/asr/switch",
        json!({"model_path": "D:/models/v6"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{failed}");
    assert_eq!(failed["code"], "switch_unsupported");
}

fn write_l0_http_fixtures(root: &std::path::Path) -> L0IngestConfig {
    let brain = root.join("brain");
    let transcript = brain
        .join("sess-anti-http")
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl");
    std::fs::create_dir_all(transcript.parent().expect("transcript parent")).expect("brain dirs");
    std::fs::write(
        &transcript,
        concat!(
            "{\"step_index\":0,\"source\":\"USER\",\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-01T00:00:00Z\",\"content\":\"Plan the vault migration\"}\n",
            "{\"step_index\":1,\"source\":\"MODEL\",\"type\":\"GENERIC\",\"created_at\":\"2026-12-01T00:00:03Z\",\"content\":\"Migration uses Schema v4\"}\n",
        ),
    )
    .expect("antigravity transcript");

    let cursor_file = root
        .join("projects")
        .join("d-workspace-oss-kora")
        .join("agent-transcripts")
        .join("sess-cursor-http")
        .join("sess-cursor-http.jsonl");
    std::fs::create_dir_all(cursor_file.parent().expect("cursor parent")).expect("cursor dirs");
    std::fs::write(
        &cursor_file,
        concat!(
            "{\"role\":\"user\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"Search MAPPO notes\"}]}}\n",
            "{\"role\":\"assistant\",\"message\":{\"content\":\"Found the MAPPO note\"}}\n",
        ),
    )
    .expect("cursor transcript");

    let history = root.join("history.json");
    std::fs::write(
        &history,
        r#"[{"id":"utt-http-1","created_at":"2026-12-02T00:00:00Z","text":"raw mappo","edited_text":"MAPPO trajectory","duration_ms":1200,"model":"v6"}]"#,
    )
    .expect("whisper history");

    let secret = "sk-abcdefghijklmnopqrstuvwxyz123456";
    let records = root.join("records.jsonl");
    std::fs::write(
        &records,
        format!(
            "{{\"record_id\":\"rec-http-1\",\"created_at\":\"2026-12-02T00:01:00Z\",\"asr_raw\":\"use mapo with {secret}\",\"user_corrected\":\"use MAPPO with {secret}\",\"diff_terms\":[\"MAPPO\"]}}\n"
        ),
    )
    .expect("whisper records");

    L0IngestConfig {
        antigravity_brain_dir: Some(brain),
        cursor_projects_dir: Some(root.join("projects")),
        whisperflow_history_json: Some(history),
        whisperflow_feedback_jsonl: Some(records),
        ..L0IngestConfig::default()
    }
}

#[tokio::test]
async fn v4_ingest_relations_and_whisper_pairs_routes() {
    let harness = harness("http://127.0.0.1:9");
    let app = &harness.app;

    let (status, ingest) = get_json(app, "/v1/ingest/status").await;
    assert_eq!(status, StatusCode::OK, "{ingest}");
    let sources = ingest["sources"].as_array().expect("sources");
    assert_eq!(sources.len(), 6, "{ingest}");
    assert_eq!(sources[0]["source"], "antigravity");
    assert_eq!(sources[1]["source"], "cursor");
    assert_eq!(sources[2]["source"], "whisperflow");
    assert_eq!(sources[3]["source"], "codex");
    assert_eq!(sources[4]["source"], "claude_code");
    assert_eq!(sources[5]["source"], "workbuddy");
    assert!(ingest.get("total_events").is_some(), "{ingest}");
    assert!(ingest.get("pending_dream_events").is_some(), "{ingest}");
    assert!(ingest.get("gate_active").is_some(), "{ingest}");
    assert_eq!(ingest["total_events"], 0, "{ingest}");
    assert_eq!(ingest["pending_dream_events"], 0, "{ingest}");

    let fixtures = TempDir::new().expect("l0 fixtures");
    let config = write_l0_http_fixtures(fixtures.path());
    let body = serde_json::to_value(&config).expect("config json");
    let (status, first) = send_json(app, "POST", "/v1/ingest/sync", body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert!(first["inserted"].as_u64().unwrap() >= 6, "{first}");
    assert_eq!(first["skipped_duplicates"], 0, "{first}");

    let (status, second) = send_json(app, "POST", "/v1/ingest/sync", body).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(second["inserted"], 0, "{second}");
    assert!(second["skipped_duplicates"].as_u64().unwrap() >= 6, "{second}");

    let (status, after) = get_json(app, "/v1/ingest/status").await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(after["total_events"], first["inserted"], "{after}");
    assert_eq!(after["pending_dream_events"], first["inserted"], "{after}");
    let after_sources = after["sources"].as_array().expect("sources after");
    assert!(
        after_sources
            .iter()
            .any(|item| item["source"] == "antigravity" && item["event_count"].as_u64().unwrap() >= 2),
        "{after}"
    );
    assert!(
        after_sources
            .iter()
            .any(|item| item["source"] == "cursor" && item["event_count"].as_u64().unwrap() >= 2),
        "{after}"
    );
    assert!(
        after_sources.iter().any(|item| {
            item["source"] == "whisperflow" && item["event_count"].as_u64().unwrap() >= 2
        }),
        "{after}"
    );

    let (status, left) = send_json(
        app,
        "POST",
        "/v1/memories",
        json!({
            "text": "MAPPO remains the preferred trainer",
            "kind": "conclusion",
            "space": "uav-mec-rl"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{left}");
    let (status, right) = send_json(
        app,
        "POST",
        "/v1/memories",
        json!({
            "text": "MATD3 is the continuous-control baseline",
            "kind": "fact",
            "space": "uav-mec-rl"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{right}");
    let left_id = left["id"].as_str().expect("left id").to_string();
    let right_id = right["id"].as_str().expect("right id").to_string();
    let conn = open_db(&KoraPaths::from_root(harness.home.path())).expect("db");
    add_memory_relation(
        &conn,
        &left_id,
        &right_id,
        MemoryView::Semantic,
        "COMPLEMENT",
        0.91,
    )
    .expect("relation");
    drop(conn);

    let (status, relations) = get_json(app, &format!("/v1/memories/{left_id}/relations")).await;
    assert_eq!(status, StatusCode::OK, "{relations}");
    let edges = relations.as_array().expect("relations");
    assert_eq!(edges.len(), 1, "{relations}");
    assert_eq!(edges[0]["src_id"], left_id);
    assert_eq!(edges[0]["dst_id"], right_id);
    assert_eq!(edges[0]["relation"], "COMPLEMENT");
    assert_eq!(edges[0]["peer_id"], right_id);
    assert!(
        edges[0]["peer_text"]
            .as_str()
            .is_some_and(|text| text.contains("MATD3")),
        "{relations}"
    );

    let (status, pairs) = get_json(app, "/v1/dream/whisper-pairs?limit=200").await;
    assert_eq!(status, StatusCode::OK, "{pairs}");
    assert!(pairs["count"].as_u64().unwrap() >= 1, "{pairs}");
    let pair_rows = pairs["pairs"].as_array().expect("pairs");
    assert_eq!(pair_rows.len() as u64, pairs["count"].as_u64().unwrap());
    let pair = pair_rows
        .iter()
        .find(|item| {
            item["raw_asr"]
                .as_str()
                .is_some_and(|text| text.contains("mapo"))
        })
        .expect("correction pair");
    assert!(
        pair["raw_asr"]
            .as_str()
            .is_some_and(|text| text.contains("[REDACTED]")),
        "{pair}"
    );
    assert!(
        pair["corrected"]
            .as_str()
            .is_some_and(|text| text.contains("[REDACTED]") && text.contains("MAPPO")),
        "{pair}"
    );
    assert!(
        !pair.to_string().contains("sk-abcdefghijklmnopqrstuvwxyz123456"),
        "{pair}"
    );
}

#[tokio::test]
async fn doctor_endpoint_returns_sanitized_report_and_probes_services() {
    let mock = spawn_mock_asr().await;
    let harness = harness(&mock.base);
    let app = &harness.app;

    let (status, _) = send_json(
        app,
        "POST",
        "/v1/notes",
        json!({
            "title": "Doctor Secret Note",
            "body": "NEVER_LEAK_DOCTOR_BODY sk-secret1234567890abcdefgh",
            "space": "personal"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, _) = send_json(
        app,
        "POST",
        "/v1/memories/propose",
        json!({
            "text": "NEVER_LEAK_INBOX_MEMORY",
            "space": "personal",
            "source_agent": "cursor"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, report) = get_json(app, "/api/doctor?self_check=false").await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert!(matches!(
        report["overall_status"].as_str(),
        Some("ok" | "warning" | "error")
    ));
    let findings = report["findings"].as_array().expect("findings array");
    assert!(
        findings
            .iter()
            .any(|f| f["code"].as_str() == Some("empty_recall_inbox_only")),
        "expected empty_recall_inbox_only in {findings:?}"
    );
    let services = report["services"].as_array().expect("services array");
    let asr = services
        .iter()
        .find(|s| s["name"].as_str() == Some("whisperflow-asr"))
        .expect("asr service probe");
    assert_eq!(asr["status"], "healthy", "{asr}");
    let markdown = report["markdown"].as_str().expect("markdown string");
    assert!(markdown.contains("# Kora Doctor Report"));
    assert_eq!(report["vault"]["note_count"], 1);
    assert_eq!(report["vault"]["active_memory_count"], 0);
    assert_eq!(report["vault"]["inbox_count"], 1);
    assert_eq!(report["clients"].as_array().map(Vec::len), Some(10));

    let serialized = report.to_string();
    assert!(!serialized.contains("NEVER_LEAK_DOCTOR_BODY"));
    assert!(!serialized.contains("NEVER_LEAK_INBOX_MEMORY"));
    assert!(!serialized.contains("sk-secret1234567890"));

    let (status, self_checked) = get_json(app, "/api/doctor?self_check=true").await;
    assert_eq!(status, StatusCode::OK, "{self_checked}");
    assert!(self_checked["findings"].is_array());
}
