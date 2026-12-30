use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use kora_core::{
    export_whisper_correction_pairs, ingest_status, open_db, parse_antigravity_dir,
    parse_claude_dir, parse_codex_dir, parse_cursor_dir, parse_whisperflow_sources,
    parse_workbuddy_dir, KoraEngine, KoraPaths, L0IngestConfig, LocalBilingualEmbedder,
};
use tempfile::TempDir;

const ALLOWED_USERNAMES: &[&str] = &["alice", "bob", "dev", "testuser", "example", "fixture"];
const ALLOWED_EMAIL_DOMAINS: &[&str] = &["example.com", "example.org", "test.local"];

// Explicit allowlist for clearly synthetic secret markers inside committed fixtures.
const ALLOWED_FAKE_SECRETS: &[&str] = &[
    "sk-test-fixture000000000000",
    "ghp_TESTFAKE0000000000000000",
    "hf_TESTFAKE0000000000000000",
    "AKIAIOSFODNN7EXAMPLE",
    "Bearer eyJhbGciOiJub25lIn0.eyJzdWIiOiJ0ZXN0LWZpeHR1cmUtMDAwMCJ9.TESTFAKE0000SIGNATURE",
    "fake_test_secret_0000",
];

// Raw substrings that must never survive redaction in raw_events.content or metadata_json.
const RAW_SECRET_NEEDLES: &[&str] = &[
    "sk-test-fixture000000000000",
    "ghp_TESTFAKE0000000000000000",
    "hf_TESTFAKE0000000000000000",
    "AKIAIOSFODNN7EXAMPLE",
    "eyJhbGciOiJub25lIn0",
    "TESTFAKE0000SIGNATURE",
    "fake_test_secret_0000",
];

fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

fn l0_root() -> PathBuf {
    fixtures_root().join("l0")
}

fn l0_config() -> L0IngestConfig {
    let root = l0_root();
    L0IngestConfig {
        antigravity_brain_dir: Some(root.join("antigravity")),
        cursor_projects_dir: Some(root.join("cursor")),
        codex_sessions_dir: Some(root.join("codex")),
        claude_projects_dir: Some(root.join("claude_code")),
        workbuddy_projects_dir: Some(root.join("workbuddy")),
        whisperflow_history_json: Some(root.join("whisperflow").join("history.json")),
        whisperflow_feedback_jsonl: Some(root.join("whisperflow").join("records.jsonl")),
    }
}

fn assert_no_raw_secrets(text: &str, context: &str) {
    for needle in RAW_SECRET_NEEDLES {
        assert!(
            !text.contains(needle),
            "raw secret needle {needle:?} leaked in {context}: {text}"
        );
    }
}

#[test]
fn l0_replay_antigravity_golden() {
    let events = parse_antigravity_dir(&l0_root().join("antigravity")).unwrap();
    assert_eq!(events.len(), 3);
    assert!(events.iter().all(|e| e.source == "antigravity"));
    assert!(events.iter().all(|e| e.session_id == "sess-anti-01"));
    assert!(events.iter().all(|e| e.space == "general"));

    let roles: Vec<&str> = events.iter().map(|e| e.role.as_str()).collect();
    assert_eq!(roles, vec!["user", "user", "assistant"]);

    let seqs: Vec<i64> = events.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, vec![0, 4, 5]);

    let times: Vec<&str> = events.iter().map(|e| e.event_time.as_str()).collect();
    assert_eq!(
        times,
        vec![
            "2026-12-01T08:00:00Z",
            "2026-12-01T08:00:04Z",
            "2026-12-01T08:00:05Z",
        ]
    );

    let total_redacted: usize = events.iter().map(|e| e.secrets_redacted).sum();
    assert_eq!(total_redacted, 1);
    assert_eq!(events[0].secrets_redacted, 1);
    assert!(events[0].content.contains("[REDACTED]"));
    assert_eq!(events[1].secrets_redacted, 0);
    assert!(events[1].content.contains("请保留中英混排摘要"));
    assert!(events[1].content.contains("OPENAI_API_KEY=your_key_here"));
    assert_eq!(events[2].secrets_redacted, 0);
    assert_eq!(
        events[2].content,
        "已确认：Schema v4 stays offline-first, no secrets stored."
    );

    for event in &events {
        assert_no_raw_secrets(&event.content, "antigravity.content");
        assert_no_raw_secrets(&event.metadata_json, "antigravity.metadata_json");
    }
}

