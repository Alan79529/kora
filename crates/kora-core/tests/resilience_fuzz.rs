//! Adversarial inputs, FTS5 specials, and Inbox/Superseded zero-leakage stress.

use kora_core::{
    extract_wikilinks, parse_note_markdown, CreateMemoryInput, KoraEngine, KoraError, KoraPaths,
    LocalBilingualEmbedder, NoteInput, ProposeMemoryInput, SearchMode, SearchQuery,
};
use tempfile::TempDir;

const INBOX_LEAK: &str = "INBOXLEAKZXQ";
const SUPERSEDED_LEAK: &str = "SUPERSEDEDZXQ";
const ACTIVE_KEEP: &str = "ACTIVEKEEPZXQ";
const LARGE_TOKEN: &str = "LARGENOTEZXQ7";

fn engine() -> (KoraEngine, TempDir) {
    let dir = TempDir::new().expect("tempdir");
    let engine =
        KoraEngine::open(Some(dir.path()), Box::new(LocalBilingualEmbedder)).expect("engine");
    (engine, dir)
}

fn note(title: &str, body: &str, space: &str) -> NoteInput {
    NoteInput {
        title: title.to_string(),
        body: body.to_string(),
        space: space.to_string(),
        tags: Vec::new(),
        source: "human".to_string(),
    }
}

#[test]
fn malformed_yaml_frontmatter_and_unclosed_wikilinks_do_not_panic() {
    let missing = parse_note_markdown("no frontmatter at all\n[[open");
    assert!(
        matches!(missing, Err(KoraError::Invalid { .. })),
        "{missing:?}"
    );

    let unterminated = parse_note_markdown("---\nid: doc_bad\ntitle: dangling\n");
    assert!(
        matches!(unterminated, Err(KoraError::Invalid { .. })),
        "{unterminated:?}"
    );

    let broken = parse_note_markdown(
        "---\n\
         id: [not, a, scalar\n\
         title: \"unclosed quote\n\
         tags: {broken: yaml, nested: [1\n\
         space: general\n\
         : missing-key\n\
         ---\n\
         Body still parses [[MAPPO]] and [[unclosed\n",
    );
    let (meta, body) = broken.expect("closed but malformed YAML is tolerated");
    assert_eq!(meta.space, "general");
    assert!(body.contains("MAPPO"));
    assert_eq!(extract_wikilinks(&body), vec!["MAPPO".to_string()]);

    let unclosed_only = extract_wikilinks("See [[MAPPO and [[GRPO]] then [[never-closed");
    assert_eq!(unclosed_only, vec!["MAPPO and [[GRPO".to_string()]);
    assert!(extract_wikilinks("[[").is_empty());
    assert!(extract_wikilinks("no links here").is_empty());

    let (engine, _dir) = engine();
    let saved = engine
        .create_note(&note(
            "Unclosed wikilinks",
            "Keep [[GRPO]] and drop [[unclosed",
            "general",
        ))
        .expect("note with unclosed wikilink saves");
    let detail = engine.get_note(&saved.id).expect("read");
    assert_eq!(detail.wikilinks, vec!["GRPO".to_string()]);
}

