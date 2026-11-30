use pkb_engine::memory::{RememberRequest, Scope, Store};
use pkb_engine::paths::Paths;
use tempfile::tempdir;

fn open_store() -> (tempfile::TempDir, Store) {
    let dir = tempdir().expect("temp vault");
    let paths = Paths::project(dir.path());
    paths.ensure_layout().expect("layout");
    let store = Store::open(&paths).expect("open catalog");
    (dir, store)
}

#[test]
fn remember_inserts_global_memory_and_list_reads_it_back() {
    let (_dir, store) = open_store();

    let saved = store
        .remember(RememberRequest {
            scope: Scope::Global,
            text: "prefer rustfmt before commit".to_string(),
            source: None,
        })
        .expect("remember");

    assert!(!saved.id.is_empty());
    assert_eq!(saved.scope, Scope::Global);
    assert!(!saved.pinned);
    assert_eq!(saved.text, "prefer rustfmt before commit");
    assert_eq!(saved.source, "chat");
    assert_eq!(saved.status, "active");

    let listed = store.list_memory(None).expect("list");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, saved.id);
    assert_eq!(listed[0].text, saved.text);
}

#[test]
fn digest_puts_pinned_first_and_stays_within_budget() {
    let (_dir, store) = open_store();

    store
        .remember(RememberRequest {
            scope: Scope::Global,
            text: "unpinned older fact that should sort later".to_string(),
            source: None,
        })
        .expect("remember unpinned");

    let pinned = store
        .remember(RememberRequest {
            scope: Scope::Project,
            text: "PINNED: always read memory before editing files".to_string(),
            source: None,
        })
        .expect("remember to pin");
    store.set_pin(&pinned.id, true).expect("pin");

    let digest = store.memory_digest(80).expect("digest");
    assert!(
        digest.len() <= 80,
        "digest length {} exceeds budget 80: {digest}",
        digest.len()
    );
    let pin_pos = digest
        .find("PINNED:")
        .expect("pinned text should appear in digest");
    let unpinned_pos = digest.find("unpinned older fact");
    if let Some(unpinned_pos) = unpinned_pos {
        assert!(
            pin_pos < unpinned_pos,
            "pinned entry must appear before unpinned: {digest}"
        );
    }
}

#[test]
fn set_pin_makes_that_memory_preferred_in_digest() {
    let (_dir, store) = open_store();

    let first = store
        .remember(RememberRequest {
            scope: Scope::Global,
            text: "alpha preference about tabs".to_string(),
            source: None,
        })
        .expect("remember alpha");
    let second = store
        .remember(RememberRequest {
            scope: Scope::Global,
            text: "beta preference about spaces".to_string(),
            source: None,
        })
        .expect("remember beta");

    store.set_pin(&first.id, true).expect("pin alpha");
    let digest = store.memory_digest(200).expect("digest");
    let alpha = digest.find("alpha preference").expect("alpha in digest");
    let beta = digest.find("beta preference").expect("beta in digest");
    assert!(alpha < beta, "pinned alpha should come first: {digest}");

    store.set_pin(&first.id, false).expect("unpin alpha");
    store.set_pin(&second.id, true).expect("pin beta");
    let digest = store.memory_digest(200).expect("digest");
    let alpha = digest.find("alpha preference").expect("alpha in digest");
    let beta = digest.find("beta preference").expect("beta in digest");
    assert!(
        beta < alpha,
        "newly pinned beta should come first: {digest}"
    );
}

#[test]
fn digest_truncates_and_marks_when_over_budget() {
    let (_dir, store) = open_store();
    store
        .remember(RememberRequest {
            scope: Scope::Global,
            text: "x".repeat(120),
            source: None,
        })
        .expect("remember long");

    let digest = store.memory_digest(40).expect("digest");
    assert!(digest.len() <= 40);
    assert!(
        digest.contains("truncated") || digest.contains("截断"),
        "over-budget digest must mark truncation: {digest}"
    );
}