#[test]
fn l0_replay_cursor_golden() {
    let events = parse_cursor_dir(&l0_root().join("cursor")).unwrap();
    assert_eq!(events.len(), 3);
    assert!(events.iter().all(|e| e.source == "cursor"));
    assert!(events.iter().all(|e| e.session_id == "sess-cursor-01"));
    assert!(events.iter().all(|e| e.space == "home-dev-kora"));

    let roles: Vec<&str> = events.iter().map(|e| e.role.as_str()).collect();
    assert_eq!(roles, vec!["user", "assistant", "assistant"]);

    let seqs: Vec<i64> = events.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, vec![1, 4, 5]);

    for event in &events {
        chrono::DateTime::parse_from_rfc3339(&event.event_time)
            .unwrap_or_else(|err| panic!("invalid cursor timestamp {:?}: {err}", event.event_time));
        assert_no_raw_secrets(&event.content, "cursor.content");
        assert_no_raw_secrets(&event.metadata_json, "cursor.metadata_json");
    }

    let total_redacted: usize = events.iter().map(|e| e.secrets_redacted).sum();
    assert_eq!(total_redacted, 1);
    assert_eq!(
        events[0].content,
        "Check /home/dev/kora CI config.\nAvoid leaking [REDACTED] in logs."
    );
    assert!(events[1].content.contains("已检查 CI 配置"));
    assert!(!events[1].content.contains("read_file"));
    assert!(!events[1].content.contains("internal reasoning"));
    assert_eq!(events[2].secrets_redacted, 0);
    assert!(events[2].content.contains("HF_TOKEN=<paste-token>"));
}

#[test]
fn l0_replay_codex_golden() {
    let events = parse_codex_dir(&l0_root().join("codex")).unwrap();
    assert_eq!(events.len(), 4);
    assert!(events.iter().all(|e| e.source == "codex"));
    assert!(events.iter().all(|e| e.space == "general"));

    let sessions: Vec<&str> = events.iter().map(|e| e.session_id.as_str()).collect();
    assert_eq!(
        sessions,
        vec![
            "codex-event-01",
            "codex-event-01",
            "codex-resp-02",
            "codex-resp-02",
        ]
    );

    let roles: Vec<&str> = events.iter().map(|e| e.role.as_str()).collect();
    assert_eq!(roles, vec!["user", "assistant", "user", "assistant"]);

    let times: Vec<&str> = events.iter().map(|e| e.event_time.as_str()).collect();
    assert_eq!(
        times,
        vec![
            "2026-12-01T10:00:01Z",
            "2026-12-01T10:00:05Z",
            "2026-12-02T10:00:01.000Z",
            "2026-12-02T10:00:02.000Z",
        ]
    );

    let total_redacted: usize = events.iter().map(|e| e.secrets_redacted).sum();
    assert_eq!(total_redacted, 2);
    assert_eq!(events[0].secrets_redacted, 1);
    assert_eq!(events[2].secrets_redacted, 1);
    assert!(events[0].content.contains("[REDACTED]"));
    assert!(events[1].content.contains("收到，已在 Windows CI 验证 cargo clippy。"));
    assert!(events[2].content.contains("[REDACTED]"));
    assert_eq!(events[3].content, "已脱敏处理 HuggingFace Token。");

    for event in &events {
        assert!(!event.content.contains("duplicate turn must be skipped"));
        assert!(!event.content.contains("hidden reasoning"));
        assert!(!event.content.contains("function_call"));
        assert!(!event.content.contains("token_count"));
        assert_no_raw_secrets(&event.content, "codex.content");
        assert_no_raw_secrets(&event.metadata_json, "codex.metadata_json");
    }
}

