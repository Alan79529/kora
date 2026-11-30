use std::fs;
use std::path::Path;

use pkb_engine::knowledge::{IngestKind, Knowledge};
use pkb_engine::paths::Paths;
use tempfile::tempdir;

fn open_knowledge() -> (tempfile::TempDir, Knowledge) {
    let dir = tempdir().expect("temp vault");
    let paths = Paths::project(dir.path());
    paths.ensure_layout().expect("layout");
    let knowledge = Knowledge::open(&paths).expect("open knowledge");
    (dir, knowledge)
}

fn write_md(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).expect("write md");
    path
}

#[test]
fn ingest_two_markdown_files_then_list_and_search() {
    let (dir, knowledge) = open_knowledge();
    let src = dir.path().join("src");
    fs::create_dir_all(&src).expect("src dir");

    let notes = write_md(&src, "meeting.md", "standup notes without the keyword");
    let budget = write_md(&src, "budget.md", "2026 年度 预算 草案");

    knowledge
        .ingest(&notes, IngestKind::Note)
        .expect("ingest notes");
    knowledge
        .ingest(&budget, IngestKind::Note)
        .expect("ingest budget");

    let docs = knowledge.list_documents().expect("list");
    assert_eq!(
        docs.len(),
        2,
        "expected two ingested documents, got {docs:?}"
    );

    let hits = knowledge.search("预算").expect("search");
    assert!(!hits.is_empty(), "search(预算) should hit the budget note");
    assert!(
        hits.iter()
            .any(|hit| hit.path.to_string_lossy().contains("budget")),
        "hit should carry the budget file path, got {hits:?}"
    );
}

#[test]
fn reingest_after_edit_updates_hash_and_search() {
    let (dir, knowledge) = open_knowledge();
    let src = dir.path().join("src");
    fs::create_dir_all(&src).expect("src dir");
    let budget = write_md(&src, "budget.md", "2026 年度 预算 草案");

    let first = knowledge
        .ingest(&budget, IngestKind::Note)
        .expect("first ingest");
    assert!(!first.hash.is_empty());
    assert!(knowledge
        .search("预算")
        .expect("search")
        .iter()
        .any(|hit| hit.path.to_string_lossy().contains("budget")));

    fs::write(&budget, "2026 年度 结算 说明").expect("edit");
    let second = knowledge
        .ingest(&budget, IngestKind::Note)
        .expect("reingest");
    assert_ne!(
        first.hash, second.hash,
        "content hash must change after edit"
    );

    let old = knowledge.search("预算").expect("search old term");
    assert!(
        old.iter()
            .all(|hit| !hit.path.to_string_lossy().contains("budget")),
        "old term should no longer hit budget.md, got {old:?}"
    );
    let next = knowledge.search("结算").expect("search new term");
    assert!(
        next.iter()
            .any(|hit| hit.path.to_string_lossy().contains("budget")),
        "new term should hit budget.md, got {next:?}"
    );
}

#[test]
fn ingest_keeps_two_files_with_identical_content() {
    let (dir, knowledge) = open_knowledge();
    let src = dir.path().join("src");
    fs::create_dir_all(&src).expect("src dir");
    let left = write_md(&src, "left.md", "shared unique token 镜像");
    let right = write_md(&src, "right.md", "shared unique token 镜像");

    knowledge
        .ingest(&left, IngestKind::Note)
        .expect("ingest left");
    knowledge
        .ingest(&right, IngestKind::Note)
        .expect("ingest right");

    let docs = knowledge.list_documents().expect("list");
    assert_eq!(
        docs.len(),
        2,
        "duplicate content must stay two rows: {docs:?}"
    );
    let hits = knowledge.search("镜像").expect("search");
    assert!(
        hits.iter()
            .any(|hit| hit.path.to_string_lossy().contains("left")),
        "left.md should remain searchable, got {hits:?}"
    );
    assert!(
        hits.iter()
            .any(|hit| hit.path.to_string_lossy().contains("right")),
        "right.md should remain searchable, got {hits:?}"
    );
}

#[test]
fn read_rejects_paths_outside_the_vault() {
    let (dir, knowledge) = open_knowledge();
    let src = dir.path().join("src");
    fs::create_dir_all(&src).expect("src dir");
    let note = write_md(&src, "safe.md", "vault only");
    knowledge.ingest(&note, IngestKind::Note).expect("ingest");

    let ok = knowledge.read("notes/safe.md").expect("read vault file");
    assert!(ok.contains("vault only"));

    let escaped = knowledge.read("../src/safe.md");
    assert!(escaped.is_err(), "parent traversal must fail: {escaped:?}");

    let outside = dir.path().join("src").join("safe.md");
    let absolute = knowledge.read(&outside.to_string_lossy());
    assert!(
        absolute.is_err(),
        "absolute path outside vault must fail: {absolute:?}"
    );
}

#[test]
fn non_text_files_are_registered_pending_parse() {
    let (dir, knowledge) = open_knowledge();
    let pdf = dir.path().join("scan.bin");
    fs::write(&pdf, [0u8, 1, 2, 3]).expect("write bin");
    let doc = knowledge
        .ingest(&pdf, IngestKind::Original)
        .expect("ingest binary");
    assert_eq!(doc.status, "pending_parse");
    let docs = knowledge.list_documents().expect("list");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].status, "pending_parse");
}
