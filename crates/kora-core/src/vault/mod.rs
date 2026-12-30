mod chunking;
mod import;
mod markdown;
mod pdf;

use std::path::{Path, PathBuf};

use chrono::SecondsFormat;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::db::with_immediate_tx;
use crate::embedder::Embedder;
use crate::tokenizer::is_cjk_han;
use crate::{KoraError, KoraPaths, KoraResult};

use chunking::{apply_chunk_plan, plan_chunks};
use markdown::merge_tags;
use pdf::extract_pdf_text;

pub use chunking::{chunk_markdown, ChunkDraft, DEFAULT_CHUNK_CHARS};
pub use import::{import_folder, FolderImportReport, DEFAULT_IMPORT_MAX_FILES};
pub use markdown::{
    extract_inline_tags, extract_wikilinks, parse_note_markdown, render_note_markdown,
    NoteFrontMatter,
};

pub(crate) use chunking::ChunkPlan;
pub(crate) use import::{
    collect_import_files, commit_prepared_import, hash_exists_in_space, hash_import_file,
    prepare_import_offline, space_for_import,
};

/// Fields accepted when creating or replacing a note.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NoteInput {
    pub title: String,
    pub body: String,
    pub space: String,
    pub tags: Vec<String>,
    pub source: String,
}

/// Stored note metadata.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NoteRecord {
    pub id: String,
    pub title: String,
    pub space: String,
    pub kind: String,
    pub rel_path: String,
    pub tags: Vec<String>,
    pub source: String,
    pub content_hash: String,
    pub char_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

/// Note metadata plus the verbatim Markdown body.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NoteDetail {
    pub meta: NoteRecord,
    pub body: String,
    pub wikilinks: Vec<String>,
    #[serde(default)]
    pub backlinks: Vec<crate::graph::BacklinkRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_meta: Option<VoiceNoteMeta>,
}

/// ASR provenance stored alongside a voice-captured note.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VoiceNoteMeta {
    pub doc_id: String,
    pub asr_raw: String,
    pub asr_model: String,
    pub speaker_profile: String,
    pub prompt_used: String,
    pub feedback_sent: bool,
    pub created_at: String,
}

/// Fields accepted when writing [`VoiceNoteMeta`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
pub struct VoiceNoteMetaInput {
    pub asr_raw: String,
    pub asr_model: String,
    pub speaker_profile: String,
    pub prompt_used: String,
}

/// Note counts grouped by space.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SpaceSummary {
    pub space: String,
    pub note_count: i64,
}

pub fn create_note(
    conn: &Connection,
    paths: &KoraPaths,
    embedder: &dyn Embedder,
    input: &NoteInput,
) -> KoraResult<NoteRecord> {
    for _ in 0..4 {
        let prepared = prepare_create_note(paths, embedder, input)?;
        match commit_prepared_insert(conn, &prepared) {
            Ok(()) => return Ok(prepared.record),
            Err(err) if err.is_constraint() => {
                restore_prepared_file(&prepared);
                continue;
            }
            Err(err) => {
                restore_prepared_file(&prepared);
                return Err(err);
            }
        }
    }
    Err(KoraError::invalid("could not allocate a note id"))
}

pub fn update_note(
    conn: &Connection,
    paths: &KoraPaths,
    embedder: &dyn Embedder,
    id: &str,
    input: &NoteInput,
) -> KoraResult<NoteRecord> {
    let existing =
        fetch_record(conn, id)?.ok_or_else(|| KoraError::NotFound { id: id.to_string() })?;
    let prepared = prepare_update_note(paths, embedder, &existing, input)?;
    match commit_prepared_update(conn, &prepared) {
        Ok(()) => Ok(prepared.record),
        Err(err) => {
            restore_prepared_file(&prepared);
            Err(err)
        }
    }
}

pub fn get_note(conn: &Connection, paths: &KoraPaths, id: &str) -> KoraResult<NoteDetail> {
    let meta = fetch_record(conn, id)?.ok_or_else(|| KoraError::NotFound { id: id.to_string() })?;
    let mut detail = load_note_detail(paths, meta)?;
    enrich_note_detail(conn, &mut detail)?;
    Ok(detail)
}

