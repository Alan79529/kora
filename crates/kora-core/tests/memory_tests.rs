use chrono::{Duration, SecondsFormat, Utc};
use kora_core::{
    approve_inbox_item, compile_briefing, create_memory, default_conflict_threshold,
    effective_strength, find_conflict_candidates, list_inbox, list_memories, open_db,
    propose_memory, recall_memories, reject_inbox_item, set_pin, CreateMemoryInput, Embedder,
    KoraError, KoraPaths, LocalBilingualEmbedder, MemoryKind, MemoryStatus, ProposeMemoryInput,
    DEFAULT_CONFLICT_THRESHOLD, HASH_CONFLICT_THRESHOLD, NEURAL_CONFLICT_THRESHOLD,
};
use tempfile::TempDir;

struct Env {
    conn: kora_core::Connection,
    _dir: TempDir,
}

fn env() -> Env {
    let dir = TempDir::new().expect("tempdir");
    let paths = KoraPaths::resolve(Some(dir.path())).expect("paths");
    let conn = open_db(&paths).expect("open");
    Env { conn, _dir: dir }
}

fn proposal(text: &str, space: &str) -> ProposeMemoryInput {
    ProposeMemoryInput {
        text: text.to_string(),
        space: Some(space.to_string()),
        ..ProposeMemoryInput::default()
    }
}

fn created(text: &str, kind: &str, space: &str, pinned: bool) -> CreateMemoryInput {
    CreateMemoryInput {
        text: text.to_string(),
        kind: Some(kind.to_string()),
        space: Some(space.to_string()),
        importance: Some(0.8),
        pinned,
        ..CreateMemoryInput::default()
    }
}

fn backdate(conn: &kora_core::Connection, id: &str, days_ago: i64, access: i64) {
    let when = (Utc::now() - Duration::days(days_ago)).to_rfc3339_opts(SecondsFormat::Millis, true);
    conn.execute(
        "UPDATE memories SET last_accessed_at = ?1, access_count = ?2 WHERE id = ?3",
        (when.as_str(), access, id),
    )
    .expect("backdate");
}

#[test]
fn effective_strength_matches_ebbinghaus_formula() {
    let pinned = effective_strength(0.2, 1.0, 0, 10_000.0, true);
    assert!((pinned - 1.0).abs() < 1e-12);

    let fresh = effective_strength(0.8, 90.0, 0, 0.0, false);
    assert!((fresh - 0.8).abs() < 1e-12);

    let aged = effective_strength(0.8, 90.0, 0, 90.0, false);
    assert!((aged - 0.4).abs() < 1e-12);

    let reinforced = effective_strength(0.8, 90.0, 1, 90.0, false);
    let expected = 0.4 * (1.0 + 0.15 * 2.0_f64.ln());
    assert!((reinforced - expected).abs() < 1e-12);
    assert!(reinforced > aged);

    let future = effective_strength(0.8, 90.0, 0, -5.0, false);
    assert!((future - 0.8).abs() < 1e-12);

    let guarded = effective_strength(0.8, 0.0, 0, 2.0, false);
    assert!((guarded - 0.2).abs() < 1e-12);

    let floor = effective_strength(0.1, 90.0, 0, 10_000.0, false);
    assert!((floor - 0.05).abs() < 1e-12);

    let ceiling = effective_strength(1.0, 90.0, 100, 0.0, false);
    assert!((ceiling - 1.0).abs() < 1e-12);
}