#[test]
fn l0_replay_claude_code_golden() {
    let events = parse_claude_dir(&l0_root().join("claude_code")).unwrap();
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|e| e.source == "claude_code"));
    assert!(events.iter().all(|e| e.session_id == "claude-01"));

    let roles: Vec<&str> = events.iter().map(|e| e.role.as_str()).collect();
    assert_eq!(roles, vec!["user", "assistant"]);

    let seqs: Vec<i64> = events.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, vec![2, 5]);

    let times: Vec<&str> = events.iter().map(|e| e.event_time.as_str()).collect();
    assert_eq!(times, vec!["2026-12-03T09:00:02Z", "2026-12-03T09:00:04Z"]);

    let total_redacted: usize = events.iter().map(|e| e.secrets_redacted).sum();
    assert_eq!(total_redacted, 1);
    assert_eq!(events[0].secrets_redacted, 1);
    assert!(events[0].content.contains("[REDACTED]"));
    assert!(events[1].content.contains("已完成 SQLite WAL 检查"));
    assert!(!events[1].content.contains("hidden chain"));
    assert!(!events[1].content.contains("kora_find"));

    for event in &events {
        assert!(!event.content.contains("must skip subagent"));
        assert_no_raw_secrets(&event.content, "claude_code.content");
        assert_no_raw_secrets(&event.metadata_json, "claude_code.metadata_json");
    }
}

#[test]
fn l0_replay_workbuddy_golden() {
    let events = parse_workbuddy_dir(&l0_root().join("workbuddy")).unwrap();
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|e| e.source == "workbuddy"));
    assert!(events.iter().all(|e| e.session_id == "wb-01"));

    let roles: Vec<&str> = events.iter().map(|e| e.role.as_str()).collect();
    assert_eq!(roles, vec!["user", "assistant"]);

    let seqs: Vec<i64> = events.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, vec![2, 4]);

    let times: Vec<&str> = events.iter().map(|e| e.event_time.as_str()).collect();
    assert_eq!(times, vec!["2026-12-04T11:00:01Z", "2026-12-04T11:00:02Z"]);

    let total_redacted: usize = events.iter().map(|e| e.secrets_redacted).sum();
    assert_eq!(total_redacted, 1);
    assert_eq!(events[0].secrets_redacted, 1);
    assert!(events[0].content.contains("[REDACTED]"));
    assert!(events[1].content.contains("已绑定本地回环端口"));
    assert!(!events[1].content.contains("skip reasoning"));

    for event in &events {
        assert!(!event.content.contains("must skip workbuddy tool-results"));
        assert_no_raw_secrets(&event.content, "workbuddy.content");
        assert_no_raw_secrets(&event.metadata_json, "workbuddy.metadata_json");
    }
}

#[test]
fn l0_replay_whisperflow_golden_and_metadata_redaction() {
    let cfg = l0_config();
    let events = parse_whisperflow_sources(
        cfg.whisperflow_history_json.as_deref(),
        cfg.whisperflow_feedback_jsonl.as_deref(),
    )
    .unwrap();
    assert_eq!(events.len(), 4);
    assert!(events.iter().all(|e| e.source == "whisperflow"));

    let sessions: Vec<&str> = events.iter().map(|e| e.session_id.as_str()).collect();
    assert_eq!(sessions, vec!["utt-01", "utt-02", "rec-01", "rec-02"]);

    let roles: Vec<&str> = events.iter().map(|e| e.role.as_str()).collect();
    assert_eq!(roles, vec!["voice", "voice", "correction", "correction"]);

    let times: Vec<&str> = events.iter().map(|e| e.event_time.as_str()).collect();
    assert_eq!(
        times,
        vec![
            "2026-12-05T07:00:00Z",
            "2026-12-05T07:01:00Z",
            "2026-12-05T08:00:00Z",
            "2026-12-05T08:01:00Z",
        ]
    );

    let total_redacted: usize = events.iter().map(|e| e.secrets_redacted).sum();
    assert_eq!(total_redacted, 2);
    assert_eq!(events[0].secrets_redacted, 1);
    assert!(events[0].content.contains("请用 SQLite WAL 模式"));
    assert!(events[0].content.contains("API_KEY=[REDACTED]"));
    assert_eq!(events[1].content, "Fallback to raw text with 中文识别");
    assert_eq!(events[2].secrets_redacted, 1);
    assert!(events[2].content.contains("API_KEY=[REDACTED]"));
    assert!(events[2].content.contains("MAPPO 轨迹规划"));
    assert!(events[2].metadata_json.contains("API_KEY=[REDACTED]"));
    assert_eq!(events[3].content, "卡拉记忆库 -> Kora 记忆库");

    for event in &events {
        assert_no_raw_secrets(&event.content, "whisperflow.content");
        assert_no_raw_secrets(&event.metadata_json, "whisperflow.metadata_json");
    }
}