/// Case-insensitive exact title match first, then a unique or best substring match.
pub fn find_note_by_title(conn: &Connection, title: &str) -> KoraResult<Option<NoteRecord>> {
    let needle = title.trim();
    if needle.is_empty() {
        return Ok(None);
    }
    let mut exact = conn.prepare(
        "SELECT id, title, space, kind, rel_path, tags_json, source, content_hash,
                char_count, created_at, updated_at
         FROM documents
         WHERE LOWER(title) = LOWER(?1)
         ORDER BY updated_at DESC, id ASC
         LIMIT 1",
    )?;
    let mut exact_rows = exact.query(params![needle])?;
    if let Some(row) = exact_rows.next()? {
        return Ok(Some(map_record(row)?));
    }
    let pattern = format!("%{}%", escape_like(&needle.to_lowercase()));
    let mut stmt = conn.prepare(
        "SELECT id, title, space, kind, rel_path, tags_json, source, content_hash,
                char_count, created_at, updated_at
         FROM documents
         WHERE LOWER(title) LIKE ?1 ESCAPE '\\'
         ORDER BY updated_at DESC, id ASC",
    )?;
    let rows = stmt.query_map(params![pattern], map_record)?;
    let matches = rows.collect::<Result<Vec<_>, _>>()?;
    Ok(best_title_match(needle, matches))
}

/// Append Markdown to an existing note and return the updated detail.
pub fn append_to_note(
    conn: &Connection,
    paths: &KoraPaths,
    embedder: &dyn Embedder,
    doc_id: &str,
    addition: &str,
) -> KoraResult<NoteDetail> {
    let existing = get_note(conn, paths, doc_id)?;
    let addition = addition.trim();
    if addition.is_empty() {
        return Err(KoraError::invalid("append text is empty"));
    }
    let body = if existing.body.trim().is_empty() {
        addition.to_string()
    } else {
        format!("{}\n\n{addition}", existing.body.trim_end())
    };
    update_note(
        conn,
        paths,
        embedder,
        doc_id,
        &NoteInput {
            title: existing.meta.title,
            body,
            space: existing.meta.space,
            tags: existing.meta.tags,
            source: existing.meta.source,
        },
    )?;
    get_note(conn, paths, doc_id)
}

/// Insert or replace ASR provenance for a note.
pub fn set_voice_meta(
    conn: &Connection,
    doc_id: &str,
    input: &VoiceNoteMetaInput,
) -> KoraResult<VoiceNoteMeta> {
    if fetch_record(conn, doc_id)?.is_none() {
        return Err(KoraError::NotFound {
            id: doc_id.to_string(),
        });
    }
    if input.asr_raw.trim().is_empty() {
        return Err(KoraError::invalid("asr_raw is empty"));
    }
    let now = utc_now();
    conn.execute(
        "INSERT INTO note_voice_meta (
            doc_id, asr_raw, asr_model, speaker_profile, prompt_used, feedback_sent, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6)
         ON CONFLICT(doc_id) DO UPDATE SET
            asr_raw = excluded.asr_raw,
            asr_model = excluded.asr_model,
            speaker_profile = excluded.speaker_profile,
            prompt_used = excluded.prompt_used",
        params![
            doc_id,
            input.asr_raw,
            input.asr_model,
            input.speaker_profile,
            input.prompt_used,
            now,
        ],
    )?;
    get_voice_meta(conn, doc_id)?.ok_or_else(|| KoraError::invalid("voice meta was not stored"))
}

/// Load stored ASR provenance for a note, if any.
pub fn get_voice_meta(conn: &Connection, doc_id: &str) -> KoraResult<Option<VoiceNoteMeta>> {
    conn.query_row(
        "SELECT doc_id, asr_raw, asr_model, speaker_profile, prompt_used, feedback_sent, created_at
         FROM note_voice_meta WHERE doc_id = ?1",
        [doc_id],
        |row| {
            Ok(VoiceNoteMeta {
                doc_id: row.get(0)?,
                asr_raw: row.get(1)?,
                asr_model: row.get(2)?,
                speaker_profile: row.get(3)?,
                prompt_used: row.get(4)?,
                feedback_sent: row.get::<_, i64>(5)? != 0,
                created_at: row.get(6)?,
            })
        },
    )
    .optional()
    .map_err(KoraError::from)
}

