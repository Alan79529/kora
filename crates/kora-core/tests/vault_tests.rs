use kora_core::{
    create_note, delete_note, get_note, hybrid_search, ingest_file, list_notes, list_spaces,
    open_db, reindex_document, update_note, Connection, KoraEngine, KoraError, KoraPaths,
    LocalBilingualEmbedder, NoteInput, SearchMode, SearchQuery,
};
use tempfile::TempDir;

struct Env {
    conn: Connection,
    paths: KoraPaths,
    _dir: TempDir,
}

fn env() -> Env {
    let dir = TempDir::new().expect("tempdir");
    let paths = KoraPaths::resolve(Some(dir.path())).expect("paths");
    let conn = open_db(&paths).expect("open");
    Env {
        conn,
        paths,
        _dir: dir,
    }
}

fn note(title: &str, body: &str, space: &str) -> NoteInput {
    NoteInput {
        title: title.to_string(),
        body: body.to_string(),
        space: space.to_string(),
        tags: vec!["explicit".to_string()],
        source: "human".to_string(),
    }
}

fn count(conn: &Connection, sql: &str, id: &str) -> i64 {
    conn.query_row(sql, [id], |row| row.get(0)).expect("count")
}

#[test]
fn wal_pragmas_and_schema_version() {
    let env = env();
    let mode: String = env
        .conn
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode.to_lowercase(), "wal");
    let sync: i64 = env
        .conn
        .query_row("PRAGMA synchronous", [], |row| row.get(0))
        .unwrap();
    assert_eq!(sync, 1);
    let timeout: i64 = env
        .conn
        .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
        .unwrap();
    assert_eq!(timeout, 5000);
    let fk: i64 = env
        .conn
        .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
        .unwrap();
    assert_eq!(fk, 1);
    let version: String = env
        .conn
        .query_row(
            "SELECT value FROM schema_meta WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, "3");
    let voice_table: i64 = env
        .conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'note_voice_meta'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(voice_table, 1);
    kora_core::init_schema(&env.conn).unwrap();
    let version_again: String = env
        .conn
        .query_row(
            "SELECT value FROM schema_meta WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version_again, "3");
    assert!(env.paths.notes_dir.is_dir());
    assert!(env.paths.originals_dir.is_dir());
    assert!(env.paths.index_dir.is_dir());
}

#[test]
fn note_crud_updates_hash_chunks_and_deletes_fts() {
    let env = env();
    let embedder = LocalBilingualEmbedder;
    let created = create_note(
        &env.conn,
        &env.paths,
        &embedder,
        &note(
            "Vault Note",
            "alphaoldtoken\n\nSee [[Target Note]] and [[Target|Alias]].\n#uav-mec-rl\n",
            "general",
        ),
    )
    .unwrap();
    let path = env.paths.resolve_child(&created.rel_path).unwrap();
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(raw.starts_with("---\n"));
    assert!(raw.contains(&created.id));
    assert!(raw.contains("alphaoldtoken"));

    let detail = get_note(&env.conn, &env.paths, &created.id).unwrap();
    assert_eq!(detail.body, created_body());
    assert_eq!(
        detail.wikilinks,
        vec!["Target Note".to_string(), "Target".to_string()]
    );
    assert!(detail.meta.tags.iter().any(|tag| tag == "uav-mec-rl"));
    assert!(detail.meta.tags.iter().any(|tag| tag == "explicit"));
    assert!(!detail.meta.tags.iter().any(|tag| tag == "heading"));
    assert_eq!(detail.meta.char_count, detail.body.chars().count() as i64);
    assert!(
        count(
            &env.conn,
            "SELECT COUNT(*) FROM chunks WHERE doc_id = ?1",
            &created.id
        ) >= 1
    );
    assert!(count(
        &env.conn,
        "SELECT COUNT(*) FROM chunk_vectors WHERE chunk_id IN (SELECT id FROM chunks WHERE doc_id = ?1)",
        &created.id
    ) >= 1);

    let spaces = list_spaces(&env.conn).unwrap();
    assert!(spaces
        .iter()
        .any(|space| space.space == "general" && space.note_count == 1));

    let updated = update_note(
        &env.conn,
        &env.paths,
        &embedder,
        &created.id,
        &note("Vault Note", "betanewtoken only\n", "general"),
    )
    .unwrap();
    assert_eq!(updated.created_at, created.created_at);
    assert_ne!(updated.content_hash, created.content_hash);
    assert_ne!(updated.updated_at, created.updated_at);
    let after = get_note(&env.conn, &env.paths, &created.id).unwrap();
    assert_eq!(after.body, "betanewtoken only\n");

    reindex_document(&env.conn, &env.paths, &embedder, &created.id).unwrap();
    let mut fresh = SearchQuery::new("betanewtoken");
    fresh.mode = SearchMode::Bm25;
    let hits = hybrid_search(&env.conn, &embedder, &fresh).unwrap();
    assert!(hits.iter().any(|hit| hit.doc_id == created.id));
    let mut stale = SearchQuery::new("alphaoldtoken");
    stale.mode = SearchMode::Bm25;
    let stale_hits = hybrid_search(&env.conn, &embedder, &stale).unwrap();
    assert!(stale_hits.iter().all(|hit| hit.doc_id != created.id));

    delete_note(&env.conn, &env.paths, &created.id).unwrap();
    assert!(!path.exists());
    match get_note(&env.conn, &env.paths, &created.id) {
        Err(KoraError::NotFound { .. }) => {}
        other => panic!("expected not found, got {other:?}"),
    }
    assert_eq!(
        count(
            &env.conn,
            "SELECT COUNT(*) FROM documents WHERE id = ?1",
            &created.id
        ),
        0
    );
    assert_eq!(
        count(
            &env.conn,
            "SELECT COUNT(*) FROM chunks WHERE doc_id = ?1",
            &created.id
        ),
        0
    );
    assert_eq!(
        count(
            &env.conn,
            "SELECT COUNT(*) FROM chunks_fts WHERE doc_id = ?1",
            &created.id
        ),
        0
    );
    assert!(list_notes(&env.conn, None, 20, 0).unwrap().is_empty());
}

fn created_body() -> String {
    "alphaoldtoken\n\nSee [[Target Note]] and [[Target|Alias]].\n#uav-mec-rl\n".to_string()
}

#[test]
fn ingest_dedup_pdf_and_path_traversal() {
    let env = env();
    let embedder = LocalBilingualEmbedder;
    let src = env._dir.path().join("hybrid.txt");
    std::fs::write(&src, "sqlite-vec hybrid search notes").unwrap();
    let first = ingest_file(&env.conn, &env.paths, &embedder, &src, "general", None).unwrap();
    let second = ingest_file(
        &env.conn,
        &env.paths,
        &embedder,
        &src,
        "general",
        Some("Other title"),
    )
    .unwrap();
    assert_eq!(first.id, second.id);
    assert_eq!(first.content_hash, second.content_hash);
    assert_eq!(first.title, second.title);
    assert_eq!(list_notes(&env.conn, None, 50, 0).unwrap().len(), 1);
    let originals = std::fs::read_dir(&env.paths.originals_dir).unwrap().count();
    assert_eq!(originals, 1);
    let detail = get_note(&env.conn, &env.paths, &first.id).unwrap();
    assert!(detail.body.contains("sqlite-vec"));
    assert_eq!(detail.meta.kind, "file");
    assert_eq!(detail.meta.source, "import");

    let pdf_path = env._dir.path().join("hello.pdf");
    std::fs::write(&pdf_path, minimal_pdf("Hello PDF world")).unwrap();
    let pdf = ingest_file(
        &env.conn,
        &env.paths,
        &embedder,
        &pdf_path,
        "general",
        Some("PDF Note"),
    )
    .unwrap();
    let pdf_body = get_note(&env.conn, &env.paths, &pdf.id).unwrap().body;
    assert!(pdf_body.contains("Hello PDF world"), "{pdf_body}");

    let bin = env._dir.path().join("blob.bin");
    std::fs::write(&bin, b"nope").unwrap();
    assert!(matches!(
        ingest_file(&env.conn, &env.paths, &embedder, &bin, "general", None),
        Err(KoraError::Unsupported { .. })
    ));
    assert!(ingest_file(&env.conn, &env.paths, &embedder, &src, "../evil", None).is_err());
    assert!(KoraPaths::safe_child_path(env._dir.path(), "../secret").is_err());
    assert!(KoraPaths::safe_child_path(env._dir.path(), "notes/../../secret").is_err());
    assert!(KoraPaths::safe_child_path(env._dir.path(), r"C:\Windows").is_err());
    assert!(list_notes(&env.conn, Some("general"), 10, 0).unwrap().len() >= 2);
}

#[test]
fn obsidian_folder_import_skips_hidden_preserves_links_and_is_idempotent() {
    let home = TempDir::new().expect("home");
    let engine =
        KoraEngine::open(Some(home.path()), Box::new(LocalBilingualEmbedder)).expect("engine");
    let vault = TempDir::new().expect("vault");
    write_tree(
        vault.path(),
        &[
            (
                ".obsidian/workspace.md",
                "---\ntags: [hidden]\n---\nshould not import [[Hidden]]\n",
            ),
            (".git/notes.md", "# leaked git note\n"),
            ("node_modules/pkg/readme.md", "dependency note\n"),
            ("target/out.md", "build artifact\n"),
            (
                "uav-mec-rl/flight.md",
                "---\ntitle: Flight Plan\ntags:\n  - mappo\n  - uav\n---\nSee [[Target Note]] and #inline-tag for MAPPO.\n",
            ),
            (
                "uav-mec-rl/deep/inner.md",
                "Nested note with [[Inner Link]] and #nested-tag.\n",
            ),
            ("readme.md", "Root readme with [[Wiki Home]].\n"),
            ("plain.txt", "plain text import\n"),
        ],
    );
    std::fs::create_dir_all(vault.path().join("uav-mec-rl").join("not-a-file.md")).unwrap();

    let missing = engine.import_folder(home.path().join("no-such-vault").as_path(), None, 0);
    match missing {
        Err(KoraError::Invalid { message }) => {
            assert!(message.contains("not a directory"), "{message}");
        }
        other => panic!("expected invalid dir, got {other:?}"),
    }

    let first = engine
        .import_folder(vault.path(), None, 0)
        .expect("first import");
    assert_eq!(first.failed, 0, "{:?}", first.errors);
    assert_eq!(
        first.imported, 4,
        "expected flight, inner, readme, txt; {:?}",
        first.doc_ids
    );
    assert_eq!(first.skipped_unchanged, 0);
    assert_eq!(first.doc_ids.len(), 4);

    let notes = engine.list_notes(None, 50, 0).unwrap();
    let titles: Vec<_> = notes.iter().map(|note| note.title.as_str()).collect();
    assert!(titles.contains(&"Flight Plan"), "{titles:?}");
    assert!(titles.contains(&"inner"), "{titles:?}");
    assert!(titles.contains(&"readme"), "{titles:?}");
    assert!(titles.contains(&"plain"), "{titles:?}");
    assert!(!titles.contains(&"workspace"), "{titles:?}");
    assert!(!titles.contains(&"notes"), "{titles:?}");
    assert!(!titles.contains(&"out"), "{titles:?}");

    let flight = notes
        .iter()
        .find(|note| note.title == "Flight Plan")
        .expect("flight");
    assert_eq!(flight.space, "uav-mec-rl");
    let detail = engine.get_note(&flight.id).unwrap();
    assert!(
        detail.wikilinks.iter().any(|link| link == "Target Note"),
        "{:?}",
        detail.wikilinks
    );
    assert!(detail.body.contains("[[Target Note]]"));
    assert!(detail.meta.tags.iter().any(|tag| tag == "mappo"));
    assert!(detail.meta.tags.iter().any(|tag| tag == "uav"));
    assert!(detail.meta.tags.iter().any(|tag| tag == "inline-tag"));

    let inner = notes
        .iter()
        .find(|note| note.title == "inner")
        .expect("inner");
    assert_eq!(inner.space, "uav-mec-rl");
    let inner_detail = engine.get_note(&inner.id).unwrap();
    assert!(inner_detail
        .wikilinks
        .iter()
        .any(|link| link == "Inner Link"));
    assert!(inner_detail.meta.tags.iter().any(|tag| tag == "nested-tag"));

    let readme = notes
        .iter()
        .find(|note| note.title == "readme")
        .expect("readme");
    assert_eq!(readme.space, "general");

    let second = engine
        .import_folder(vault.path(), None, 0)
        .expect("re-import");
    assert_eq!(second.imported, 0, "{:?}", second.doc_ids);
    assert_eq!(second.skipped_unchanged, 4);
    assert_eq!(second.failed, 0, "{:?}", second.errors);
    assert!(second.doc_ids.is_empty());
    assert_eq!(engine.list_notes(None, 50, 0).unwrap().len(), 4);
}

fn write_tree(root: &std::path::Path, files: &[(&str, &str)]) {
    for (rel, body) in files {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, body).unwrap();
    }
}

fn minimal_pdf(text: &str) -> String {
    let content = format!("BT /F1 12 Tf 100 700 Td ({text}) Tj ET");
    format!(
        "%PDF-1.4\n1 0 obj << /Length {len} >>\nstream\n{content}\nendstream\nendobj\n%%EOF\n",
        len = content.len()
    )
}