#[test]
fn inbox_approval_supersede_recall_decay_and_budget() {
    let env = env();
    let embedder = LocalBilingualEmbedder;

    let profile = create_memory(
        &env.conn,
        &embedder,
        &created(
            "Pinned profile stays at full strength",
            "profile",
            "agent-pkb",
            true,
        ),
    )
    .unwrap();
    assert_eq!(profile.kind, MemoryKind::Profile);
    assert_eq!(profile.status, MemoryStatus::Active);
    assert!((profile.decay_half_life_days - 365.0).abs() < 1e-9);
    assert!((profile.effective_strength - 1.0).abs() < 1e-12);

    let fresh = create_memory(
        &env.conn,
        &embedder,
        &created(
            "FRESH_MEMORY about archival indexing",
            "conclusion",
            "agent-pkb",
            false,
        ),
    )
    .unwrap();
    assert!((fresh.decay_half_life_days - 90.0).abs() < 1e-9);
    let untouched = create_memory(
        &env.conn,
        &embedder,
        &created(
            "OLD_UNTOUCHED_MEMORY about archival indexing",
            "conclusion",
            "agent-pkb",
            false,
        ),
    )
    .unwrap();
    let reinforced = create_memory(
        &env.conn,
        &embedder,
        &created(
            "REINFORCED_MEMORY about archival indexing",
            "fact",
            "agent-pkb",
            false,
        ),
    )
    .unwrap();
    backdate(&env.conn, &untouched.id, 30, 0);
    backdate(&env.conn, &reinforced.id, 30, 10);
    let listed = list_memories(&env.conn, Some("active"), None, false, 20).unwrap();
    let strength = |id: &str| {
        listed
            .iter()
            .find(|item| item.id == id)
            .unwrap()
            .effective_strength
    };
    assert!(strength(&fresh.id) > strength(&untouched.id));
    assert!(strength(&reinforced.id) > strength(&untouched.id));
    assert!((strength(&profile.id) - 1.0).abs() < 1e-12);

    let old = create_memory(
        &env.conn,
        &embedder,
        &created(
            "OLD_DECISION_SHOULD_HIDE use BCD+SCA for online UAV trajectory",
            "conclusion",
            "uav-mec-rl",
            true,
        ),
    )
    .unwrap();
    let pending = propose_memory(
        &env.conn,
        &embedder,
        &proposal(
            "INBOX_SHOULD_NOT_APPEAR until a human reviews it",
            "uav-mec-rl",
        ),
    )
    .unwrap();
    assert_eq!(pending.status, MemoryStatus::Inbox);
    assert!(!pending.pinned);
    assert_eq!(pending.source_agent, "agent");
    let inbox = propose_memory(
        &env.conn,
        &embedder,
        &proposal(
            "use MAPPO/TD3 for the new online UAV trajectory decision",
            "uav-mec-rl",
        ),
    )
    .unwrap();

    let before = compile_briefing(&env.conn, 500, None).unwrap();
    assert!(!before.markdown.contains("INBOX_SHOULD_NOT_APPEAR"));
    assert!(before.markdown.contains("BCD+SCA"));
    assert_eq!(before.inbox_pending, 2);
    assert!(before.token_estimate <= 500);

    let approved = approve_inbox_item(
        &env.conn,
        &embedder,
        &inbox.id,
        None,
        None,
        Some("conclusion"),
        Some(false),
        Some(&old.id),
    )
    .unwrap();
    assert_eq!(approved.status, MemoryStatus::Active);
    let old_after = list_memories(&env.conn, Some("superseded"), None, true, 10)
        .unwrap()
        .into_iter()
        .find(|item| item.id == old.id)
        .expect("superseded row");
    assert_eq!(old_after.status, MemoryStatus::Superseded);
    assert_eq!(
        old_after.superseded_by.as_deref(),
        Some(approved.id.as_str())
    );
    assert!(!old_after.pinned);

    let briefing = compile_briefing(&env.conn, 500, None).unwrap();
    assert!(briefing.markdown.contains("MAPPO/TD3"));
    assert!(briefing.markdown.contains("Pinned profile"));
    assert!(!briefing.markdown.contains("INBOX_SHOULD_NOT_APPEAR"));
    assert!(!briefing.markdown.contains("BCD+SCA"));
    assert!(!briefing.markdown.contains("OLD_DECISION_SHOULD_HIDE"));
    assert_eq!(briefing.inbox_pending, 1);
    assert!(briefing.token_estimate <= 500);
    assert!(briefing.pinned_count >= 1);
    assert!(briefing.markdown.contains("## Core Profile & Preferences"));
    assert!(briefing
        .markdown
        .contains("## Active Principles & Conclusions"));

    let hidden = recall_memories(
        &env.conn,
        &embedder,
        "online UAV trajectory",
        None,
        false,
        10,
    )
    .unwrap();
    assert!(hidden
        .iter()
        .any(|hit| hit.memory.text.contains("MAPPO/TD3")));
    assert!(hidden
        .iter()
        .all(|hit| !hit.memory.text.contains("BCD+SCA")));
    assert_eq!(
        hidden
            .iter()
            .filter(|hit| hit.memory.text.contains("trajectory"))
            .count(),
        1
    );
    let visible = recall_memories(
        &env.conn,
        &embedder,
        "online UAV trajectory",
        None,
        true,
        10,
    )
    .unwrap();
    assert!(visible
        .iter()
        .any(|hit| hit.memory.text.contains("BCD+SCA")));
    assert!(visible
        .iter()
        .any(|hit| hit.memory.text.contains("MAPPO/TD3")));

    let reinforced_hits = recall_memories(
        &env.conn,
        &embedder,
        "REINFORCED_MEMORY archival",
        None,
        false,
        5,
    )
    .unwrap();
    let reinforced_hit = reinforced_hits
        .iter()
        .find(|hit| hit.memory.id == reinforced.id)
        .expect("reinforced hit");
    assert!(reinforced_hit.memory.access_count >= 11);

    for index in 0..4 {
        let mut input = created(
            &format!("LONG_MEMORY_{index} {}", "token ".repeat(40)),
            "conclusion",
            "agent-pkb",
            false,
        );
        input.importance = Some(0.2);
        create_memory(&env.conn, &embedder, &input).unwrap();
    }
    let active_total = list_memories(&env.conn, Some("active"), None, false, 50)
        .unwrap()
        .len();
    let tight = compile_briefing(&env.conn, 40, None).unwrap();
    assert!(tight.token_estimate <= 40);
    assert!(tight.active_included >= 1);
    assert!(tight.active_included < active_total);
    assert!(!tight.markdown.contains("INBOX_SHOULD_NOT_APPEAR"));
    assert!(!tight.markdown.contains("BCD+SCA"));
}

