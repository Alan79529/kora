use std::fs;
use std::path::Path;

use kora_core::{
    add_memory_relation, compile_briefing, configure_connection, count_raw_events, create_memory,
    ingest_status, init_schema, list_memory_relations, list_unconsolidated_events,
    mark_events_consolidated, open_db, parse_antigravity_dir, parse_claude_dir, parse_codex_dir,
    parse_cursor_dir, parse_whisperflow_sources, parse_workbuddy_dir, recall_memories,
    redact_secrets, Connection, CreateMemoryInput, KoraEngine, KoraPaths, L0IngestConfig,
    LocalBilingualEmbedder, MemoryView,
};
use tempfile::TempDir;

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir");
    }
    fs::write(path, contents).expect("write");
}

fn v3_schema_sql() -> &'static str {
    r#"
CREATE TABLE schema_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE memories (
    id TEXT PRIMARY KEY,
    text TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'conclusion',
    space TEXT NOT NULL DEFAULT 'general',
    status TEXT NOT NULL DEFAULT 'active',
    pinned INTEGER NOT NULL DEFAULT 0,
    importance REAL NOT NULL DEFAULT 0.7,
    decay_half_life_days REAL NOT NULL DEFAULT 90.0,
    access_count INTEGER NOT NULL DEFAULT 0,
    last_accessed_at TEXT NOT NULL,
    source_agent TEXT NOT NULL DEFAULT 'human',
    source_doc_ids_json TEXT NOT NULL DEFAULT '[]',
    superseded_by TEXT REFERENCES memories(id),
    search_tokens TEXT NOT NULL DEFAULT '',
    vector BLOB,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
INSERT INTO schema_meta (key, value) VALUES ('schema_version', '3');
INSERT INTO memories (
    id, text, kind, space, status, pinned, importance, decay_half_life_days,
    access_count, last_accessed_at, source_agent, source_doc_ids_json,
    search_tokens, created_at, updated_at
) VALUES (
    'mem_v3keep', 'Keep this v3 memory', 'profile', 'general', 'active', 1, 0.9, 365.0,
    0, '2026-01-01T00:00:00.000Z', 'human', '[]',
    'keep v3 memory', '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z'
);
"#
}

fn table_exists(conn: &Connection, name: &str) -> bool {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |row| row.get(0),
        )
        .unwrap();
    count == 1
}

fn column_exists(conn: &Connection, table: &str, column: &str) -> bool {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .unwrap();
    let names: Vec<String> = stmt
        .query_map([], |row| row.get(1))
        .unwrap()
        .map(|row| row.unwrap())
        .collect();
    names.iter().any(|name| name == column)
}