#[test]
fn l0_replay_whisperflow_redacts_metadata_only_extra_fields() {
    let dir = TempDir::new().unwrap();
    let records_path = dir.path().join("records.jsonl");
    let secret = format!("{}{}", "sk-metaonly-", "0000111122223333");
    let plain_secret = "plain_metadata_secret_9999";
    let placeholder_secret = "your_placeholder_key";
    let row = serde_json::json!({
        "record_id": "rec-meta-only",
        "created_at": "2026-12-05T09:00:00Z",
        "asr_raw": "hello",
        "user_corrected": "hello world",
        "diff_terms": [secret],
        "extra": {
            "note": format!("leak={secret}"),
            "api_key": plain_secret,
            "backup_token": placeholder_secret
        }
    });
    fs::write(&records_path, format!("{row}\n")).unwrap();

    let events = parse_whisperflow_sources(None, Some(&records_path)).unwrap();
    assert_eq!(events.len(), 1);
    assert!(!events[0].metadata_json.contains(&secret));
    assert!(!events[0].metadata_json.contains(plain_secret));
    assert!(events[0].metadata_json.contains(placeholder_secret));
    assert!(events[0].metadata_json.contains("[REDACTED]"));
}

#[test]
fn l0_replay_engine_end_to_end_redaction_and_idempotency() {
    let vault = TempDir::new().unwrap();
    let engine = KoraEngine::open(Some(vault.path()), Box::new(LocalBilingualEmbedder)).unwrap();
    let cfg = l0_config();

    let first = engine.ingest_l0(&cfg).unwrap();
    assert_eq!(first.scanned, 18);
    assert_eq!(first.inserted, 18);
    assert_eq!(first.skipped_duplicates, 0);
    assert_eq!(first.secrets_redacted, 8);

    let second = engine.ingest_l0(&cfg).unwrap();
    assert_eq!(second.scanned, 18);
    assert_eq!(second.inserted, 0);
    assert_eq!(second.skipped_duplicates, 18);

    let conn = open_db(&KoraPaths::from_root(vault.path())).unwrap();
    let mut stmt = conn
        .prepare("SELECT source, content, metadata_json FROM raw_events ORDER BY source, event_time")
        .unwrap();
    let rows: Vec<(String, String, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows.len(), 18);
    for (source, content, metadata_json) in &rows {
        assert_no_raw_secrets(content, &format!("{source}.content"));
        assert_no_raw_secrets(metadata_json, &format!("{source}.metadata_json"));
    }

    let status = ingest_status(&conn, &cfg).unwrap();
    assert_eq!(status.sources.len(), 6);
    assert!(status.sources.iter().all(|s| s.detected));
    assert_eq!(status.total_events, 18);
    assert_eq!(status.secrets_redacted_total, 8);

    let pairs = export_whisper_correction_pairs(&conn, 10).unwrap();
    assert_eq!(pairs.len(), 2);
    for pair in &pairs {
        assert_no_raw_secrets(&pair.raw_asr, "whisper_pair.raw_asr");
        assert_no_raw_secrets(&pair.corrected, "whisper_pair.corrected");
        for term in &pair.domain_terms {
            assert_no_raw_secrets(term, "whisper_pair.domain_terms");
        }
    }
}