#[test]
fn reject_pin_and_conflict_candidates() {
    let env = env();
    let embedder = LocalBilingualEmbedder;
    let active = create_memory(
        &env.conn,
        &embedder,
        &created(
            "MAPPO controls UAV trajectory planning",
            "conclusion",
            "uav-mec-rl",
            false,
        ),
    )
    .unwrap();
    let pinned = set_pin(&env.conn, &active.id, true).unwrap();
    assert!(pinned.pinned);
    assert!((pinned.effective_strength - 1.0).abs() < 1e-12);
    let unpinned = set_pin(&env.conn, &active.id, false).unwrap();
    assert!(!unpinned.pinned);

    let inbox = propose_memory(
        &env.conn,
        &embedder,
        &proposal("MAPPO controls UAV trajectory planning", "uav-mec-rl"),
    )
    .unwrap();
    let conflicts = find_conflict_candidates(
        &env.conn,
        &embedder,
        "MAPPO controls UAV trajectory planning",
        Some("uav-mec-rl"),
        DEFAULT_CONFLICT_THRESHOLD,
        5,
    )
    .unwrap();
    assert!(conflicts
        .iter()
        .any(|item| { item.memory.id == active.id && item.similarity > 0.9 }));
    let inbox_rows = list_inbox(&env.conn, &embedder, Some("uav-mec-rl")).unwrap();
    assert_eq!(inbox_rows.len(), 1);
    assert!(inbox_rows[0]
        .conflict_candidates
        .iter()
        .any(|item| item.similarity > 0.9));

    let active_again = propose_memory(
        &env.conn,
        &embedder,
        &proposal("already active text", "general"),
    )
    .unwrap();
    let _ = create_memory(
        &env.conn,
        &embedder,
        &created("already active text", "fact", "general", false),
    )
    .unwrap();
    let rejected_error = approve_inbox_item(
        &env.conn, &embedder, &active.id, None, None, None, None, None,
    );
    assert!(matches!(rejected_error, Err(KoraError::Invalid { .. })));

    reject_inbox_item(&env.conn, &inbox.id).unwrap();
    reject_inbox_item(&env.conn, &active_again.id).unwrap();
    assert!(list_inbox(&env.conn, &embedder, None).unwrap().is_empty());
    let missing = reject_inbox_item(&env.conn, "mem_missing");
    assert!(matches!(missing, Err(KoraError::NotFound { .. })));
}

struct NeuralStub;

impl Embedder for NeuralStub {
    fn model_name(&self) -> &str {
        "neural-stub"
    }

    fn dim(&self) -> usize {
        LocalBilingualEmbedder::DIM
    }

    fn embed(&self, text: &str) -> Vec<f32> {
        LocalBilingualEmbedder.embed(text)
    }

    fn is_neural(&self) -> bool {
        true
    }
}

#[test]
fn default_conflict_threshold_depends_on_embedder() {
    assert!(
        (default_conflict_threshold(&LocalBilingualEmbedder) - HASH_CONFLICT_THRESHOLD).abs()
            < 1e-6
    );
    assert!((default_conflict_threshold(&NeuralStub) - NEURAL_CONFLICT_THRESHOLD).abs() < 1e-6);
    assert!((HASH_CONFLICT_THRESHOLD - 0.55).abs() < 1e-6);
    assert!((NEURAL_CONFLICT_THRESHOLD - 0.78).abs() < 1e-6);
}

#[test]
fn list_inbox_does_not_flag_cross_space_similar_memories() {
    let env = env();
    let embedder = LocalBilingualEmbedder;
    let text = "I prefer MAPPO for multi-UAV trajectory planning in MEC scenes.";
    create_memory(
        &env.conn,
        &embedder,
        &created(text, "preference", "general", false),
    )
    .unwrap();
    propose_memory(&env.conn, &embedder, &proposal(text, "uav-mec-rl")).unwrap();

    let inbox = list_inbox(&env.conn, &embedder, None).unwrap();
    assert_eq!(inbox.len(), 1);
    assert!(
        inbox[0].conflict_candidates.is_empty(),
        "cross-space identical text must not be a conflict: {:?}",
        inbox[0].conflict_candidates
    );

    create_memory(
        &env.conn,
        &embedder,
        &created(text, "preference", "uav-mec-rl", false),
    )
    .unwrap();
    let same_space = list_inbox(&env.conn, &embedder, None).unwrap();
    assert!(
        same_space[0]
            .conflict_candidates
            .iter()
            .any(|item| item.memory.space == "uav-mec-rl" && item.similarity > 0.9),
        "same-space identical text must still be a conflict"
    );
}