#[test]
fn v3_database_upgrades_idempotently_to_schema_v4() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("kora.sqlite");
    {
        let conn = Connection::open(&db_path).unwrap();
        configure_connection(&conn).unwrap();
        conn.execute_batch(v3_schema_sql()).unwrap();
        assert!(!table_exists(&conn, "raw_events"));
        assert!(!column_exists(&conn, "memories", "trust_tier"));
        let version: String = conn
            .query_row(
                "SELECT value FROM schema_meta WHERE key = 'schema_version'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(version, "3");
    }

    let conn = Connection::open(&db_path).unwrap();
    configure_connection(&conn).unwrap();
    init_schema(&conn).unwrap();
    init_schema(&conn).unwrap();

    assert!(table_exists(&conn, "raw_events"));
    assert!(table_exists(&conn, "ingest_cursors"));
    assert!(table_exists(&conn, "memory_relations"));
    assert!(column_exists(&conn, "memories", "trust_tier"));
    let version: String = conn
        .query_row(
            "SELECT value FROM schema_meta WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, "4");
    let kept: String = conn
        .query_row(
            "SELECT text FROM memories WHERE id = 'mem_v3keep'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kept, "Keep this v3 memory");
    let trust: String = conn
        .query_row(
            "SELECT trust_tier FROM memories WHERE id = 'mem_v3keep'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(trust, "human");
}

#[test]
fn secret_redactor_catches_keys_and_leaves_bare_env_names() {
    let openai = "use sk-abcdefghijklmnopqrstuvwxyz0123 please";
    let github = "token ghp_abcdefghijklmnopqrstuvwxyz12";
    let hf = "hf_abcdefghijklmnopqrstuvwxyz";
    let aws = "AKIAIOSFODNN7EXAMPLE";
    let bearer = "Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.payload.sig";
    let pem = "-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAKj8\n-----END RSA PRIVATE KEY-----";
    let env = "DEEPSEEK_API_KEY=supersecretvalue123";
    let sample = format!("{openai}\n{github}\n{hf}\n{aws}\n{bearer}\n{pem}\n{env}\n");
    let (redacted, count) = redact_secrets(&sample);
    assert!(
        count >= 7,
        "expected every secret family to redact, got {count}: {redacted}"
    );
    assert!(!redacted.contains("sk-abcdefghijklmnopqrstuvwxyz0123"));
    assert!(!redacted.contains("ghp_abcdefghijklmnopqrstuvwxyz12"));
    assert!(!redacted.contains("hf_abcdefghijklmnopqrstuvwxyz"));
    assert!(!redacted.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!redacted.contains("eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9"));
    assert!(!redacted.contains("BEGIN RSA PRIVATE KEY"));
    assert!(!redacted.contains("supersecretvalue123"));
    assert!(redacted.contains("[REDACTED]"));

    let bare = "Set DEEPSEEK_API_KEY and HF_TOKEN in the environment.";
    let (kept, bare_count) = redact_secrets(bare);
    assert_eq!(bare_count, 0);
    assert_eq!(kept, bare);

    let placeholder = "OPENAI_API_KEY=your_openai_key_here\nHF_TOKEN=<paste-token-here>";
    let (kept_placeholder, placeholder_count) = redact_secrets(placeholder);
    assert_eq!(placeholder_count, 0);
    assert_eq!(kept_placeholder, placeholder);
}

fn write_l0_fixtures(root: &Path) -> L0IngestConfig {
    let brain = root.join("brain");
    write_file(
        &brain
            .join("sess-anti-1")
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl"),
        concat!(
            "{\"step_index\":0,\"source\":\"USER\",\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-01T00:00:00Z\",\"content\":\"Plan the vault migration\"}\n",
            "{\"step_index\":1,\"source\":\"SYSTEM\",\"type\":\"SYSTEM\",\"created_at\":\"2026-12-01T00:00:01Z\",\"content\":\"ignore me\"}\n",
            "{\"step_index\":2,\"source\":\"MODEL\",\"type\":\"PLANNER_RESPONSE\",\"created_at\":\"2026-12-01T00:00:02Z\",\"content\":\"\"}\n",
            "{\"step_index\":3,\"source\":\"MODEL\",\"type\":\"GENERIC\",\"created_at\":\"2026-12-01T00:00:03Z\",\"content\":\"Migration uses Schema v4\"}\n",
        ),
    );

    let projects = root.join("projects");
    write_file(
        &projects
            .join("d-workspace-oss-kora")
            .join("agent-transcripts")
            .join("sess-cursor-1")
            .join("sess-cursor-1.jsonl"),
        concat!(
            "{\"role\":\"user\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"Search MAPPO notes\"}]}}\n",
            "{\"role\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"name\":\"kora_find\"}]}}\n",
            "{\"role\":\"assistant\",\"message\":{\"content\":\"Found the MAPPO note\"}}\n",
        ),
    );

    let history = root.join("history.json");
    write_file(
        &history,
        r#"[{"id":"utt-1","created_at":"2026-12-02T00:00:00Z","text":"raw mappo","edited_text":"MAPPO trajectory","duration_ms":1200,"model":"v6"}]"#,
    );
    let records = root.join("records.jsonl");
    write_file(
        &records,
        r#"{"record_id":"rec-1","created_at":"2026-12-02T00:01:00Z","speaker_profile":"lee","domain":"uav","asr_raw":"mapo","user_corrected":"MAPPO","diff_terms":["MAPPO"],"audio_path":"a.wav","duration_sec":1.2}"#,
    );

    L0IngestConfig {
        antigravity_brain_dir: Some(brain),
        cursor_projects_dir: Some(projects),
        whisperflow_history_json: Some(history),
        whisperflow_feedback_jsonl: Some(records),
        ..L0IngestConfig::default()
    }
}

#[test]
fn parsers_and_ingest_l0_are_idempotent() {
    let fixtures = TempDir::new().unwrap();
    let config = write_l0_fixtures(fixtures.path());

    let anti = parse_antigravity_dir(config.antigravity_brain_dir.as_ref().unwrap()).unwrap();
    assert_eq!(anti.len(), 2);
    assert!(anti.iter().any(|event| event.role == "user"));
    assert!(anti.iter().any(|event| event.role == "assistant"));
    assert!(anti.iter().all(|event| event.source == "antigravity"));

    let cursor = parse_cursor_dir(config.cursor_projects_dir.as_ref().unwrap()).unwrap();
    assert_eq!(cursor.len(), 2);
    assert!(cursor.iter().any(|event| event.content.contains("MAPPO")));
    assert!(cursor
        .iter()
        .all(|event| event.space == "d-workspace-oss-kora"));

    let voice = parse_whisperflow_sources(
        config.whisperflow_history_json.as_deref(),
        config.whisperflow_feedback_jsonl.as_deref(),
    )
    .unwrap();
    assert_eq!(voice.len(), 2);
    assert!(voice.iter().any(|event| event.role == "voice"));
    assert!(voice
        .iter()
        .any(|event| event.role == "correction" && event.content.contains("MAPPO")));

    let home = TempDir::new().unwrap();
    let engine = KoraEngine::open(Some(home.path()), Box::new(LocalBilingualEmbedder)).unwrap();
    let first = engine.ingest_l0(&config).unwrap();
    assert_eq!(first.scanned, 6);
    assert_eq!(first.inserted, 6);
    assert_eq!(first.skipped_duplicates, 0);

    let second = engine.ingest_l0(&config).unwrap();
    assert_eq!(second.scanned, 6);
    assert_eq!(second.inserted, 0);
    assert_eq!(second.skipped_duplicates, 6);

    let (total, unconsolidated) = engine.count_raw_events().unwrap();
    assert_eq!(total, 6);
    assert_eq!(unconsolidated, 6);
    let pending = engine.list_unconsolidated_events(10).unwrap();
    assert_eq!(pending.len(), 6);
    let ids: Vec<String> = pending.iter().map(|event| event.id.clone()).collect();
    assert_eq!(engine.mark_events_consolidated(&ids).unwrap(), 6);
    let (_, remaining) = engine.count_raw_events().unwrap();
    assert_eq!(remaining, 0);
}

#[test]
fn compile_briefing_prefix_stays_stable_after_recall() {
    let dir = TempDir::new().unwrap();
    let paths = KoraPaths::resolve(Some(dir.path())).unwrap();
    let conn = open_db(&paths).unwrap();
    let embedder = LocalBilingualEmbedder;
    create_memory(
        &conn,
        &embedder,
        &CreateMemoryInput {
            text: "Pinned profile alpha for prefix stability".to_string(),
            kind: Some("profile".to_string()),
            space: Some("general".to_string()),
            pinned: true,
            ..CreateMemoryInput::default()
        },
    )
    .unwrap();
    create_memory(
        &conn,
        &embedder,
        &CreateMemoryInput {
            text: "Pinned profile beta for prefix stability".to_string(),
            kind: Some("profile".to_string()),
            space: Some("general".to_string()),
            pinned: true,
            ..CreateMemoryInput::default()
        },
    )
    .unwrap();

    let before = compile_briefing(&conn, 500, None).unwrap();
    assert!(!before.prefix_hash.is_empty());
    for _ in 0..3 {
        let hits = recall_memories(
            &conn,
            &embedder,
            "Pinned profile prefix stability",
            None,
            false,
            5,
        )
        .unwrap();
        assert!(!hits.is_empty());
    }
    let after = compile_briefing(&conn, 500, None).unwrap();
    assert_eq!(before.markdown, after.markdown);
    assert_eq!(before.prefix_hash, after.prefix_hash);
    let listed = kora_core::list_memories(&conn, Some("active"), None, false, 10).unwrap();
    assert!(listed.iter().any(|memory| memory.access_count > 0));
}

#[test]
fn memory_relations_insert_dedup_and_filter_by_view() {
    let dir = TempDir::new().unwrap();
    let paths = KoraPaths::resolve(Some(dir.path())).unwrap();
    let conn = open_db(&paths).unwrap();
    let embedder = LocalBilingualEmbedder;
    let src = create_memory(
        &conn,
        &embedder,
        &CreateMemoryInput {
            text: "MAPPO is preferred for UAV control".to_string(),
            kind: Some("preference".to_string()),
            ..CreateMemoryInput::default()
        },
    )
    .unwrap();
    let dst = create_memory(
        &conn,
        &embedder,
        &CreateMemoryInput {
            text: "Trajectory planning uses receding horizon".to_string(),
            kind: Some("conclusion".to_string()),
            ..CreateMemoryInput::default()
        },
    )
    .unwrap();

    let first = add_memory_relation(
        &conn,
        &src.id,
        &dst.id,
        MemoryView::Causal,
        "because_of",
        0.9,
    )
    .unwrap();
    let dup = add_memory_relation(
        &conn,
        &src.id,
        &dst.id,
        MemoryView::Causal,
        "because_of",
        0.4,
    )
    .unwrap();
    assert_eq!(first.created_at, dup.created_at);
    assert!((dup.confidence - 0.9).abs() < 1e-9);

    add_memory_relation(
        &conn,
        &src.id,
        &dst.id,
        MemoryView::Semantic,
        "related",
        1.0,
    )
    .unwrap();
    add_memory_relation(
        &conn,
        &dst.id,
        &src.id,
        MemoryView::Temporal,
        "follows",
        1.0,
    )
    .unwrap();
    add_memory_relation(&conn, &src.id, &dst.id, MemoryView::Entity, "mentions", 1.0).unwrap();

    let all = list_memory_relations(&conn, &src.id, None).unwrap();
    assert_eq!(all.len(), 4);
    let causal = list_memory_relations(&conn, &src.id, Some(MemoryView::Causal)).unwrap();
    assert_eq!(causal.len(), 1);
    assert_eq!(causal[0].relation, "because_of");
    let semantic = list_memory_relations(&conn, &dst.id, Some(MemoryView::Semantic)).unwrap();
    assert_eq!(semantic.len(), 1);

    let (total, _) = count_raw_events(&conn).unwrap();
    assert_eq!(total, 0);
    let _ = list_unconsolidated_events(&conn, 5).unwrap();
    let _ = mark_events_consolidated(&conn, &[]).unwrap();
}

#[test]
#[ignore = "real-machine read-only smoke test against local user agent logs"]
fn real_machine_l0_ingest_smoke() {
    use std::path::PathBuf;
    use std::time::Instant;

    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let local_app = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let cfg = L0IngestConfig {
        antigravity_brain_dir: home
            .as_ref()
            .map(|h| h.join(".gemini").join("antigravity").join("brain")),
        cursor_projects_dir: home.as_ref().map(|h| h.join(".cursor").join("projects")),
        whisperflow_history_json: local_app
            .as_ref()
            .map(|d| d.join("WhisperFlow").join("history.json")),
        whisperflow_feedback_jsonl: Some(PathBuf::from(
            r"D:\hf_cache\personal_feedback\records.jsonl",
        )),
        ..L0IngestConfig::default()
    };

    let tmp = TempDir::new().unwrap();
    let engine = KoraEngine::open(Some(tmp.path()), Box::new(LocalBilingualEmbedder)).unwrap();
    let t0 = Instant::now();
    let first = engine.ingest_l0(&cfg).unwrap();
    let elapsed_ms = t0.elapsed().as_millis();
    let second = engine.ingest_l0(&cfg).unwrap();
    let (total, unconsolidated) = engine.count_raw_events().unwrap();
    println!(
        "REAL_L0_SMOKE elapsed_ms={elapsed_ms} scanned={} inserted={} skipped={} secrets_redacted={} second_inserted={} total={total} unconsolidated={unconsolidated}",
        first.scanned, first.inserted, first.skipped_duplicates, first.secrets_redacted, second.inserted
    );
    assert!(first.scanned > 0);
    assert_eq!(second.inserted, 0);
    assert_eq!(total, unconsolidated);
}

#[test]
fn l0_codex_claude_workbuddy_parsers_redact_and_dedup_across_six_sources() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let openai_secret = "sk-proj-fakekey1234567890abcdef123456";
    let gh_secret = "ghp_1234567890abcdefghijklmnopqrstuvwx";

    // 1. Codex session JSONL (event_msg user/agent + ignored reasoning)
    let codex_dir = root.join(".codex").join("sessions");
    write_file(
        &codex_dir
            .join("2026")
            .join("12")
            .join("27")
            .join("rollout-demo.jsonl"),
        &format!(
            concat!(
                "{{\"type\":\"session_meta\",\"timestamp\":\"2026-12-27T01:00:00Z\",\"payload\":{{\"id\":\"codex-sess-1\"}}}}\n",
                "{{\"type\":\"event_msg\",\"timestamp\":\"2026-12-27T01:00:01Z\",\"payload\":{{\"type\":\"user_message\",\"message\":\"Always run clippy with {openai_secret}\"}}}}\n",
                "{{\"type\":\"response_item\",\"timestamp\":\"2026-12-27T01:00:02Z\",\"payload\":{{\"type\":\"reasoning\",\"summary\":\"secret chain\"}}}}\n",
                "{{\"type\":\"event_msg\",\"timestamp\":\"2026-12-27T01:00:03Z\",\"payload\":{{\"type\":\"agent_message\",\"message\":\"Understood, clippy warnings are denied.\"}}}}\n"
            ),
            openai_secret = openai_secret
        ),
    );

    // 2. Claude Code projects JSONL (user string, assistant text blocks, ignored api-request)
    let claude_dir = root.join(".claude").join("projects");
    write_file(
        &claude_dir.join("kora").join("claude-sess-1.jsonl"),
        &format!(
            concat!(
                "{{\"type\":\"api-request\",\"sessionId\":\"claude-1\",\"timestamp\":\"2026-12-27T02:00:00Z\"}}\n",
                "{{\"type\":\"user\",\"sessionId\":\"claude-1\",\"timestamp\":\"2026-12-27T02:00:01Z\",\"message\":{{\"role\":\"user\",\"content\":\"Prefer SQLite WAL with {gh_secret}\"}}}}\n",
                "{{\"type\":\"assistant\",\"sessionId\":\"claude-1\",\"timestamp\":\"2026-12-27T02:00:02Z\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"thinking\",\"thinking\":\"hidden\"}},{{\"type\":\"text\",\"text\":\"Enabled WAL mode.\"}}]}}}}\n"
            ),
            gh_secret = gh_secret
        ),
    );

    // 3. WorkBuddy projects JSONL (message user/assistant, ignored function_call & tool-results)
    let wb_dir = root.join(".workbuddy").join("projects");
    write_file(
        &wb_dir.join("proj-a").join("wb-sess-1.jsonl"),
        concat!(
            "{\"type\":\"session-meta\",\"sessionId\":\"wb-1\",\"timestamp\":\"2026-12-27T03:00:00Z\"}\n",
            "{\"type\":\"function_call\",\"sessionId\":\"wb-1\",\"timestamp\":\"2026-12-27T03:00:01Z\",\"name\":\"shell\"}\n",
            "{\"type\":\"message\",\"role\":\"user\",\"sessionId\":\"wb-1\",\"timestamp\":\"2026-12-27T03:00:02Z\",\"content\":\"Keep desktop boot under 200ms.\"}\n",
            "{\"type\":\"message\",\"role\":\"assistant\",\"sessionId\":\"wb-1\",\"timestamp\":\"2026-12-27T03:00:03Z\",\"content\":[{\"type\":\"output_text\",\"text\":\"Binding loopback asynchronously.\"}]}\n"
        ),
    );
    write_file(
        &wb_dir
            .join("proj-a")
            .join("tool-results")
            .join("ignored.jsonl"),
        "{\"type\":\"message\",\"role\":\"user\",\"content\":\"must be skipped\"}\n",
    );

    let codex_events = parse_codex_dir(&codex_dir).unwrap();
    assert_eq!(codex_events.len(), 2);
    assert_eq!(codex_events[0].source, "codex");
    assert!(codex_events[0].content.contains("[REDACTED]"));
    assert!(!codex_events[0].content.contains(openai_secret));

    let claude_events = parse_claude_dir(&claude_dir).unwrap();
    assert_eq!(claude_events.len(), 2);
    assert_eq!(claude_events[0].source, "claude_code");
    assert!(claude_events[0].content.contains("[REDACTED]"));
    assert!(!claude_events[0].content.contains(gh_secret));
    assert_eq!(claude_events[1].content, "Enabled WAL mode.");

    let wb_events = parse_workbuddy_dir(&wb_dir).unwrap();
    assert_eq!(wb_events.len(), 2);
    assert_eq!(wb_events[0].source, "workbuddy");
    assert!(wb_events
        .iter()
        .all(|ev| !ev.content.contains("must be skipped")));

    // End-to-end engine ingest + idempotency + 6-source ingest_status
    let vault = TempDir::new().unwrap();
    let engine = KoraEngine::open(Some(vault.path()), Box::new(LocalBilingualEmbedder)).unwrap();
    let cfg = L0IngestConfig {
        codex_sessions_dir: Some(codex_dir),
        claude_projects_dir: Some(claude_dir),
        workbuddy_projects_dir: Some(wb_dir),
        ..L0IngestConfig::default()
    };
    let first = engine.ingest_l0(&cfg).unwrap();
    assert_eq!(first.inserted, 6);
    assert!(first.secrets_redacted >= 2);
    let second = engine.ingest_l0(&cfg).unwrap();
    assert_eq!(second.inserted, 0);

    let conn = open_db(&KoraPaths::from_root(vault.path())).unwrap();
    let status = ingest_status(&conn, &cfg).unwrap();
    assert_eq!(status.sources.len(), 6);
    assert_eq!(status.total_events, 6);
    assert!(status
        .sources
        .iter()
        .any(|s| s.source == "codex" && s.detected && s.event_count == 2));
    assert!(status
        .sources
        .iter()
        .any(|s| s.source == "claude_code" && s.detected && s.event_count == 2));
    assert!(status
        .sources
        .iter()
        .any(|s| s.source == "workbuddy" && s.detected && s.event_count == 2));
}