#[test]
fn fixtures_guard_blocks_real_paths_emails_and_unallowlisted_secrets() {
    let root = fixtures_root();
    let mut files = Vec::new();
    collect_files_recursive(&root, &mut files);
    assert!(
        !files.is_empty(),
        "expected fixture files under {}",
        root.display()
    );

    let mut violations = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .display()
            .to_string();
        let Ok(content) = fs::read_to_string(&path) else {
            violations.push(format!("{rel}:1 non-UTF-8 fixture file"));
            continue;
        };
        violations.extend(scan_fixture_violations(&rel, &content));
    }

    assert!(
        violations.is_empty(),
        "fixture sanitization guard failed:\n{}",
        violations.join("\n")
    );
}

#[test]
fn fixtures_guard_self_test_catches_synthetic_leaks() {
    let unallowlisted_sk = format!("{}{}", "sk-", "unallowlisted0123456789abcdef");
    let unallowlisted_gh = format!("{}{}", "ghp_", "UNALLOWLISTED0123456789abcd");
    let unallowlisted_hf = format!("{}{}", "hf_", "UNALLOWLISTED0123456789abcd");
    let unallowlisted_aws = format!("{}{}", "AKIA", "9999999999999999");
    let unallowlisted_jwt = format!(
        "Bearer {}.eyJzdWIiOiJyZWFsIn0.{}",
        "eyJhbGciOiJIUzI1NiJ9", "REAL_SIG_12345"
    );
    let unallowlisted_env = format!("API_KEY={}", "not_allowlisted_secret_999");
    let unallowlisted_json_kv = format!("{{\"api_key\":\"{}\"}}", "plain_json_secret_9999");
    let high_entropy = "aB3dE5fG7hJ9kL1mN2pQ4rS6tU8vW0xY2zA9";

    let must_flag = [
        ("win-path", r"C:\Users\charlie\secrets.txt"),
        ("win-json-path", r#"{"path":"C:\\Users\\charlie\\kora"}"#),
        ("win-slash-path", "C:/Users/charlie/kora"),
        ("mac-path", "/Users/john/project"),
        ("linux-path", "/home/smith/.bashrc"),
        ("email", "owner: john@company.io"),
        ("sk", unallowlisted_sk.as_str()),
        ("ghp", unallowlisted_gh.as_str()),
        ("hf", unallowlisted_hf.as_str()),
        ("aws", unallowlisted_aws.as_str()),
        ("jwt", unallowlisted_jwt.as_str()),
        ("env", unallowlisted_env.as_str()),
        ("json-kv", unallowlisted_json_kv.as_str()),
        ("entropy", high_entropy),
    ];

    for (label, sample) in must_flag {
        let found = scan_fixture_violations(label, sample);
        assert!(
            !found.is_empty(),
            "expected fixture guard to flag {label}: {sample}"
        );
    }

    let safe_sample = format!(
        "C:\\Users\\alice\\kora\n{{\"cwd\":\"C:\\\\Users\\\\testuser\\\\kora\"}}\n\
         /home/dev/kora\n/Users/fixture/app\n\
         alice@example.com bob@example.org dev@test.local\n\
         https://example.com/home/someone\n\
         OPENAI_API_KEY=your_key_here\nHF_TOKEN=<paste-token>\n{}\n",
        ALLOWED_FAKE_SECRETS.join("\n")
    );
    let safe_violations = scan_fixture_violations("safe.txt", &safe_sample);
    assert!(
        safe_violations.is_empty(),
        "expected no violations on safe sample, got:\n{}",
        safe_violations.join("\n")
    );
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("read_dir {}: {err}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_files_recursive(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

fn scan_fixture_violations(rel_path: &str, content: &str) -> Vec<String> {
    let mut violations = Vec::new();
    for (idx, line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let allowed_spans = find_allowlisted_spans(line);

        for user in find_home_path_users(line) {
            if !ALLOWED_USERNAMES.contains(&user.to_ascii_lowercase().as_str()) {
                violations.push(format!("{rel_path}:{line_no} disallowed user path '{user}'"));
            }
        }
        for domain in find_email_domains(line) {
            if !ALLOWED_EMAIL_DOMAINS.contains(&domain.to_ascii_lowercase().as_str()) {
                violations.push(format!(
                    "{rel_path}:{line_no} disallowed email domain '{domain}'"
                ));
            }
        }
        if line.contains("-----BEGIN") && line.contains("PRIVATE KEY-----") {
            violations.push(format!("{rel_path}:{line_no} private key block detected"));
        }
        for token in find_prefixed_tokens(line) {
            if !ALLOWED_FAKE_SECRETS.contains(&token) {
                violations.push(format!(
                    "{rel_path}:{line_no} unallowlisted secret token '{token}'"
                ));
            }
        }
        for jwt in find_bearer_jwts(line) {
            if !ALLOWED_FAKE_SECRETS.contains(&jwt) {
                violations.push(format!(
                    "{rel_path}:{line_no} unallowlisted bearer JWT '{jwt}'"
                ));
            }
        }
        for value in find_secret_env_values(line) {
            if !ALLOWED_FAKE_SECRETS.contains(&value) {
                violations.push(format!(
                    "{rel_path}:{line_no} unallowlisted secret assignment value '{value}'"
                ));
            }
        }
        for (start, end, token) in find_high_entropy_tokens(line) {
            if span_covered_by(&allowed_spans, start, end) {
                continue;
            }
            violations.push(format!(
                "{rel_path}:{line_no} unallowlisted high-entropy token '{token}'"
            ));
        }
    }
    violations
}

fn find_allowlisted_spans(line: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    for secret in ALLOWED_FAKE_SECRETS {
        let mut from = 0;
        while let Some(rel) = line[from..].find(secret) {
            let start = from + rel;
            let end = start + secret.len();
            spans.push((start, end));
            from = end;
        }
    }
    spans
}

fn span_covered_by(spans: &[(usize, usize)], start: usize, end: usize) -> bool {
    spans.iter().any(|(s, e)| *s <= start && end <= *e)
}

fn find_home_path_users(line: &str) -> Vec<String> {
    let bytes = line.as_bytes();
    let mut users = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        // Windows: <drive>:\Users\<name> or JSON-escaped <drive>:\\Users\\<name>
        if bytes[i].is_ascii_alphabetic()
            && i + 1 < bytes.len()
            && bytes[i + 1] == b':'
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            if let Some(after_sep1) = consume_path_sep(bytes, i + 2) {
                if starts_with_ascii_ci(&bytes[after_sep1..], b"Users") {
                    if let Some(name_start) = consume_path_sep(bytes, after_sep1 + 5) {
                        if let Some((user, next)) = read_path_segment(line, name_start) {
                            users.push(user);
                            i = next;
                            continue;
                        }
                    }
                }
            }
        }

        // Unix/macOS: /Users/<name> or /home/<name> (skip URL subpaths like https://host/home/x)
        if bytes[i] == b'/' && (i == 0 || is_unix_path_boundary(bytes[i - 1])) {
            let rest = &bytes[i..];
            let prefix_len = if starts_with_ascii_ci(rest, b"/Users/") {
                Some(7)
            } else if starts_with_ascii_ci(rest, b"/home/") {
                Some(6)
            } else {
                None
            };
            if let Some(len) = prefix_len {
                if let Some((user, next)) = read_path_segment(line, i + len) {
                    users.push(user);
                    i = next;
                    continue;
                }
            }
        }
        i += 1;
    }
    users
}

fn consume_path_sep(bytes: &[u8], idx: usize) -> Option<usize> {
    if idx >= bytes.len() {
        return None;
    }
    match bytes[idx] {
        b'\\' if idx + 1 < bytes.len() && bytes[idx + 1] == b'\\' => Some(idx + 2),
        b'\\' => Some(idx + 1),
        b'/' if idx + 1 < bytes.len() && bytes[idx + 1] == b'/' => Some(idx + 2),
        b'/' => Some(idx + 1),
        _ => None,
    }
}

fn starts_with_ascii_ci(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() >= needle.len()
        && haystack[..needle.len()]
            .iter()
            .zip(needle.iter())
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
}

fn is_unix_path_boundary(prev: u8) -> bool {
    !prev.is_ascii_alphanumeric() && prev != b':' && prev != b'/'
}

fn read_path_segment(line: &str, start: usize) -> Option<(String, usize)> {
    let bytes = line.as_bytes();
    let mut end = start;
    while end < bytes.len() {
        let ch = bytes[end];
        if ch == b'\\'
            || ch == b'/'
            || ch == b'"'
            || ch == b'\''
            || ch == b':'
            || ch == b','
            || ch == b';'
            || ch == b')'
            || ch.is_ascii_whitespace()
            || ch.is_ascii_control()
        {
            break;
        }
        end += 1;
    }
    if end == start {
        None
    } else {
        Some((line[start..end].to_string(), end))
    }
}

fn find_email_domains(line: &str) -> Vec<String> {
    let bytes = line.as_bytes();
    let mut domains = Vec::new();
    for (idx, &ch) in bytes.iter().enumerate() {
        if ch != b'@' {
            continue;
        }
        let mut local_start = idx;
        while local_start > 0 && is_email_local_char(bytes[local_start - 1]) {
            local_start -= 1;
        }
        if local_start == idx {
            continue;
        }
        let mut dom_end = idx + 1;
        while dom_end < bytes.len() && is_email_domain_char(bytes[dom_end]) {
            dom_end += 1;
        }
        let domain = line[idx + 1..dom_end].trim_end_matches('.');
        if is_plausible_domain(domain) {
            domains.push(domain.to_string());
        }
    }
    domains
}

fn is_email_local_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_email_domain_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'.' || b == b'-'
}

