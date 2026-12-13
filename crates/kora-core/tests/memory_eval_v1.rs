use std::sync::Mutex;
use std::thread;

use kora_core::{
    estimate_tokens, CreateMemoryInput, KoraEngine, LocalBilingualEmbedder, NoteInput,
    ProposeMemoryInput, SearchMode, SearchQuery,
};
use tempfile::TempDir;

fn engine_at(root: &std::path::Path) -> KoraEngine {
    KoraEngine::open(Some(root), Box::new(LocalBilingualEmbedder)).expect("engine")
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

fn active(text: &str, kind: &str, space: &str, pinned: bool) -> CreateMemoryInput {
    CreateMemoryInput {
        text: text.to_string(),
        kind: Some(kind.to_string()),
        space: Some(space.to_string()),
        pinned,
        ..CreateMemoryInput::default()
    }
}

fn recall(engine: &KoraEngine, mode: SearchMode, cases: &[(&str, &str)]) -> (f64, Vec<String>) {
    let mut hits = 0usize;
    let mut misses = Vec::new();
    for (query, title) in cases {
        let mut request = SearchQuery::new(*query);
        request.limit = 5;
        request.mode = mode;
        let found = engine.search(&request).expect("search");
        if found.iter().any(|hit| hit.title == *title) {
            hits += 1;
        } else {
            let titles: Vec<_> = found.iter().map(|hit| hit.title.clone()).collect();
            misses.push(format!("{query} -> {title}, got {titles:?}"));
        }
    }
    let score = hits as f64 / cases.len() as f64;
    (score, misses)
}

#[test]
fn memory_eval_v1_recall_supersede_and_inbox_budget() {
    let dir = TempDir::new().unwrap();
    let engine = engine_at(dir.path());
    let cases = [
        (
            "agent-pkb",
            "Inbox Triage",
            "Kora inbox triage keeps proposals out of the briefing until approval.",
            "inbox triage briefing",
        ),
        (
            "agent-pkb",
            "Hybrid Retrieval",
            "CJK bigram tokenizer plus sqlite-vec hybrid retrieval for notes.",
            "sqlite-vec hybrid retrieval",
        ),
        (
            "agent-pkb",
            "MCP Bridge",
            "kora-mcp exposes propose_memory over stdio for external agents.",
            "kora-mcp stdio",
        ),
        (
            "agent-pkb",
            "Glossary Prompt",
            "whisper-cs-asr consumes the domain glossary initial prompt.",
            "whisper-cs-asr glossary",
        ),
        (
            "small-model-rl",
            "GRPO Tuning",
            "GRPO 微调提升小模型推理能力，并对比其它算法。",
            "GRPO 微调",
        ),
        (
            "small-model-rl",
            "LoRA Export",
            "LoRA adapters train in BF16 and export through CTranslate2.",
            "LoRA BF16 CTranslate2",
        ),
        (
            "small-model-rl",
            "Preference Opt",
            "DPO preference optimization aligns small language models.",
            "DPO preference optimization",
        ),
        (
            "small-model-rl",
            "Local Server",
            "FastAPI serves embeddings beside a local PyTorch worker.",
            "FastAPI PyTorch",
        ),
        (
            "uav-mec-rl",
            "MAPPO Flight",
            "无人机轨迹优化采用 MAPPO 进行多机协同。",
            "无人机轨迹优化 MAPPO",
        ),
        (
            "uav-mec-rl",
            "TD3 Online",
            "TD3 handles millisecond online control under SINR limits.",
            "TD3 millisecond SINR",
        ),
        (
            "uav-mec-rl",
            "MEC Offload",
            "Multi-UAV assisted MEC task offload at the edge server.",
            "offloading",
        ),
        (
            "uav-mec-rl",
            "POMDP Relay",
            "POMDP formulation for a UAV relay with partial observations.",
            "POMDP partial observations",
        ),
    ];
    for (space, title, body, _) in cases {
        engine.create_note(&note(title, body, space)).unwrap();
    }
    let queries: Vec<(&str, &str)> = cases
        .iter()
        .map(|(_, title, _, query)| (*query, *title))
        .collect();
    let (hybrid_recall, hybrid_misses) = recall(&engine, SearchMode::Hybrid, &queries);
    let (bm25_recall, _) = recall(&engine, SearchMode::Bm25, &queries);
    assert!(
        hybrid_recall >= 0.85,
        "hybrid recall {hybrid_recall} misses {hybrid_misses:?}"
    );
    assert!(
        hybrid_recall + 1e-9 >= bm25_recall,
        "hybrid {hybrid_recall} bm25 {bm25_recall}"
    );

    engine
        .create_memory(&active(
            "Researcher focused on bilingual agent memory and edge intelligence.",
            "profile",
            "agent-pkb",
            true,
        ))
        .unwrap();
    engine
        .create_memory(&active(
            "Prefer GRPO over plain supervised fine-tuning for small models.",
            "preference",
            "small-model-rl",
            false,
        ))
        .unwrap();
    engine
        .create_memory(&active(
            "Agent proposals stay in the inbox until a human approves them.",
            "principle",
            "agent-pkb",
            false,
        ))
        .unwrap();
    let old = engine
        .create_memory(&active(
            "use BCD+SCA for online UAV trajectory",
            "conclusion",
            "uav-mec-rl",
            false,
        ))
        .unwrap();
    engine
        .create_memory(&active(
            "LoRA with BF16 is the local training default.",
            "fact",
            "small-model-rl",
            false,
        ))
        .unwrap();
    engine
        .create_memory(&active(
            "sqlite-vec stores chunk vectors beside the WAL index.",
            "fact",
            "uav-mec-rl",
            false,
        ))
        .unwrap();
    engine
        .propose_memory(&ProposeMemoryInput {
            text: "INBOX_LEAK_SENTINEL replace the local vault with a remote database.".to_string(),
            space: Some("agent-pkb".to_string()),
            ..ProposeMemoryInput::default()
        })
        .unwrap();
    engine
        .supersede_memory(
            &old.id,
            &active(
                "use MAPPO/TD3 for millisecond online UAV trajectory",
                "conclusion",
                "uav-mec-rl",
                false,
            ),
        )
        .unwrap();

    let decision = engine
        .recall_memories("online UAV trajectory", None, false, 10)
        .unwrap();
    assert!(
        decision
            .first()
            .is_some_and(|hit| hit.memory.text.contains("MAPPO/TD3")),
        "{decision:?}"
    );
    assert!(decision
        .iter()
        .all(|hit| !hit.memory.text.contains("BCD+SCA")));
    assert_eq!(
        decision
            .iter()
            .filter(|hit| hit.memory.text.contains("trajectory"))
            .count(),
        1
    );
    let with_old = engine
        .recall_memories("online UAV trajectory", None, true, 10)
        .unwrap();
    assert!(with_old
        .iter()
        .any(|hit| hit.memory.text.contains("BCD+SCA")));

    let briefing = engine.compile_briefing(500, None).unwrap();
    assert!(!briefing.markdown.contains("INBOX_LEAK_SENTINEL"));
    assert!(!briefing.markdown.contains("BCD+SCA"));
    assert!(briefing.markdown.contains("MAPPO/TD3"));
    assert_eq!(briefing.inbox_pending, 1);
    assert!(briefing.token_estimate <= 500);
    assert_eq!(briefing.token_estimate, estimate_tokens(&briefing.markdown));

    let status = engine.status().unwrap();
    assert_eq!(status.active_memory_count, 6);
    assert_eq!(status.inbox_count, 1);
    assert_eq!(status.note_count, 12);
    assert!(status.embedder_model.contains("local-bilingual"));
    assert!(status.entity_count > 0);
    assert!(status
        .spaces
        .iter()
        .any(|space| space.space == "uav-mec-rl"));
}

#[test]
fn two_engines_survive_sixteen_thread_wal_stress() {
    let dir = TempDir::new().unwrap();
    let left = engine_at(dir.path());
    let right = engine_at(dir.path());
    let errors = Mutex::new(Vec::new());
    let spaces = ["agent-pkb", "small-model-rl", "uav-mec-rl"];
    thread::scope(|scope| {
        for thread_id in 0..16 {
            let engine = if thread_id % 2 == 0 { &left } else { &right };
            let errors = &errors;
            scope.spawn(move || {
                for index in 0..20 {
                    let stamp = format!("T{thread_id}N{index:02}");
                    let space = spaces[thread_id % spaces.len()];
                    if let Err(err) = engine.create_note(&note(
                        &format!("stress {thread_id} {index}"),
                        &format!("note {stamp} MAPPO"),
                        space,
                    )) {
                        errors
                            .lock()
                            .expect("errors")
                            .push(format!("create {thread_id}/{index}: {err}"));
                        return;
                    }
                    let mut query = SearchQuery::new(stamp.clone());
                    query.limit = 3;
                    if let Err(err) = engine.search(&query) {
                        errors
                            .lock()
                            .expect("errors")
                            .push(format!("search {thread_id}/{index}: {err}"));
                        return;
                    }
                    if let Err(err) = engine.propose_memory(&ProposeMemoryInput {
                        text: format!("inbox proposal {stamp}"),
                        space: Some(space.to_string()),
                        source_agent: Some("stress".to_string()),
                        ..ProposeMemoryInput::default()
                    }) {
                        errors
                            .lock()
                            .expect("errors")
                            .push(format!("propose {thread_id}/{index}: {err}"));
                        return;
                    }
                    if index % 5 == 0 {
                        if let Err(err) = (|| {
                            engine.create_memory(&active(
                                &format!("active fact {stamp}"),
                                "fact",
                                space,
                                false,
                            ))?;
                            engine.recall_memories(&stamp, Some(space), false, 3)?;
                            engine.graph_snapshot(Some(space), 8)?;
                            engine.compile_briefing(500, Some(space))?;
                            engine.status()?;
                            Ok::<(), kora_core::KoraError>(())
                        })() {
                            errors
                                .lock()
                                .expect("errors")
                                .push(format!("mixed {thread_id}/{index}: {err}"));
                            return;
                        }
                    }
                }
            });
        }
    });
    let failures = errors.lock().expect("errors");
    assert!(failures.is_empty(), "{failures:?}");
    let status = left.status().unwrap();
    assert_eq!(status.note_count, 320);
    assert!(status.inbox_count >= 320);
    assert!(status.active_memory_count >= 64);
}
