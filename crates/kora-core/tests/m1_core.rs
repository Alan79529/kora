use kora_core::{
    chunk_markdown, CreateMemoryInput, FindScope, KoraEngine, LocalBilingualEmbedder, NoteInput,
    ProposeMemoryInput, SearchMode, SearchQuery, UnifiedFindQuery, UpdateMemoryInput,
    VoiceNoteMetaInput,
};
use tempfile::TempDir;

fn engine() -> (KoraEngine, TempDir) {
    let dir = TempDir::new().expect("tempdir");
    let engine =
        KoraEngine::open(Some(dir.path()), Box::new(LocalBilingualEmbedder)).expect("open");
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
fn voice_meta_roundtrip_on_get_note() {
    let (engine, _tmp) = engine();
    let created = engine
        .create_note(&note(
            "Voice Capture",
            "corrected MAPPO transcript",
            "general",
        ))
        .unwrap();
    let stored = engine
        .set_voice_meta(
            &created.id,
            &VoiceNoteMetaInput {
                asr_raw: "raw mappo transcript".to_string(),
                asr_model: "v6-large-v3-pro".to_string(),
                speaker_profile: "lee".to_string(),
                prompt_used: "MAPPO, MEC".to_string(),
            },
        )
        .unwrap();
    assert_eq!(stored.doc_id, created.id);
    assert!(!stored.feedback_sent);
    let detail = engine.get_note(&created.id).unwrap();
    let meta = detail.voice_meta.expect("voice meta");
    assert_eq!(meta.asr_raw, "raw mappo transcript");
    assert_eq!(meta.asr_model, "v6-large-v3-pro");
    engine.mark_voice_feedback_sent(&created.id).unwrap();
    let marked = engine.get_voice_meta(&created.id).unwrap().unwrap();
    assert!(marked.feedback_sent);
}

#[test]
fn hierarchical_headings_are_indexed_and_searchable() {
    let chunks = chunk_markdown(
        "# Method\n\nintro\n\n## Reward\n\ndense\n\n### Sparse\n\nUNIQUEHEADINGTOKEN penalty\n",
        900,
    );
    assert!(chunks
        .iter()
        .any(|chunk| chunk.heading == "Method > Reward > Sparse"));

    let (engine, dir) = engine();
    let created = engine
        .create_note(&note(
            "Paper Notes",
            "# Method\n\nintro\n\n## Reward\n\nUNIQUEHEADINGTOKEN lives here\n",
            "general",
        ))
        .unwrap();
    let mut query = SearchQuery::new("Reward");
    query.mode = SearchMode::Bm25;
    let hits = engine.search(&query).unwrap();
    assert!(
        hits.iter()
            .any(|hit| hit.doc_id == created.id && hit.heading == "Method > Reward"),
        "{hits:?}"
    );
    let _ = dir;
}

#[test]
fn find_and_append_note_helpers() {
    let (engine, _tmp) = engine();
    engine
        .create_note(&note("Flight Plan", "first paragraph", "general"))
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    let newer = engine
        .create_note(&note("flight plan extra", "other", "general"))
        .unwrap();
    let exact = engine
        .find_note_by_title("FLIGHT PLAN")
        .unwrap()
        .expect("exact");
    assert_eq!(exact.title, "Flight Plan");
    let substring = engine
        .find_note_by_title("plan extra")
        .unwrap()
        .expect("substring");
    assert_eq!(substring.id, newer.id);

    let appended = engine
        .append_to_note(&exact.id, "second paragraph")
        .unwrap();
    assert!(appended.body.contains("first paragraph"));
    assert!(appended.body.contains("second paragraph"));
}

#[test]
fn backlinks_and_wikilink_suggestions_ignore_code_urls_and_existing_links() {
    let (engine, _tmp) = engine();
    let target = engine
        .create_note(&note("MAPPO Planner", "target body", "uav-mec-rl"))
        .unwrap();
    engine
        .create_note(&note(
            "Experiment Log",
            "See [[MAPPO Planner]] for the critic setup. MAPPO appears twice. MAPPO again.",
            "uav-mec-rl",
        ))
        .unwrap();
    engine
        .create_note(&note(
            "Older Mention",
            "Also cites [[MAPPO Planner]].",
            "uav-mec-rl",
        ))
        .unwrap();
    let detail = engine.get_note(&target.id).unwrap();
    assert!(
        detail
            .backlinks
            .iter()
            .any(|link| link.title == "Experiment Log"),
        "{:?}",
        detail.backlinks
    );
    let engine_links = engine.get_backlinks(&target.id).unwrap();
    assert_eq!(engine_links.len(), detail.backlinks.len());

    engine
        .create_note(&note(
            "Reward Design",
            "MAPPO and Multi-UAV notes. MAPPO again. Multi-UAV again.",
            "uav-mec-rl",
        ))
        .unwrap();
    let body = "\
Discuss MAPPO Planner and MAPPO in prose.
`MAPPO` in code.
```
MAPPO inside fence
```
See https://example.com/MAPPO for a URL.
AI should not match main or email.
";
    let suggestions = engine.suggest_wikilinks(None, body, 8).unwrap();
    assert!(
        suggestions
            .iter()
            .any(|item| item.term == "MAPPO Planner" && item.target_doc_id.is_some()),
        "{suggestions:?}"
    );
    let planner = suggestions
        .iter()
        .find(|item| item.term == "MAPPO Planner")
        .expect("planner");
    assert_eq!(
        planner.occurrences, 1,
        "code and URL must not count: {suggestions:?}"
    );
    let already_linked = engine
        .suggest_wikilinks(None, "Already linked [[MAPPO Planner]] in prose.", 8)
        .unwrap();
    assert!(
        already_linked
            .iter()
            .all(|item| item.term != "MAPPO Planner"),
        "{already_linked:?}"
    );
}

#[test]
fn unified_find_and_compile_context_hide_inbox_and_superseded() {
    let (engine, _tmp) = engine();
    engine
        .create_note(&note(
            "UAV Notes",
            "MAPPO trajectory planning for MEC offloading.",
            "uav-mec-rl",
        ))
        .unwrap();
    let active = engine
        .create_memory(&CreateMemoryInput {
            text: "ACTIVE_ONLY prefer MAPPO for UAV planning.".to_string(),
            kind: Some("preference".to_string()),
            space: Some("uav-mec-rl".to_string()),
            pinned: true,
            ..CreateMemoryInput::default()
        })
        .unwrap();
    let inbox = engine
        .propose_memory(&ProposeMemoryInput {
            text: "INBOX_SHOULD_NOT_LEAK secret pasta recipe".to_string(),
            space: Some("uav-mec-rl".to_string()),
            ..ProposeMemoryInput::default()
        })
        .unwrap();
    let old = engine
        .create_memory(&CreateMemoryInput {
            text: "SUPERSEDED_SHOULD_NOT_LEAK old critic policy".to_string(),
            space: Some("uav-mec-rl".to_string()),
            ..CreateMemoryInput::default()
        })
        .unwrap();
    engine
        .supersede_memory(
            &old.id,
            &CreateMemoryInput {
                text: "ACTIVE_ONLY replacement critic policy".to_string(),
                space: Some("uav-mec-rl".to_string()),
                ..CreateMemoryInput::default()
            },
        )
        .unwrap();

    let found = engine
        .unified_find(&UnifiedFindQuery {
            query: Some("MAPPO".to_string()),
            scope: FindScope::All,
            space: Some("uav-mec-rl".to_string()),
            related_to: Some("MAPPO".to_string()),
            limit: 8,
        })
        .unwrap();
    assert!(!found.notes.is_empty(), "{found:?}");
    assert!(found
        .memories
        .iter()
        .all(|hit| hit.memory.status == kora_core::MemoryStatus::Active));
    assert!(found.memories.iter().all(|hit| {
        !hit.memory.text.contains("INBOX_SHOULD_NOT_LEAK")
            && !hit.memory.text.contains("SUPERSEDED_SHOULD_NOT_LEAK")
    }));
    assert!(found
        .memories
        .iter()
        .any(|hit| hit.memory.id == active.id || hit.memory.text.contains("ACTIVE_ONLY")));

    let browse = engine
        .unified_find(&UnifiedFindQuery {
            query: None,
            scope: FindScope::All,
            space: Some("uav-mec-rl".to_string()),
            related_to: Some("missing-entity-xyz".to_string()),
            limit: 8,
        })
        .unwrap();
    assert!(!browse.recent_notes.is_empty());
    assert!(browse.related_entities.is_empty());
    assert!(browse.memories.iter().all(|hit| {
        hit.memory.status == kora_core::MemoryStatus::Active
            && hit.memory.id != inbox.id
            && hit.memory.id != old.id
    }));

    let context = engine
        .compile_context(Some("uav-mec-rl"), Some("MAPPO UAV"), 600)
        .unwrap();
    assert!(context.profile_markdown.contains("ACTIVE_ONLY"));
    assert!(!context.profile_markdown.contains("INBOX_SHOULD_NOT_LEAK"));
    assert!(!context
        .profile_markdown
        .contains("SUPERSEDED_SHOULD_NOT_LEAK"));
    assert!(context.pending_inbox_count >= 1);
    assert!(context.relevant_memories.iter().all(|hit| {
        hit.memory.status == kora_core::MemoryStatus::Active
            && !hit.memory.text.contains("INBOX_SHOULD_NOT_LEAK")
            && !hit.memory.text.contains("SUPERSEDED_SHOULD_NOT_LEAK")
    }));
}

#[test]
fn glossary_context_boosts_active_note_and_emits_hotwords() {
    let (engine, _tmp) = engine();
    engine
        .create_note(&note(
            "Background Corpus",
            "ZXCVBN ZXCVBN ZXCVBN appears often in older notes.",
            "general",
        ))
        .unwrap();
    let active = engine
        .create_note(&NoteInput {
            title: "CTranslate2 Hotwords".to_string(),
            body: "Use CTranslate2 and sqlite-vec with MAPPO for Multi-UAV control.".to_string(),
            space: "uav-mec-rl".to_string(),
            tags: vec!["MAPPO".to_string()],
            source: "human".to_string(),
        })
        .unwrap();
    let glossary = engine
        .export_glossary_for_context(
            Some("uav-mec-rl"),
            Some(&active.id),
            &["GRPO".to_string()],
            80,
        )
        .unwrap();
    assert!(
        glossary
            .terms
            .iter()
            .any(|entry| entry.term.contains("CTranslate2") || entry.term.contains("MAPPO")),
        "{}",
        glossary.prompt
    );
    assert!(
        glossary.hotwords.contains("MAPPO")
            || glossary.hotwords.contains("CTranslate2")
            || glossary.hotwords.contains("sqlite-vec")
            || glossary.hotwords.contains("GRPO"),
        "{}",
        glossary.hotwords
    );
    if !glossary.hotwords.is_empty() {
        assert!(
            glossary.hotwords.split(' ').all(|token| !token.is_empty()),
            "{}",
            glossary.hotwords
        );
    }
    let baseline = engine.export_glossary(Some("uav-mec-rl"), 80).unwrap();
    assert_eq!(baseline.prompt.is_empty(), baseline.terms.is_empty());
}

#[test]
fn update_memory_and_inbox_source_docs() {
    let (engine, _tmp) = engine();
    let source = engine
        .create_note(&note("Source Paper", "MAPPO evidence", "uav-mec-rl"))
        .unwrap();
    let proposed = engine
        .propose_memory(&ProposeMemoryInput {
            text: "Draft conclusion from the source paper.".to_string(),
            space: Some("uav-mec-rl".to_string()),
            source_doc_ids: vec![source.id.clone(), "doc_missing".to_string()],
            ..ProposeMemoryInput::default()
        })
        .unwrap();
    let inbox = engine.list_inbox(Some("uav-mec-rl")).unwrap();
    let item = inbox
        .iter()
        .find(|item| item.memory.id == proposed.id)
        .expect("inbox item");
    assert_eq!(item.source_docs.len(), 1);
    assert_eq!(item.source_docs[0].id, source.id);
    assert_eq!(item.source_docs[0].title, "Source Paper");

    let created = engine
        .create_memory(&CreateMemoryInput {
            text: "Original active memory about MAPPO.".to_string(),
            kind: Some("conclusion".to_string()),
            space: Some("uav-mec-rl".to_string()),
            ..CreateMemoryInput::default()
        })
        .unwrap();
    let updated = engine
        .update_memory(
            &created.id,
            &UpdateMemoryInput {
                text: Some("Updated active memory about GRPO.".to_string()),
                kind: Some("preference".to_string()),
                space: Some("general".to_string()),
                pinned: Some(true),
            },
        )
        .unwrap();
    assert_eq!(updated.text, "Updated active memory about GRPO.");
    assert_eq!(updated.kind, kora_core::MemoryKind::Preference);
    assert_eq!(updated.space, "general");
    assert!(updated.pinned);
}