/// Mark that ASR correction feedback has been sent for this note.
pub fn mark_voice_feedback_sent(conn: &Connection, doc_id: &str) -> KoraResult<()> {
    let updated = conn.execute(
        "UPDATE note_voice_meta SET feedback_sent = 1 WHERE doc_id = ?1",
        [doc_id],
    )?;
    if updated == 0 {
        return Err(KoraError::NotFound {
            id: doc_id.to_string(),
        });
    }
    Ok(())
}

pub fn list_notes(
    conn: &Connection,
    space_filter: Option<&str>,
    limit: i64,
    offset: i64,
) -> KoraResult<Vec<NoteRecord>> {
    let limit = limit.max(0);
    let offset = offset.max(0);
    let mut stmt = conn.prepare(
        "SELECT id, title, space, kind, rel_path, tags_json, source, content_hash,
                char_count, created_at, updated_at
         FROM documents
         WHERE (?1 IS NULL OR space = ?1)
         ORDER BY updated_at DESC, id ASC
         LIMIT ?2 OFFSET ?3",
    )?;
    let rows = stmt.query_map(params![space_filter, limit, offset], map_record)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(KoraError::from)
}

pub fn delete_note(conn: &Connection, paths: &KoraPaths, id: &str) -> KoraResult<()> {
    let record =
        fetch_record(conn, id)?.ok_or_else(|| KoraError::NotFound { id: id.to_string() })?;
    with_immediate_tx(conn, |tx| {
        tx.execute("DELETE FROM chunks_fts WHERE doc_id = ?1", [id])?;
        tx.execute("DELETE FROM documents WHERE id = ?1", [id])?;
        Ok(())
    })?;
    let path = paths.resolve_child(&record.rel_path)?;
    if path.exists() {
        std::fs::remove_file(&path).map_err(|source| KoraError::io(&path, source))?;
    }
    Ok(())
}

