use std::fs;
use std::path::Path;
use std::thread;
use std::time::Duration;

use pkb_engine::knowledge::IngestKind;
use pkb_engine::memory::{RememberRequest, Scope};
use pkb_engine::paths::Paths;
use pkb_engine::Engine;

fn open_engine() -> (tempfile::TempDir, Engine) {
    let dir = tempfile::tempdir().expect("temp vault");
    let paths = Paths::project(dir.path());
    let engine = Engine::open(paths).expect("open engine");
    (dir, engine)
}

fn wait_for_distinct_timestamp() {
    thread::sleep(Duration::from_millis(1100));
}

fn write_source(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).expect("write source");
    path
}

#[test]
fn glossary_orders_pinned_then_project_then_global_then_documents() {
    let (dir, engine) = open_engine();

    let pinned = engine
        .remember(RememberRequest {
            scope: Scope::Global,
            text: "PinnedTerm".to_string(),
            source: None,
        })
        .expect("remember pinned");
    engine.set_pin(&pinned.id, true).expect("pin");

    engine
        .remember(RememberRequest {
            scope: Scope::Project,
            text: "ProjectOld".to_string(),
            source: None,
        })
        .expect("remember old project");
    wait_for_distinct_timestamp();
    engine
        .remember(RememberRequest {
            scope: Scope::Project,
            text: "ProjectNew".to_string(),
            source: None,
        })
        .expect("remember new project");
    wait_for_distinct_timestamp();
    engine
        .remember(RememberRequest {
            scope: Scope::Global,
            text: "GlobalNew".to_string(),
            source: None,
        })
        .expect("remember global");

    let note = write_source(dir.path(), "DocStemTerm.md", "DocBodyTerm");
    engine.ingest(&note, IngestKind::Note).expect("ingest note");

    let glossary = engine.domain_glossary(180).expect("glossary");
    assert_eq!(
        glossary.terms,
        vec![
            "PinnedTerm".to_string(),
            "ProjectNew".to_string(),
            "ProjectOld".to_string(),
            "GlobalNew".to_string(),
            "DocStemTerm".to_string(),
            "DocBodyTerm".to_string(),
        ]
    );
    assert!(glossary.prompt.starts_with("术语：PinnedTerm"));
    assert!(glossary.estimated_tokens <= glossary.budget_tokens);
    assert_eq!(glossary.budget_tokens, 180);
}

#[test]
fn glossary_keeps_highest_priority_casing_and_drops_stopwords() {
    let (dir, engine) = open_engine();
    engine
        .remember(RememberRequest {
            scope: Scope::Project,
            text: "the and for with from this that are not you can will has have into use using file note md txt Tantivy".to_string(),
            source: None,
        })
        .expect("remember");
    let note = write_source(dir.path(), "note.md", "tantivy FastAPI");
    engine.ingest(&note, IngestKind::Note).expect("ingest");

    let glossary = engine.domain_glossary(180).expect("glossary");
    assert_eq!(
        glossary.terms,
        vec!["Tantivy".to_string(), "FastAPI".to_string()]
    );
    assert!(!glossary
        .terms
        .iter()
        .any(|term| term.eq_ignore_ascii_case("tantivy") && term != "Tantivy"));
    assert!(!glossary
        .terms
        .iter()
        .any(|term| term.eq_ignore_ascii_case("note") || term.eq_ignore_ascii_case("md")));
}

#[test]
fn glossary_keeps_technical_identifiers_and_skips_hash_junk() {
    let (dir, engine) = open_engine();
    let body = "Whisper-v3-turbo sqlite-vec FastAPI C++ v3.0 dsh-pkb pkb-sidecar";
    let note = write_source(dir.path(), "note.md", body);
    engine.ingest(&note, IngestKind::Note).expect("ingest note");

    let hash_name = format!("{}.md", "ab".repeat(32));
    let hashed = write_source(dir.path(), &hash_name, "KeepBodyTerm");
    engine
        .ingest(&hashed, IngestKind::Original)
        .expect("ingest hashed original");

    let binary = write_source(dir.path(), "VisibleBinary.bin", "not-text");
    fs::write(&binary, [0_u8, 1, 2, 3, 4]).expect("write binary");
    let pending = engine
        .ingest(&binary, IngestKind::Original)
        .expect("ingest binary");
    assert_eq!(pending.status, "pending_parse");

    let glossary = engine.domain_glossary(220).expect("glossary");
    let technical: Vec<String> = glossary
        .terms
        .iter()
        .filter(|term| term.as_str() != "KeepBodyTerm")
        .cloned()
        .collect();
    assert_eq!(
        technical,
        vec![
            "Whisper-v3-turbo".to_string(),
            "sqlite-vec".to_string(),
            "FastAPI".to_string(),
            "C++".to_string(),
            "v3.0".to_string(),
            "dsh-pkb".to_string(),
            "pkb-sidecar".to_string(),
        ]
    );
    assert!(glossary.terms.iter().any(|term| term == "KeepBodyTerm"));
    assert!(!glossary
        .terms
        .iter()
        .any(|term| term.to_ascii_lowercase().contains("ababab")));
    assert!(!glossary.terms.iter().any(|term| term == "VisibleBinary"));
    assert!(glossary.estimated_tokens <= 220);
}