fn is_plausible_domain(domain: &str) -> bool {
    if !domain.contains('.') {
        return false;
    }
    let labels: Vec<&str> = domain.split('.').collect();
    if labels.iter().any(|label| label.is_empty()) {
        return false;
    }
    labels
        .last()
        .is_some_and(|tld| tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()))
}

fn find_prefixed_tokens(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if is_token_boundary_before(bytes, i) {
            if bytes[i..].starts_with(b"sk-") {
                let end = take_while(bytes, i + 3, |b| {
                    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
                });
                if end - (i + 3) >= 16 && is_token_boundary_after(bytes, end) {
                    tokens.push(&line[i..end]);
                    i = end;
                    continue;
                }
            }
            if bytes[i..].starts_with(b"hf_") {
                let end = take_while(bytes, i + 3, |b| b.is_ascii_alphanumeric());
                if end - (i + 3) >= 20 && is_token_boundary_after(bytes, end) {
                    tokens.push(&line[i..end]);
                    i = end;
                    continue;
                }
            }
            if i + 4 <= bytes.len()
                && bytes[i] == b'g'
                && bytes[i + 1] == b'h'
                && matches!(bytes[i + 2], b'p' | b'o' | b'u' | b's' | b'r')
                && bytes[i + 3] == b'_'
            {
                let end = take_while(bytes, i + 4, |b| b.is_ascii_alphanumeric());
                if end - (i + 4) >= 20 && is_token_boundary_after(bytes, end) {
                    tokens.push(&line[i..end]);
                    i = end;
                    continue;
                }
            }
            if i + 20 <= bytes.len()
                && bytes[i..].starts_with(b"AKIA")
                && bytes[i + 4..i + 20]
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && is_token_boundary_after(bytes, i + 20)
            {
                tokens.push(&line[i..i + 20]);
                i += 20;
                continue;
            }
        }
        i += 1;
    }
    tokens
}