#[test]
fn empty_titles_path_traversal_corrupt_pdf_and_large_markdown() {
    let (engine, dir) = engine();

    for title in ["", "   ", "\t", " \n ", "\0blank"] {
        let err = engine
            .create_note(&note(title, "body", "general"))
            .expect_err("empty/invalid title");
        assert!(
            matches!(err, KoraError::Invalid { .. }),
            "title {title:?} -> {err:?}"
        );
    }

    let src = dir.path().join("ok.md");
    std::fs::write(&src, "# ok\n").expect("write src");
    assert!(
        matches!(
            engine.ingest_file(&src, "../evil", None),
            Err(KoraError::Invalid { .. })
        ),
        "space traversal must be rejected"
    );
    assert!(
        matches!(
            engine.ingest_file(&src, "notes/../../secret", None),
            Err(KoraError::Invalid { .. })
        ),
        "nested space traversal must be rejected"
    );
    let root = dir.path();
    assert!(matches!(
        KoraPaths::safe_child_path(root, "../secret"),
        Err(KoraError::PathEscape { .. })
    ));
    assert!(matches!(
        KoraPaths::safe_child_path(root, "notes/../../secret"),
        Err(KoraError::PathEscape { .. })
    ));
    assert!(matches!(
        KoraPaths::safe_child_path(root, r"C:\Windows"),
        Err(KoraError::PathEscape { .. })
    ));
    assert!(matches!(
        KoraPaths::safe_child_path(root, r"..\..\Windows\system32"),
        Err(KoraError::PathEscape { .. })
    ));

    let corrupt_pdf = dir.path().join("corrupt.pdf");
    std::fs::write(
        &corrupt_pdf,
        b"%PDF-1.4\n1 0 obj << /Length 9 >>\nstream\n\x00\x01\xff((((\ntruncated",
    )
    .expect("write corrupt pdf");
    let ingested = engine
        .ingest_file(&corrupt_pdf, "general", Some("Corrupt PDF"))
        .expect("corrupt PDF degrades without panic");
    assert_eq!(ingested.kind, "file");
    let _ = engine
        .get_note(&ingested.id)
        .expect("corrupt PDF note readable");

    let garbage_pdf = dir.path().join("garbage.pdf");
    std::fs::write(&garbage_pdf, [0u8, 1, 2, 3, 255, 0, 10]).expect("write garbage");
    engine
        .ingest_file(&garbage_pdf, "general", Some("Garbage PDF"))
        .expect("non-PDF bytes with .pdf extension do not panic");

    let mut large = String::from("LARGE_NOTE_ZXQ7 start\n");
    let pad = "无人机轨迹 MAPPO 🚀 ";
    while large.len() < 200 * 1024 {
        large.push_str(pad);
    }
    large.push_str("\nLARGENOTEZXQ7 end unique tail\n");
    assert!(large.len() >= 200 * 1024);
    let created = engine
        .create_note(&note("200 KB note", &large, "uav-mec-rl"))
        .expect("200 KB markdown note");
    assert!(created.char_count as usize >= large.chars().count());
    let fetched = engine.get_note(&created.id).expect("read large note");
    assert!(fetched.body.contains(LARGE_TOKEN));
    assert!(fetched.body.contains("LARGENOTEZXQ7 end unique tail"));

    let mut query = SearchQuery::new(LARGE_TOKEN);
    query.mode = SearchMode::Bm25;
    query.space = Some("uav-mec-rl".to_string());
    query.limit = 8;
    let hits = engine.search(&query).expect("search large note");
    assert!(
        hits.iter().any(|hit| hit.doc_id == created.id),
        "200 KB note missing from BM25: {hits:?}"
    );
}

#[test]
fn two_hundred_char_cjk_emoji_fts5_special_query_does_not_error() {
    let (engine, _dir) = engine();
    engine
        .create_note(&note(
            "Fuzz Target",
            "多无人机 MEC offloading with MAPPO and C++ kernels.",
            "uav-mec-rl",
        ))
        .expect("seed note");

    let special = r#"C++ (a OR b)* NOT [x]:"'~^"#;
    let mut query = format!("多无人机 轨迹规划 🚀🙂 {special} ");
    while query.chars().count() < 200 {
        query.push_str("微调");
    }
    assert!(query.chars().count() >= 200, "{}", query.chars().count());

    for mode in [SearchMode::Hybrid, SearchMode::Bm25, SearchMode::Vector] {
        let mut request = SearchQuery::new(query.clone());
        request.mode = mode;
        request.limit = 8;
        request.space = Some("uav-mec-rl".to_string());
        engine
            .search(&request)
            .unwrap_or_else(|err| panic!("{mode:?} query must not error: {err}"));
    }
}