pub fn list_spaces(conn: &Connection) -> KoraResult<Vec<SpaceSummary>> {
    let mut stmt = conn.prepare(
        "SELECT space, COUNT(*) AS note_count
         FROM documents
         GROUP BY space
         ORDER BY space ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(SpaceSummary {
            space: row.get(0)?,
            note_count: row.get(1)?,
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(KoraError::from)
}

pub fn ingest_file(
    conn: &Connection,
    paths: &KoraPaths,
    embedder: &dyn Embedder,
    src_path: &Path,
    space: &str,
    title_override: Option<&str>,
) -> KoraResult<NoteRecord> {
    let hashed = hash_ingest_file(src_path, space, title_override)?;
    if let Some(existing) = find_file_by_hash(conn, &hashed.hash)? {
        return Ok(existing);
    }
    let prepared = prepare_ingest_file(paths, embedder, &hashed)?;
    match commit_prepared_insert(conn, &prepared) {
        Ok(()) => Ok(prepared.record),
        Err(err) => {
            restore_prepared_file(&prepared);
            Err(err)
        }
    }
}

/// File + embedding work for a new Markdown note. SQLite is not touched.
pub(crate) struct PreparedDocument {
    pub record: NoteRecord,
    pub body: String,
    pub note_path: PathBuf,
    plan: ChunkPlan,
    previous_bytes: Option<Vec<u8>>,
}

pub(crate) fn prepare_create_note(
    paths: &KoraPaths,
    embedder: &dyn Embedder,
    input: &NoteInput,
) -> KoraResult<PreparedDocument> {
    paths.ensure_dirs()?;
    let prepared = prepare_input(input)?;
    let id = new_doc_id();
    let now = utc_now();
    let rel_path = format!("notes/{id}.md");
    let meta = NoteFrontMatter {
        id: id.clone(),
        title: prepared.title.clone(),
        space: prepared.space.clone(),
        tags: prepared.tags.clone(),
        source: prepared.source.clone(),
        created_at: now.clone(),
        updated_at: now.clone(),
    };
    let markdown = render_note_markdown(&meta, &prepared.body);
    let record = NoteRecord {
        id,
        title: prepared.title,
        space: prepared.space,
        kind: "note".to_string(),
        rel_path,
        tags: prepared.tags,
        source: prepared.source,
        content_hash: sha256_hex(markdown.as_bytes()),
        char_count: prepared.body.chars().count() as i64,
        created_at: now.clone(),
        updated_at: now,
    };
    write_document_file(
        paths,
        embedder,
        record,
        markdown.as_bytes(),
        prepared.body,
        None,
    )
}

pub(crate) fn prepare_update_note(
    paths: &KoraPaths,
    embedder: &dyn Embedder,
    existing: &NoteRecord,
    input: &NoteInput,
) -> KoraResult<PreparedDocument> {
    let prepared = prepare_input(input)?;
    let updated_at = utc_now();
    let meta = NoteFrontMatter {
        id: existing.id.clone(),
        title: prepared.title.clone(),
        space: prepared.space.clone(),
        tags: prepared.tags.clone(),
        source: prepared.source.clone(),
        created_at: existing.created_at.clone(),
        updated_at: updated_at.clone(),
    };
    let markdown = render_note_markdown(&meta, &prepared.body);
    let content_hash = if existing.kind == "file" {
        existing.content_hash.clone()
    } else {
        sha256_hex(markdown.as_bytes())
    };
    let record = NoteRecord {
        id: existing.id.clone(),
        title: prepared.title,
        space: prepared.space,
        kind: existing.kind.clone(),
        rel_path: existing.rel_path.clone(),
        tags: prepared.tags,
        source: prepared.source,
        content_hash,
        char_count: prepared.body.chars().count() as i64,
        created_at: existing.created_at.clone(),
        updated_at,
    };
    let path = paths.resolve_child(&record.rel_path)?;
    let previous = std::fs::read(&path).ok();
    write_document_file(
        paths,
        embedder,
        record,
        markdown.as_bytes(),
        prepared.body,
        previous,
    )
}

pub(crate) struct HashedIngest {
    pub hash: String,
    pub bytes: Vec<u8>,
    pub src_path: PathBuf,
    pub space: String,
    pub title_override: Option<String>,
}

pub(crate) fn hash_ingest_file(
    src_path: &Path,
    space: &str,
    title_override: Option<&str>,
) -> KoraResult<HashedIngest> {
    let space = clean_space(space)?;
    let bytes = std::fs::read(src_path).map_err(|source| KoraError::io(src_path, source))?;
    Ok(HashedIngest {
        hash: sha256_hex(&bytes),
        bytes,
        src_path: src_path.to_path_buf(),
        space,
        title_override: title_override
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned),
    })
}

pub(crate) fn prepare_ingest_file(
    paths: &KoraPaths,
    embedder: &dyn Embedder,
    hashed: &HashedIngest,
) -> KoraResult<PreparedDocument> {
    paths.ensure_dirs()?;
    let text = extract_ingested_text(&hashed.src_path, &hashed.bytes)?;
    let file_name = hashed
        .src_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let safe = safe_filename(file_name);
    let original_rel = format!("originals/{}_{safe}", hashed.hash);
    let original_path = paths.resolve_child(&original_rel)?;
    if let Some(parent) = original_path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| KoraError::io(parent, source))?;
    }
    if !original_path.exists() {
        write_file(&original_path, &hashed.bytes)?;
    }
    let title = hashed
        .title_override
        .clone()
        .unwrap_or_else(|| default_title(&hashed.src_path));
    let input = NoteInput {
        title,
        body: text,
        space: hashed.space.clone(),
        tags: Vec::new(),
        source: "import".to_string(),
    };
    let prepared = prepare_input(&input)?;
    let id = new_doc_id();
    let timestamp = utc_now();
    let rel_path = format!("notes/{id}.md");
    let meta = NoteFrontMatter {
        id: id.clone(),
        title: prepared.title.clone(),
        space: prepared.space.clone(),
        tags: prepared.tags.clone(),
        source: prepared.source.clone(),
        created_at: timestamp.clone(),
        updated_at: timestamp.clone(),
    };
    let markdown = render_note_markdown(&meta, &prepared.body);
    let record = NoteRecord {
        id,
        title: prepared.title,
        space: prepared.space,
        kind: "file".to_string(),
        rel_path,
        tags: prepared.tags,
        source: prepared.source,
        content_hash: hashed.hash.clone(),
        char_count: prepared.body.chars().count() as i64,
        created_at: timestamp.clone(),
        updated_at: timestamp,
    };
    write_document_file(
        paths,
        embedder,
        record,
        markdown.as_bytes(),
        prepared.body,
        None,
    )
}