fn find_bearer_jwts(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let mut jwts = Vec::new();
    let mut i = 0;
    while i + 10 <= bytes.len() {
        if bytes[i..].starts_with(b"Bearer") && is_token_boundary_before(bytes, i) {
            let mut cursor = i + 6;
            let ws_start = cursor;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor > ws_start && bytes[cursor..].starts_with(b"eyJ") {
                let end = take_while(bytes, cursor + 3, |b| {
                    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')
                });
                if end > cursor + 3 {
                    jwts.push(&line[i..end]);
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    jwts
}

fn find_secret_env_values(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let mut values = Vec::new();
    for (sep, &ch) in bytes.iter().enumerate() {
        if ch != b'=' && ch != b':' {
            continue;
        }
        let mut key_end = sep;
        while key_end > 0 && bytes[key_end - 1].is_ascii_whitespace() {
            key_end -= 1;
        }
        if key_end > 0 && matches!(bytes[key_end - 1], b'"' | b'\'') {
            key_end -= 1;
            if key_end > 0 && bytes[key_end - 1] == b'\\' {
                key_end -= 1;
            }
        }
        let mut key_start = key_end;
        while key_start > 0
            && (bytes[key_start - 1].is_ascii_alphanumeric() || bytes[key_start - 1] == b'_')
        {
            key_start -= 1;
        }
        if key_start == key_end {
            continue;
        }
        let key_upper = line[key_start..key_end].to_ascii_uppercase();
        if !(key_upper.contains("API_KEY")
            || key_upper.contains("TOKEN")
            || key_upper.contains("SECRET")
            || key_upper.contains("PASSWORD"))
        {
            continue;
        }
        let mut val_start = sep + 1;
        while val_start < bytes.len() && bytes[val_start].is_ascii_whitespace() {
            val_start += 1;
        }
        if val_start >= bytes.len() {
            continue;
        }
        let quote = match bytes[val_start] {
            b'"' | b'\'' => {
                val_start += 1;
                Some(bytes[val_start - 1])
            }
            _ => None,
        };
        let mut val_end = val_start;
        if let Some(q) = quote {
            while val_end < bytes.len() && bytes[val_end] != q {
                val_end += 1;
            }
        } else {
            while val_end < bytes.len()
                && !bytes[val_end].is_ascii_whitespace()
                && !matches!(bytes[val_end], b',' | b';' | b'"' | b'\'' | b'}' | b']')
            {
                val_end += 1;
            }
        }
        let val = line[val_start..val_end].trim();
        let lower = val.to_ascii_lowercase();
        if val.chars().count() >= 12 && !lower.starts_with("your_") && !val.starts_with('<') {
            values.push(val);
        }
    }
    values
}

fn find_high_entropy_tokens(line: &str) -> Vec<(usize, usize, &str)> {
    let bytes = line.as_bytes();
    let mut hits = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if !is_entropy_char(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && is_entropy_char(bytes[i]) {
            i += 1;
        }
        let end = i;
        let token = &line[start..end];
        if token.len() < 32 || is_uuid_like(token) {
            continue;
        }
        let classes = count_char_classes(token);
        if classes >= 3 && shannon_entropy(token) >= 3.8 {
            hits.push((start, end, token));
        }
    }
    hits
}

fn is_entropy_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'=' | b'_' | b'-')
}

fn is_uuid_like(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() == 36
        && bytes[8] == b'-'
        && bytes[13] == b'-'
        && bytes[18] == b'-'
        && bytes[23] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| matches!(i, 8 | 13 | 18 | 23) || b.is_ascii_hexdigit())
}

fn count_char_classes(token: &str) -> usize {
    let has_lower = token.bytes().any(|b| b.is_ascii_lowercase());
    let has_upper = token.bytes().any(|b| b.is_ascii_uppercase());
    let has_digit = token.bytes().any(|b| b.is_ascii_digit());
    let has_symbol = token
        .bytes()
        .any(|b| matches!(b, b'+' | b'=' | b'_' | b'-'));
    usize::from(has_lower) + usize::from(has_upper) + usize::from(has_digit) + usize::from(has_symbol)
}

fn shannon_entropy(token: &str) -> f64 {
    let mut counts: HashMap<u8, usize> = HashMap::new();
    for b in token.bytes() {
        *counts.entry(b).or_insert(0) += 1;
    }
    let len = token.len() as f64;
    counts.values().fold(0.0, |acc, &count| {
        let p = count as f64 / len;
        acc - p * p.log2()
    })
}

fn is_token_boundary_before(bytes: &[u8], index: usize) -> bool {
    index == 0 || !is_token_continue(bytes[index - 1])
}

fn is_token_boundary_after(bytes: &[u8], index: usize) -> bool {
    index >= bytes.len() || !is_token_continue(bytes[index])
}

fn is_token_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn take_while(bytes: &[u8], mut index: usize, pred: impl Fn(u8) -> bool) -> usize {
    while index < bytes.len() && pred(bytes[index]) {
        index += 1;
    }
    index
}