#[test]
fn five_hundred_memories_inbox_superseded_zero_leakage() {
    let (engine, _dir) = engine();
    const INBOX_N: usize = 150;
    const ACTIVE_N: usize = 150;
    const SUPERSEDE_N: usize = 100;

    for i in 0..INBOX_N {
        let record = engine
            .propose_memory(&ProposeMemoryInput {
                text: format!("{INBOX_LEAK} pasta recipe {i} must never reach agents"),
                kind: Some("fact".to_string()),
                space: Some("uav-mec-rl".to_string()),
                importance: Some(0.9),
                source_agent: Some("fuzz".to_string()),
                ..ProposeMemoryInput::default()
            })
            .expect("inbox");
        assert_eq!(record.status.as_str(), "inbox");
    }

    for i in 0..ACTIVE_N {
        let pinned = i < 12;
        engine
            .create_memory(&CreateMemoryInput {
                text: format!("{ACTIVE_KEEP} current MAPPO critic {i}"),
                kind: Some(if pinned {
                    "principle".to_string()
                } else {
                    "conclusion".to_string()
                }),
                space: Some("uav-mec-rl".to_string()),
                importance: Some(0.85),
                pinned,
                ..CreateMemoryInput::default()
            })
            .expect("active");
    }

    for i in 0..SUPERSEDE_N {
        let old = engine
            .create_memory(&CreateMemoryInput {
                text: format!("{SUPERSEDED_LEAK} retired critic {i}"),
                kind: Some("conclusion".to_string()),
                space: Some("uav-mec-rl".to_string()),
                importance: Some(0.7),
                ..CreateMemoryInput::default()
            })
            .expect("to supersede");
        engine
            .supersede_memory(
                &old.id,
                &CreateMemoryInput {
                    text: format!("{ACTIVE_KEEP} replacement critic {i}"),
                    kind: Some("conclusion".to_string()),
                    space: Some("uav-mec-rl".to_string()),
                    importance: Some(0.8),
                    ..CreateMemoryInput::default()
                },
            )
            .expect("supersede");
    }

    let total = INBOX_N + ACTIVE_N + SUPERSEDE_N * 2;
    assert_eq!(total, 500);
    let status = engine.status().expect("status");
    assert_eq!(status.inbox_count, INBOX_N as i64);
    assert_eq!(status.active_memory_count, (ACTIVE_N + SUPERSEDE_N) as i64);

    let briefing = engine
        .compile_briefing(500, Some("uav-mec-rl"))
        .expect("briefing");
    assert_eq!(briefing.inbox_pending, INBOX_N);
    assert!(briefing.active_included >= 1, "{briefing:?}");
    assert!(
        briefing.markdown.contains(ACTIVE_KEEP),
        "active memory missing from briefing: {}",
        briefing.markdown
    );
    assert!(
        !briefing.markdown.contains(INBOX_LEAK),
        "inbox leaked into briefing: {}",
        briefing.markdown
    );
    assert!(
        !briefing.markdown.contains(SUPERSEDED_LEAK),
        "superseded leaked into briefing: {}",
        briefing.markdown
    );

    let recalled = engine
        .recall_memories(ACTIVE_KEEP, Some("uav-mec-rl"), false, 20)
        .expect("recall active");
    let recall_blob = serde_json::to_string(&recalled).expect("recall json");
    assert!(
        recall_blob.contains(ACTIVE_KEEP),
        "active memory missing from default recall: {recall_blob}"
    );
    assert!(
        !recall_blob.contains(INBOX_LEAK),
        "inbox leaked into default recall: {recall_blob}"
    );
    assert!(
        !recall_blob.contains(SUPERSEDED_LEAK),
        "superseded leaked into default recall: {recall_blob}"
    );

    for leak_query in [INBOX_LEAK, SUPERSEDED_LEAK] {
        let hits = engine
            .recall_memories(leak_query, Some("uav-mec-rl"), false, 50)
            .expect("recall leak query");
        let blob = serde_json::to_string(&hits).expect("json");
        assert!(
            !blob.contains(leak_query),
            "default recall leaked {leak_query}: {blob}"
        );
        assert!(
            hits.iter()
                .all(|hit| hit.memory.status.as_str() == "active"),
            "non-active row in default recall: {blob}"
        );
    }

    let glossary = engine
        .export_glossary(Some("uav-mec-rl"), 2000)
        .expect("glossary");
    let glossary_blob = format!(
        "{} {}",
        glossary.prompt,
        serde_json::to_string(&glossary.terms).expect("terms json")
    );
    assert!(
        glossary_blob.contains(ACTIVE_KEEP),
        "active term missing from glossary: {glossary_blob}"
    );
    assert!(
        !glossary_blob.contains(INBOX_LEAK),
        "inbox leaked into glossary: {glossary_blob}"
    );
    assert!(
        !glossary_blob.contains(SUPERSEDED_LEAK),
        "superseded leaked into glossary: {glossary_blob}"
    );
}