pub(crate) fn commit_prepared_insert(
    conn: &Connection,
    prepared: &PreparedDocument,
) -> KoraResult<()> {
    with_immediate_tx(conn, |tx| {
        insert_document(tx, &prepared.record)?;
        apply_chunk_plan(
            tx,
            &prepared.record.id,
            &prepared.record.space,
            &prepared.plan,
        )?;
        Ok(())
    })
}

pub(crate) fn commit_prepared_update(
    conn: &Connection,
    prepared: &PreparedDocument,
) -> KoraResult<()> {
    with_immediate_tx(conn, |tx| {
        tx.execute(
            "UPDATE documents
             SET title = ?1, space = ?2, tags_json = ?3, source = ?4,
                 content_hash = ?5, char_count = ?6, updated_at = ?7
             WHERE id = ?8",
            params![
                prepared.record.title,
                prepared.record.space,
                tags_json(&prepared.record.tags),
                prepared.record.source,
                prepared.record.content_hash,
                prepared.record.char_count,
                prepared.record.updated_at,
                prepared.record.id,
            ],
        )?;
        apply_chunk_plan(
            tx,
            &prepared.record.id,
            &prepared.record.space,
            &prepared.plan,
        )?;
        Ok(())
    })
}

pub(crate) fn restore_prepared_file(prepared: &PreparedDocument) {
    if let Some(bytes) = &prepared.previous_bytes {
        let _ = std::fs::write(&prepared.note_path, bytes);
    } else {
        let _ = std::fs::remove_file(&prepared.note_path);
    }
}

pub(crate) fn fetch_record(conn: &Connection, id: &str) -> KoraResult<Option<NoteRecord>> {
    let mut stmt = conn.prepare(
        "SELECT id, title, space, kind, rel_path, tags_json, source, content_hash,
                char_count, created_at, updated_at
         FROM documents WHERE id = ?1",
    )?;
    let mut rows = stmt.query(params![id])?;
    if let Some(row) = rows.next()? {
        Ok(Some(map_record(row)?))
    } else {
        Ok(None)
    }
}

pub(crate) fn find_file_by_hash(conn: &Connection, hash: &str) -> KoraResult<Option<NoteRecord>> {
    let mut stmt = conn.prepare(
        "SELECT id, title, space, kind, rel_path, tags_json, source, content_hash,
                char_count, created_at, updated_at
         FROM documents
         WHERE content_hash = ?1 AND kind = 'file'
         LIMIT 1",
    )?;
    let mut rows = stmt.query(params![hash])?;
    if let Some(row) = rows.next()? {
        Ok(Some(map_record(row)?))
    } else {
        Ok(None)
    }
}

pub(crate) fn load_note_detail(paths: &KoraPaths, meta: NoteRecord) -> KoraResult<NoteDetail> {
    let path = paths.resolve_child(&meta.rel_path)?;
    let raw = std::fs::read_to_string(&path).map_err(|source| KoraError::io(&path, source))?;
    let (_, body) = parse_note_markdown(&raw)?;
    let wikilinks = extract_wikilinks(&body);
    Ok(NoteDetail {
        meta,
        body,
        wikilinks,
        backlinks: Vec::new(),
        voice_meta: None,
    })
}

pub(crate) fn enrich_note_detail(conn: &Connection, detail: &mut NoteDetail) -> KoraResult<()> {
    detail.backlinks = crate::graph::get_backlinks(conn, &detail.meta.id)?;
    detail.voice_meta = get_voice_meta(conn, &detail.meta.id)?;
    Ok(())
}

pub(crate) fn plan_document_reindex(
    paths: &KoraPaths,
    embedder: &dyn Embedder,
    record: &NoteRecord,
) -> KoraResult<(String, ChunkPlan)> {
    let path = paths.resolve_child(&record.rel_path)?;
    let raw = std::fs::read_to_string(&path).map_err(|source| KoraError::io(&path, source))?;
    let (_, body) = parse_note_markdown(&raw)?;
    let plan = plan_chunks(embedder, &record.title, &body)?;
    Ok((body, plan))
}