#[test]
fn glossary_stops_when_the_next_term_would_exceed_the_budget() {
    let (_dir, engine) = open_engine();
    engine
        .remember(RememberRequest {
            scope: Scope::Project,
            text: "Alpha".to_string(),
            source: None,
        })
        .expect("alpha");
    engine
        .remember(RememberRequest {
            scope: Scope::Global,
            text: "Beta".to_string(),
            source: None,
        })
        .expect("beta");

    let zero = engine.domain_glossary(0).expect("zero budget");
    assert_eq!(zero.prompt, "");
    assert!(zero.terms.is_empty());
    assert_eq!(zero.estimated_tokens, 0);
    assert_eq!(zero.budget_tokens, 0);

    let too_small = engine.domain_glossary(4).expect("budget 4");
    assert!(too_small.terms.is_empty());
    assert_eq!(too_small.prompt, "");
    assert_eq!(too_small.estimated_tokens, 0);

    let one = engine.domain_glossary(5).expect("budget 5");
    assert_eq!(one.terms, vec!["Alpha".to_string()]);
    assert_eq!(one.prompt, "术语：Alpha");
    assert_eq!(one.estimated_tokens, 5);
    assert!(one.estimated_tokens <= one.budget_tokens);

    let seven = engine.domain_glossary(7).expect("budget 7");
    assert_eq!(seven.terms, vec!["Alpha".to_string()]);
    assert!(seven.estimated_tokens <= 7);

    let both = engine.domain_glossary(8).expect("budget 8");
    assert_eq!(both.terms, vec!["Alpha".to_string(), "Beta".to_string()]);
    assert_eq!(both.prompt, "术语：Alpha, Beta");
    assert_eq!(both.estimated_tokens, 8);
}

#[test]
fn glossary_does_not_skip_ahead_after_an_oversized_term() {
    let (_dir, engine) = open_engine();
    engine
        .remember(RememberRequest {
            scope: Scope::Project,
            text: "Supercalifragilistic".to_string(),
            source: None,
        })
        .expect("long");
    engine
        .remember(RememberRequest {
            scope: Scope::Global,
            text: "Hi".to_string(),
            source: None,
        })
        .expect("short");

    let blocked = engine.domain_glossary(9).expect("budget 9");
    assert!(
        blocked.terms.is_empty(),
        "a too-large first term stops selection"
    );
    assert_eq!(blocked.estimated_tokens, 0);

    let exact = engine.domain_glossary(10).expect("budget 10");
    assert_eq!(exact.terms, vec!["Supercalifragilistic".to_string()]);
    assert_eq!(exact.estimated_tokens, 10);

    let both = engine.domain_glossary(12).expect("budget 12");
    assert_eq!(
        both.terms,
        vec!["Supercalifragilistic".to_string(), "Hi".to_string()]
    );
    assert_eq!(both.estimated_tokens, 12);
    assert!(both.estimated_tokens <= both.budget_tokens);
}

#[test]
fn promote_to_memory_copies_a_vault_note_into_the_digest() {
    let (dir, engine) = open_engine();
    let note = write_source(dir.path(), "safe.md", "vault body mentions Tantivy");
    engine.ingest(&note, IngestKind::Note).expect("ingest");

    let memory = engine
        .promote_to_memory("notes/safe.md", "  remember Tantivy  ", Scope::Project)
        .expect("promote");
    assert_eq!(memory.source, "doc:notes/safe.md");
    assert_eq!(memory.text, "remember Tantivy");
    assert_eq!(memory.scope, Scope::Project);
    assert_eq!(memory.status, "active");

    let digest = engine.memory_digest(400).expect("digest");
    assert!(
        digest.contains("remember Tantivy"),
        "promoted text should appear in the digest: {digest}"
    );

    let listed = engine.list_memory(Some(Scope::Project)).expect("list");
    assert!(listed
        .iter()
        .any(|row| row.id == memory.id && row.source == memory.source));
}

#[test]
fn promote_to_memory_rejects_blank_missing_and_escaping_paths() {
    let (dir, engine) = open_engine();
    let note = write_source(dir.path(), "safe.md", "vault only");
    engine.ingest(&note, IngestKind::Note).expect("ingest");

    let blank = engine.promote_to_memory("notes/safe.md", " \n\t ", Scope::Global);
    assert!(blank.is_err(), "whitespace text must fail: {blank:?}");
    let digest = engine.memory_digest(200).expect("digest");
    assert!(
        digest.is_empty(),
        "rejected promote must not insert memory: {digest}"
    );

    let missing = engine.promote_to_memory("notes/missing.md", "keep me", Scope::Project);
    assert!(missing.is_err(), "missing note must fail: {missing:?}");

    let escaped = engine.promote_to_memory("../secret.md", "keep me", Scope::Project);
    assert!(escaped.is_err(), "parent traversal must fail: {escaped:?}");

    let digest = engine.memory_digest(200).expect("digest after failures");
    assert!(
        !digest.contains("keep me"),
        "failed promotes must not be stored: {digest}"
    );
}