pub(crate) fn commit_chunk_plan(
    conn: &Connection,
    record: &NoteRecord,
    plan: &ChunkPlan,
) -> KoraResult<()> {
    with_immediate_tx(conn, |tx| {
        apply_chunk_plan(tx, &record.id, &record.space, plan)
    })
}

fn write_document_file(
    paths: &KoraPaths,
    embedder: &dyn Embedder,
    record: NoteRecord,
    file_bytes: &[u8],
    body: String,
    previous_bytes: Option<Vec<u8>>,
) -> KoraResult<PreparedDocument> {
    let note_path = paths.resolve_child(&record.rel_path)?;
    if let Some(parent) = note_path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| KoraError::io(parent, source))?;
    }
    write_file(&note_path, file_bytes)?;
    let plan = match plan_chunks(embedder, &record.title, &body) {
        Ok(plan) => plan,
        Err(err) => {
            if let Some(bytes) = &previous_bytes {
                let _ = std::fs::write(&note_path, bytes);
            } else {
                let _ = std::fs::remove_file(&note_path);
            }
            return Err(err);
        }
    };
    Ok(PreparedDocument {
        record,
        body,
        note_path,
        plan,
        previous_bytes,
    })
}

/// Rebuild FTS rows and vectors for one document from its file on disk.
pub fn reindex_document(
    conn: &Connection,
    paths: &KoraPaths,
    embedder: &dyn Embedder,
    doc_id: &str,
) -> KoraResult<()> {
    let record = fetch_record(conn, doc_id)?.ok_or_else(|| KoraError::NotFound {
        id: doc_id.to_string(),
    })?;
    let (_body, planned) = plan_document_reindex(paths, embedder, &record)?;
    commit_chunk_plan(conn, &record, &planned)
}

pub(super) fn write_new_document(
    conn: &Connection,
    paths: &KoraPaths,
    embedder: &dyn Embedder,
    record: &NoteRecord,
    file_bytes: &[u8],
    body: &str,
) -> KoraResult<NoteRecord> {
    let path = paths.resolve_child(&record.rel_path)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| KoraError::io(parent, source))?;
    }
    write_file(&path, file_bytes)?;
    let planned = plan_chunks(embedder, &record.title, body)?;
    let committed = with_immediate_tx(conn, |tx| {
        insert_document(tx, record)?;
        apply_chunk_plan(tx, &record.id, &record.space, &planned)?;
        Ok(())
    });
    if let Err(err) = committed {
        let _ = std::fs::remove_file(&path);
        return Err(err);
    }
    Ok(record.clone())
}

pub(super) fn insert_document(conn: &Connection, record: &NoteRecord) -> KoraResult<()> {
    conn.execute(
        "INSERT INTO documents (
            id, title, space, kind, rel_path, content_hash, tags_json, source,
            char_count, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            record.id,
            record.title,
            record.space,
            record.kind,
            record.rel_path,
            record.content_hash,
            tags_json(&record.tags),
            record.source,
            record.char_count,
            record.created_at,
            record.updated_at,
        ],
    )?;
    Ok(())
}

pub(super) fn find_by_hash_and_space(
    conn: &Connection,
    hash: &str,
    space: &str,
) -> KoraResult<Option<NoteRecord>> {
    let mut stmt = conn.prepare(
        "SELECT id, title, space, kind, rel_path, tags_json, source, content_hash,
                char_count, created_at, updated_at
         FROM documents
         WHERE content_hash = ?1 AND space = ?2
         LIMIT 1",
    )?;
    let mut rows = stmt.query(params![hash, space])?;
    if let Some(row) = rows.next()? {
        Ok(Some(map_record(row)?))
    } else {
        Ok(None)
    }
}

fn map_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<NoteRecord> {
    let tags_json: String = row.get(5)?;
    Ok(NoteRecord {
        id: row.get(0)?,
        title: row.get(1)?,
        space: row.get(2)?,
        kind: row.get(3)?,
        rel_path: row.get(4)?,
        tags: parse_tags_json(&tags_json),
        source: row.get(6)?,
        content_hash: row.get(7)?,
        char_count: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

fn parse_tags_json(value: &str) -> Vec<String> {
    serde_json::from_str(value).unwrap_or_default()
}

fn tags_json(tags: &[String]) -> String {
    serde_json::to_string(tags).unwrap_or_else(|_| "[]".to_string())
}

pub(super) struct PreparedNote {
    pub(super) title: String,
    pub(super) body: String,
    pub(super) space: String,
    pub(super) tags: Vec<String>,
    pub(super) source: String,
}

pub(super) fn prepare_input(input: &NoteInput) -> KoraResult<PreparedNote> {
    let title = input.title.trim();
    if title.is_empty() || title.contains(['\n', '\r', '\0']) {
        return Err(KoraError::invalid("title is empty or invalid"));
    }
    Ok(PreparedNote {
        title: title.to_string(),
        body: input.body.clone(),
        space: clean_space(&input.space)?,
        tags: merge_tags(&input.tags, &input.body),
        source: clean_source(&input.source),
    })
}

pub(super) fn clean_space(space: &str) -> KoraResult<String> {
    let space = space.trim();
    let space = if space.is_empty() { "general" } else { space };
    let ok = space.len() <= 64
        && space
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
        && !space.starts_with('-');
    if ok {
        Ok(space.to_string())
    } else {
        Err(KoraError::invalid(format!("invalid space: {space}")))
    }
}

fn clean_label(value: &str, default: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        return default.to_string();
    }
    let ok = value.len() <= 64
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_');
    if ok {
        value.to_string()
    } else {
        default.to_string()
    }
}

fn clean_source(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        return "human".to_string();
    }
    if looks_like_http_url(value) && value.len() <= 2048 && !value.chars().any(char::is_control) {
        return value.to_string();
    }
    clean_label(value, "human")
}

fn looks_like_http_url(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    (lower.starts_with("http://") && value.len() > "http://".len())
        || (lower.starts_with("https://") && value.len() > "https://".len())
}

pub(super) fn new_doc_id() -> String {
    let hex = Uuid::new_v4().simple().to_string();
    let id8 = &hex[..8];
    format!("doc_{id8}")
}

pub(super) fn utc_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn escape_like(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn best_title_match(needle: &str, matches: Vec<NoteRecord>) -> Option<NoteRecord> {
    if matches.is_empty() {
        return None;
    }
    if matches.len() == 1 {
        return matches.into_iter().next();
    }
    let needle_lower = needle.to_lowercase();
    matches.into_iter().min_by(|left, right| {
        let left_starts = left.title.to_lowercase().starts_with(&needle_lower);
        let right_starts = right.title.to_lowercase().starts_with(&needle_lower);
        right_starts
            .cmp(&left_starts)
            .then_with(|| left.title.chars().count().cmp(&right.title.chars().count()))
            .then_with(|| right.updated_at.cmp(&left.updated_at))
            .then_with(|| left.id.cmp(&right.id))
    })
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(super) fn write_file(path: &Path, bytes: &[u8]) -> KoraResult<()> {
    std::fs::write(path, bytes).map_err(|source| KoraError::io(path, source))
}

pub(super) fn default_title(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .unwrap_or("untitled")
        .to_string()
}

pub(super) fn safe_filename(input: &str) -> String {
    let raw = Path::new(input)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' || ch == '-' || ch == '_' || is_cjk_han(ch) {
            out.push(ch);
        } else {
            out.push('_');
        }
        if out.len() >= 80 {
            break;
        }
    }
    let trimmed = out.trim_matches(['.', '_', '-']).to_string();
    if trimmed.is_empty() || trimmed == ".." {
        "file".to_string()
    } else {
        trimmed
    }
}

fn extract_ingested_text(path: &Path, bytes: &[u8]) -> KoraResult<String> {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "md" | "markdown" | "txt" | "json" | "py" | "rs" | "ts" => {
            Ok(String::from_utf8_lossy(bytes).into_owned())
        }
        "pdf" => Ok(extract_pdf_text(bytes)),
        _ => Err(KoraError::Unsupported { ext }),
    }
}
