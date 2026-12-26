use std::path::{Component, Path, PathBuf};

use chrono::SecondsFormat;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::db::with_immediate_tx;
use crate::embedder::{encode_f32_le, Embedder};
use crate::tokenizer::{is_cjk_han, tokenize_for_fts};
use crate::{KoraError, KoraPaths, KoraResult};

/// Default chunk size in Unicode scalar values.
pub const DEFAULT_CHUNK_CHARS: usize = 900;

/// Default file cap for [`import_folder`] when `max_files` is `0`.
pub const DEFAULT_IMPORT_MAX_FILES: usize = 500;

/// Maximum directory depth walked by [`import_folder`].
const IMPORT_MAX_DEPTH: usize = 10;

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

/// YAML-like frontmatter written above a note body.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NoteFrontMatter {
    pub id: String,
    pub title: String,
    pub space: String,
    pub tags: Vec<String>,
    pub source: String,
    pub created_at: String,
    pub updated_at: String,
}

/// One Markdown chunk and its byte span in the original body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkDraft {
    pub heading: String,
    pub text: String,
    pub start_byte: usize,
    pub end_byte: usize,
}

/// Note counts grouped by space.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SpaceSummary {
    pub space: String,
    pub note_count: i64,
}

/// Batch result for an Obsidian vault / folder import.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct FolderImportReport {
    pub imported: usize,
    pub skipped_unchanged: usize,
    pub failed: usize,
    pub doc_ids: Vec<String>,
    pub errors: Vec<String>,
}

#[allow(clippy::large_enum_variant)]
enum ImportOutcome {
    Imported(NoteRecord),
    Skipped,
}

/// `[[Target]]` and `[[Target|Alias]]` link targets, in first-seen order.
pub fn extract_wikilinks(body: &str) -> Vec<String> {
    let chars: Vec<char> = body.chars().collect();
    let mut links = Vec::new();
    let mut index = 0;
    while index + 1 < chars.len() {
        if chars[index] == '[' && chars[index + 1] == '[' {
            let start = index + 2;
            let mut end = start;
            while end + 1 < chars.len() && !(chars[end] == ']' && chars[end + 1] == ']') {
                end += 1;
            }
            if end + 1 >= chars.len() {
                break;
            }
            let inner: String = chars[start..end].iter().collect();
            let target = inner.split('|').next().unwrap_or("").trim();
            if !target.is_empty() {
                push_unique(&mut links, target);
            }
            index = end + 2;
        } else {
            index += 1;
        }
    }
    links
}

/// Inline `#tags`, ignoring Markdown headings, fenced code, and URL fragments.
pub fn extract_inline_tags(body: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut in_fence = false;
    for line in body.split_inclusive('\n') {
        let content = line.trim_end_matches(['\n', '\r']);
        if content.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || parse_atx_heading(content).is_some() {
            continue;
        }
        collect_tags(content, &mut tags);
    }
    tags
}

/// Split Markdown on headings and paragraph boundaries without cutting a UTF-8 scalar.
pub fn chunk_markdown(body: &str, max_chars: usize) -> Vec<ChunkDraft> {
    let max_chars = if max_chars == 0 {
        DEFAULT_CHUNK_CHARS
    } else {
        max_chars
    };
    let mut chunks = Vec::new();
    for section in split_sections(body) {
        pack_section(body, &section, max_chars, &mut chunks);
    }
    chunks
}

pub fn render_note_markdown(meta: &NoteFrontMatter, body: &str) -> String {
    let tags = serde_json::to_string(&meta.tags).unwrap_or_else(|_| "[]".to_string());
    let mut out = String::new();
    out.push_str("---\n");
    push_field(&mut out, "id", &meta.id);
    push_field(&mut out, "title", &meta.title);
    push_field(&mut out, "space", &meta.space);
    out.push_str("tags: ");
    out.push_str(&tags);
    out.push('\n');
    push_field(&mut out, "source", &meta.source);
    push_field(&mut out, "created_at", &meta.created_at);
    push_field(&mut out, "updated_at", &meta.updated_at);
    out.push_str("---\n");
    out.push_str(body);
    out
}

pub fn parse_note_markdown(text: &str) -> KoraResult<(NoteFrontMatter, String)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return Err(KoraError::invalid("missing frontmatter"));
    };
    if first.trim_end_matches(['\r', '\n']) != "---" {
        return Err(KoraError::invalid("missing frontmatter"));
    }
    let mut front_lines = Vec::new();
    let mut body = String::new();
    let mut closed = false;
    for line in lines {
        if !closed && line.trim_end_matches(['\r', '\n']) == "---" {
            closed = true;
            continue;
        }
        if closed {
            body.push_str(line);
        } else {
            front_lines.push(line.to_string());
        }
    }
    if !closed {
        return Err(KoraError::invalid("unterminated frontmatter"));
    }
    Ok((parse_front_lines(&front_lines), body))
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

/// Recursively ingest Markdown, text, and PDF files from an Obsidian vault or folder.
///
/// Hidden directories (`.git`, `.obsidian`, …) plus `node_modules` and `target`
/// are skipped. An identical `content_hash` in the same space is counted as
/// `skipped_unchanged` instead of creating a duplicate. Per-file failures are
/// recorded and do not abort the batch.
pub fn import_folder(
    conn: &Connection,
    paths: &KoraPaths,
    embedder: &dyn Embedder,
    dir: &Path,
    space: Option<&str>,
    max_files: usize,
) -> KoraResult<FolderImportReport> {
    if !dir.is_dir() {
        return Err(KoraError::invalid(format!(
            "import path is missing or not a directory: {}",
            dir.display()
        )));
    }
    let max_files = if max_files == 0 {
        DEFAULT_IMPORT_MAX_FILES
    } else {
        max_files
    };
    let (files, walk_errors) = collect_import_files(dir, max_files);
    let explicit = space.map(str::trim).filter(|value| !value.is_empty());
    let mut report = FolderImportReport {
        failed: walk_errors.len(),
        errors: walk_errors,
        ..FolderImportReport::default()
    };
    for path in files {
        let file_space = space_for_import(dir, &path, explicit);
        match import_collected_file(conn, paths, embedder, &path, &file_space) {
            Ok(ImportOutcome::Imported(record)) => {
                report.imported += 1;
                report.doc_ids.push(record.id);
            }
            Ok(ImportOutcome::Skipped) => report.skipped_unchanged += 1,
            Err(err) => {
                report.failed += 1;
                report.errors.push(format!("{}: {err}", path.display()));
            }
        }
    }
    Ok(report)
}

fn import_collected_file(
    conn: &Connection,
    paths: &KoraPaths,
    embedder: &dyn Embedder,
    src_path: &Path,
    space: &str,
) -> KoraResult<ImportOutcome> {
    paths.ensure_dirs()?;
    let space = clean_space(space)?;
    let bytes = std::fs::read(src_path).map_err(|source| KoraError::io(src_path, source))?;
    let hash = sha256_hex(&bytes);
    if find_by_hash_and_space(conn, &hash, &space)?.is_some() {
        return Ok(ImportOutcome::Skipped);
    }
    let payload = extract_import_payload(src_path, &bytes)?;
    let file_name = src_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let safe = safe_filename(file_name);
    let original_rel = format!("originals/{hash}_{safe}");
    let original_path = paths.resolve_child(&original_rel)?;
    if let Some(parent) = original_path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| KoraError::io(parent, source))?;
    }
    if !original_path.exists() {
        write_file(&original_path, &bytes)?;
    }
    let input = NoteInput {
        title: payload.title,
        body: payload.body,
        space,
        tags: payload.tags,
        source: "import".to_string(),
    };
    let prepared = prepare_input(&input)?;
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
        kind: "file".to_string(),
        rel_path,
        tags: prepared.tags,
        source: prepared.source,
        content_hash: hash,
        char_count: prepared.body.chars().count() as i64,
        created_at: now.clone(),
        updated_at: now,
    };
    let record = write_new_document(
        conn,
        paths,
        embedder,
        &record,
        markdown.as_bytes(),
        &prepared.body,
    )?;
    Ok(ImportOutcome::Imported(record))
}

pub(crate) struct HashedImportFile {
    pub path: PathBuf,
    pub space: String,
    pub hash: String,
    pub bytes: Vec<u8>,
}

pub(crate) struct PreparedImport {
    pub record: NoteRecord,
    pub body: String,
    pub note_path: PathBuf,
    plan: ChunkPlan,
}

pub(crate) fn hash_import_file(path: &Path, space: String) -> KoraResult<HashedImportFile> {
    let bytes = std::fs::read(path).map_err(|source| KoraError::io(path, source))?;
    Ok(HashedImportFile {
        path: path.to_path_buf(),
        space,
        hash: sha256_hex(&bytes),
        bytes,
    })
}

pub(crate) fn hash_exists_in_space(conn: &Connection, hash: &str, space: &str) -> KoraResult<bool> {
    Ok(find_by_hash_and_space(conn, hash, space)?.is_some())
}

pub(crate) fn prepare_import_offline(
    paths: &KoraPaths,
    embedder: &dyn Embedder,
    file: &HashedImportFile,
) -> KoraResult<PreparedImport> {
    paths.ensure_dirs()?;
    let space = clean_space(&file.space)?;
    let payload = extract_import_payload(&file.path, &file.bytes)?;
    let file_name = file
        .path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let safe = safe_filename(file_name);
    let original_rel = format!("originals/{}_{safe}", file.hash);
    let original_path = paths.resolve_child(&original_rel)?;
    if let Some(parent) = original_path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| KoraError::io(parent, source))?;
    }
    if !original_path.exists() {
        write_file(&original_path, &file.bytes)?;
    }
    let input = NoteInput {
        title: payload.title,
        body: payload.body,
        space,
        tags: payload.tags,
        source: "import".to_string(),
    };
    let prepared = prepare_input(&input)?;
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
        kind: "file".to_string(),
        rel_path,
        tags: prepared.tags,
        source: prepared.source,
        content_hash: file.hash.clone(),
        char_count: prepared.body.chars().count() as i64,
        created_at: now.clone(),
        updated_at: now,
    };
    let plan = plan_chunks(embedder, &record.title, &prepared.body)?;
    let note_path = paths.resolve_child(&record.rel_path)?;
    if let Some(parent) = note_path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| KoraError::io(parent, source))?;
    }
    write_file(&note_path, markdown.as_bytes())?;
    Ok(PreparedImport {
        record,
        body: prepared.body,
        note_path,
        plan,
    })
}

pub(crate) fn commit_prepared_import(
    conn: &Connection,
    prepared: &PreparedImport,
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

fn write_new_document(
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

fn insert_document(conn: &Connection, record: &NoteRecord) -> KoraResult<()> {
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

struct PlannedChunk {
    heading: String,
    text: String,
    search_tokens: String,
    start_byte: i64,
    end_byte: i64,
    vector: Vec<u8>,
}

pub(crate) struct ChunkPlan {
    title_tokens: String,
    dim: i64,
    model: String,
    chunks: Vec<PlannedChunk>,
}

fn plan_chunks(embedder: &dyn Embedder, title: &str, body: &str) -> KoraResult<ChunkPlan> {
    let mut drafts = chunk_markdown(body, DEFAULT_CHUNK_CHARS);
    if drafts.is_empty() {
        drafts.push(ChunkDraft {
            heading: String::new(),
            text: String::new(),
            start_byte: 0,
            end_byte: 0,
        });
    }
    let embed_texts: Vec<String> = drafts
        .iter()
        .map(|draft| embed_text(title, draft))
        .collect();
    let embed_refs: Vec<&str> = embed_texts.iter().map(String::as_str).collect();
    let vectors = embedder.embed_batch(&embed_refs);
    if vectors.len() != drafts.len() {
        return Err(KoraError::invalid(
            "embedder returned a batch size that does not match the chunk count",
        ));
    }
    let mut chunks = Vec::with_capacity(drafts.len());
    for (draft, embedded) in drafts.into_iter().zip(vectors) {
        let search_tokens = tokenize_for_fts(&chunk_index_text(&draft.heading, &draft.text));
        let vector = if embedded.is_empty() {
            Vec::new()
        } else if embedded.len() != embedder.dim() {
            return Err(KoraError::invalid(
                "embedder returned an unexpected dimension",
            ));
        } else {
            encode_f32_le(&embedded)
        };
        chunks.push(PlannedChunk {
            heading: draft.heading,
            text: draft.text,
            search_tokens,
            start_byte: draft.start_byte as i64,
            end_byte: draft.end_byte as i64,
            vector,
        });
    }
    Ok(ChunkPlan {
        title_tokens: tokenize_for_fts(title),
        dim: embedder.dim() as i64,
        model: embedder.model_name().to_string(),
        chunks,
    })
}

fn apply_chunk_plan(
    conn: &Connection,
    doc_id: &str,
    space: &str,
    plan: &ChunkPlan,
) -> KoraResult<()> {
    conn.execute("DELETE FROM chunks_fts WHERE doc_id = ?1", [doc_id])?;
    conn.execute("DELETE FROM chunks WHERE doc_id = ?1", [doc_id])?;
    for (chunk_index, chunk) in plan.chunks.iter().enumerate() {
        conn.execute(
            "INSERT INTO chunks (
                doc_id, chunk_index, heading, text, search_tokens, start_byte, end_byte
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                doc_id,
                chunk_index as i64,
                chunk.heading,
                chunk.text,
                chunk.search_tokens,
                chunk.start_byte,
                chunk.end_byte,
            ],
        )?;
        let chunk_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO chunks_fts (chunk_id, doc_id, space, title_tokens, body_tokens)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                chunk_id,
                doc_id,
                space,
                plan.title_tokens,
                chunk.search_tokens
            ],
        )?;
        conn.execute(
            "INSERT INTO chunk_vectors (chunk_id, dim, model, vector) VALUES (?1, ?2, ?3, ?4)",
            params![chunk_id, plan.dim, plan.model, chunk.vector],
        )?;
    }
    Ok(())
}

fn embed_text(title: &str, draft: &ChunkDraft) -> String {
    format!("{title}\n{}", chunk_index_text(&draft.heading, &draft.text))
}

fn chunk_index_text(heading: &str, text: &str) -> String {
    if heading.is_empty() {
        text.to_string()
    } else {
        format!("{heading}\n{text}")
    }
}

fn find_by_hash_and_space(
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

struct PreparedNote {
    title: String,
    body: String,
    space: String,
    tags: Vec<String>,
    source: String,
}

fn prepare_input(input: &NoteInput) -> KoraResult<PreparedNote> {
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

fn clean_space(space: &str) -> KoraResult<String> {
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

fn merge_tags(explicit: &[String], body: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for tag in explicit.iter().chain(extract_inline_tags(body).iter()) {
        let tag = tag.trim().trim_start_matches('#').trim();
        if tag.is_empty() || tag.chars().any(char::is_whitespace) || tag.chars().count() > 64 {
            continue;
        }
        push_unique(&mut tags, tag);
        if tags.len() == 64 {
            break;
        }
    }
    tags
}

fn new_doc_id() -> String {
    let hex = Uuid::new_v4().simple().to_string();
    let id8 = &hex[..8];
    format!("doc_{id8}")
}

fn utc_now() -> String {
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

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn write_file(path: &Path, bytes: &[u8]) -> KoraResult<()> {
    std::fs::write(path, bytes).map_err(|source| KoraError::io(path, source))
}

fn default_title(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .unwrap_or("untitled")
        .to_string()
}

fn safe_filename(input: &str) -> String {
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

fn push_field(out: &mut String, key: &str, value: &str) {
    out.push_str(key);
    out.push_str(": ");
    out.push_str(&serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string()));
    out.push('\n');
}

fn parse_front_lines(lines: &[String]) -> NoteFrontMatter {
    let mut meta = NoteFrontMatter {
        id: String::new(),
        title: String::new(),
        space: String::new(),
        tags: Vec::new(),
        source: String::new(),
        created_at: String::new(),
        updated_at: String::new(),
    };
    for line in lines {
        let line = line.trim_end_matches(['\r', '\n']);
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "id" => meta.id = parse_scalar(value),
            "title" => meta.title = parse_scalar(value),
            "space" => meta.space = parse_scalar(value),
            "source" => meta.source = parse_scalar(value),
            "created_at" => meta.created_at = parse_scalar(value),
            "updated_at" => meta.updated_at = parse_scalar(value),
            "tags" => meta.tags = parse_tag_value(value),
            _ => {}
        }
    }
    meta
}

fn parse_scalar(value: &str) -> String {
    if let Some(parsed) = value.strip_prefix('"') {
        serde_json::from_str(value).unwrap_or_else(|_| parsed.trim_end_matches('"').to_string())
    } else {
        value.to_string()
    }
}

fn parse_tag_value(value: &str) -> Vec<String> {
    if value.starts_with('[') {
        serde_json::from_str(value).unwrap_or_default()
    } else if value.is_empty() {
        Vec::new()
    } else {
        value
            .split(',')
            .map(|part| part.trim().trim_matches('"').to_string())
            .filter(|part| !part.is_empty())
            .collect()
    }
}

fn push_unique(out: &mut Vec<String>, value: &str) {
    if !out.iter().any(|existing| existing == value) {
        out.push(value.to_string());
    }
}

fn collect_tags(line: &str, tags: &mut Vec<String>) {
    let chars: Vec<char> = line.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '#' {
            let boundary = index == 0 || chars[index - 1].is_whitespace();
            if boundary {
                let tag = read_tag(&chars[index + 1..]);
                if !tag.is_empty() {
                    push_unique(tags, &tag);
                    index += 1 + tag.chars().count();
                    continue;
                }
            }
        }
        index += 1;
    }
}

fn read_tag(chars: &[char]) -> String {
    let mut tag = String::new();
    for ch in chars {
        if ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_' || *ch == '/' || is_cjk_han(*ch) {
            tag.push(*ch);
        } else {
            break;
        }
    }
    tag
}

struct Section {
    heading: String,
    start: usize,
    end: usize,
}

fn split_sections(body: &str) -> Vec<Section> {
    let mut sections = Vec::new();
    let mut heading = String::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut content_start = 0usize;
    let mut fence: Option<char> = None;
    let mut offset = 0usize;
    for line in body.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        let content = line.trim_end_matches(['\n', '\r']);
        if let Some(marker) = fence_marker(content) {
            match fence {
                None => fence = Some(marker),
                Some(open) if open == marker => fence = None,
                Some(_) => {}
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        if let Some((level, title)) = parse_atx_heading_level(content) {
            if line_start > content_start || !heading.is_empty() {
                sections.push(Section {
                    heading: std::mem::take(&mut heading),
                    start: content_start,
                    end: line_start,
                });
            }
            while stack.last().is_some_and(|(open, _)| *open >= level) {
                stack.pop();
            }
            stack.push((level, title));
            heading = heading_breadcrumb(&stack);
            content_start = offset;
        }
    }
    if content_start < body.len() || !heading.is_empty() {
        sections.push(Section {
            heading,
            start: content_start,
            end: body.len(),
        });
    }
    sections
}

fn heading_breadcrumb(stack: &[(usize, String)]) -> String {
    stack
        .iter()
        .map(|(_, title)| title.as_str())
        .filter(|title| !title.is_empty())
        .collect::<Vec<_>>()
        .join(" > ")
}

fn fence_marker(line: &str) -> Option<char> {
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") {
        Some('`')
    } else if trimmed.starts_with("~~~") {
        Some('~')
    } else {
        None
    }
}

fn parse_atx_heading(line: &str) -> Option<String> {
    parse_atx_heading_level(line).map(|(_, title)| title)
}

fn parse_atx_heading_level(line: &str) -> Option<(usize, String)> {
    let mut rest = line;
    let mut skipped = 0;
    while rest.starts_with(' ') && skipped < 3 {
        rest = &rest[1..];
        skipped += 1;
    }
    let hashes = rest.chars().take_while(|ch| *ch == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let after = &rest[hashes..];
    if after.is_empty() || !(after.starts_with(' ') || after.starts_with('\t')) {
        return None;
    }
    let title = after.trim().trim_end_matches('#').trim();
    Some((hashes, title.to_string()))
}

fn pack_section(body: &str, section: &Section, max_chars: usize, out: &mut Vec<ChunkDraft>) {
    let end = section.end.min(body.len());
    let start = section.start.min(end);
    if body
        .get(start..end)
        .is_none_or(|slice| slice.trim().is_empty())
    {
        if !section.heading.is_empty() {
            out.push(ChunkDraft {
                heading: section.heading.clone(),
                text: String::new(),
                start_byte: start,
                end_byte: start,
            });
        }
        return;
    }
    let overlap = if max_chars >= 160 {
        (max_chars / 8).clamp(40, 120)
    } else {
        0
    };
    let mut cursor = start;
    while cursor < end {
        let remaining = body[cursor..end].chars().count();
        if remaining <= max_chars {
            push_slice(body, &section.heading, cursor, end, out);
            break;
        }
        let ideal = add_chars(body, cursor, max_chars).min(end);
        let min_end = add_chars(body, cursor, (max_chars / 2).max(1)).min(ideal);
        let mut split = pick_split(body, ideal, min_end);
        if split <= cursor || split > end {
            split = ideal.max(add_chars(body, cursor, 1)).min(end);
        }
        if split <= cursor {
            break;
        }
        push_slice(body, &section.heading, cursor, split, out);
        cursor = next_cursor(body, cursor, split, overlap);
    }
}

fn next_cursor(body: &str, cursor: usize, split: usize, overlap: usize) -> usize {
    if overlap == 0 {
        return split;
    }
    let retreated = retreat_chars(body, split, overlap);
    if retreated <= cursor {
        split
    } else {
        retreated
    }
}

fn pick_split(body: &str, ideal: usize, min_end: usize) -> usize {
    if ideal <= min_end || min_end > body.len() || ideal > body.len() {
        return ideal;
    }
    let window = &body[min_end..ideal];
    if let Some(pos) = window.rfind("\n\n") {
        return min_end + pos + 2;
    }
    if let Some(pos) = window.rfind('\n') {
        let abs = min_end + pos + 1;
        if body.is_char_boundary(abs) {
            return abs;
        }
    }
    for separator in ["。", ". ", "！", "？", "! ", "? "] {
        if let Some(pos) = window.rfind(separator) {
            let abs = min_end + pos + separator.len();
            if abs <= ideal && body.is_char_boundary(abs) {
                return abs;
            }
        }
    }
    if let Some(pos) = window.rfind(char::is_whitespace) {
        let abs = min_end + pos;
        let width = body[abs..].chars().next().map_or(1, char::len_utf8);
        let next = abs + width;
        if next <= ideal && body.is_char_boundary(next) {
            return next;
        }
    }
    ideal
}

fn push_slice(body: &str, heading: &str, start: usize, end: usize, out: &mut Vec<ChunkDraft>) {
    let start = floor_char_boundary(body, start);
    let end = floor_char_boundary(body, end.min(body.len()));
    if start >= end {
        return;
    }
    let slice = &body[start..end];
    let trimmed = slice.trim();
    if trimmed.is_empty() {
        return;
    }
    let lead = slice.len() - slice.trim_start().len();
    let byte_start = start + lead;
    let byte_end = byte_start + trimmed.len();
    out.push(ChunkDraft {
        heading: heading.to_string(),
        text: trimmed.to_string(),
        start_byte: byte_start,
        end_byte: byte_end,
    });
}

fn add_chars(text: &str, start: usize, count: usize) -> usize {
    if count == 0 || start >= text.len() {
        return start.min(text.len());
    }
    for (seen, (offset, _)) in text[start..].char_indices().enumerate() {
        if seen == count {
            return start + offset;
        }
    }
    text.len()
}

fn retreat_chars(text: &str, end: usize, count: usize) -> usize {
    if count == 0 {
        return end.min(text.len());
    }
    let end = end.min(text.len());
    let mut index = end;
    let mut seen = 0usize;
    while index > 0 && seen < count {
        index -= 1;
        while index > 0 && !text.is_char_boundary(index) {
            index -= 1;
        }
        seen += 1;
    }
    index
}

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

pub(crate) fn collect_import_files(dir: &Path, max_files: usize) -> (Vec<PathBuf>, Vec<String>) {
    let mut files = Vec::new();
    let mut errors = Vec::new();
    walk_import_dir(dir, 0, max_files, &mut files, &mut errors);
    (files, errors)
}

fn walk_import_dir(
    dir: &Path,
    depth: usize,
    max_files: usize,
    files: &mut Vec<PathBuf>,
    errors: &mut Vec<String>,
) {
    let reader = match std::fs::read_dir(dir) {
        Ok(reader) => reader,
        Err(source) => {
            errors.push(format!("{}: {source}", dir.display()));
            return;
        }
    };
    let mut entries = Vec::new();
    for item in reader {
        match item {
            Ok(entry) => entries.push(entry),
            Err(source) => errors.push(format!("{}: {source}", dir.display())),
        }
    }
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        if files.len() >= max_files {
            break;
        }
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(source) => {
                errors.push(format!("{}: {source}", path.display()));
                continue;
            }
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            if should_skip_import_dir(&name) {
                continue;
            }
            if depth < IMPORT_MAX_DEPTH {
                walk_import_dir(&path, depth + 1, max_files, files, errors);
            }
        } else if file_type.is_file() && is_import_extension(&path) {
            files.push(path);
        }
    }
}

fn should_skip_import_dir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.starts_with('.') || lower == "node_modules" || lower == "target"
}

fn is_import_extension(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "md" | "markdown" | "txt" | "pdf"
    )
}

pub(crate) fn space_for_import(root: &Path, file: &Path, explicit: Option<&str>) -> String {
    if let Some(space) = explicit {
        return slugify_space(space);
    }
    let Ok(rel) = file.strip_prefix(root) else {
        return "general".to_string();
    };
    let mut comps = rel.components();
    let Some(Component::Normal(first)) = comps.next() else {
        return "general".to_string();
    };
    if comps.next().is_none() {
        return "general".to_string();
    }
    slugify_space(&first.to_string_lossy())
}

fn slugify_space(raw: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            dash = false;
        } else if ch == '_' {
            out.push('_');
            dash = false;
        } else if !out.is_empty() && !dash {
            out.push('-');
            dash = true;
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() || out.len() > 64 || out.starts_with('-') {
        "general".to_string()
    } else {
        out
    }
}

struct ImportPayload {
    title: String,
    body: String,
    tags: Vec<String>,
}

fn extract_import_payload(path: &Path, bytes: &[u8]) -> KoraResult<ImportPayload> {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "md" | "markdown" | "txt" => {
            let text = String::from_utf8_lossy(bytes).into_owned();
            let (tags, fm_title, body) = split_import_frontmatter(&text);
            let fallback = default_title(path);
            let title = fm_title
                .as_deref()
                .map(|value| clean_import_title(value, &fallback))
                .unwrap_or(fallback);
            Ok(ImportPayload { title, body, tags })
        }
        "pdf" => Ok(ImportPayload {
            title: default_title(path),
            body: extract_pdf_text(bytes),
            tags: Vec::new(),
        }),
        _ => Err(KoraError::Unsupported { ext }),
    }
}

fn clean_import_title(raw: &str, fallback: &str) -> String {
    let one_line = raw
        .trim()
        .chars()
        .filter(|ch| *ch != '\0')
        .collect::<String>()
        .replace(['\n', '\r'], " ");
    let trimmed = one_line.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.chars().take(200).collect()
    }
}

fn split_import_frontmatter(text: &str) -> (Vec<String>, Option<String>, String) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return (Vec::new(), None, String::new());
    };
    if first.trim_end_matches(['\r', '\n']) != "---" {
        return (Vec::new(), None, text.to_string());
    }
    let mut front = Vec::new();
    let mut body = String::new();
    let mut closed = false;
    for line in lines {
        if !closed && line.trim_end_matches(['\r', '\n']) == "---" {
            closed = true;
            continue;
        }
        if closed {
            body.push_str(line);
        } else {
            front.push(line.to_string());
        }
    }
    if !closed {
        return (Vec::new(), None, text.to_string());
    }
    let (tags, title) = parse_import_frontmatter(&front);
    (tags, title, body)
}

fn parse_import_frontmatter(lines: &[String]) -> (Vec<String>, Option<String>) {
    let mut tags = Vec::new();
    let mut title = None;
    let mut index = 0;
    while index < lines.len() {
        let raw = lines[index].trim_end_matches(['\r', '\n']);
        let Some((key, value)) = raw.split_once(':') else {
            index += 1;
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "title" => {
                let parsed = parse_scalar(value);
                if !parsed.is_empty() {
                    title = Some(parsed);
                }
                index += 1;
            }
            "tags" | "tag" => {
                if value.is_empty() {
                    index += 1;
                    while index < lines.len() {
                        let item = lines[index].trim_end_matches(['\r', '\n']);
                        let trimmed = item.trim();
                        if let Some(tag) = trimmed.strip_prefix('-') {
                            let tag = parse_scalar(tag.trim());
                            let tag = tag.trim().trim_start_matches('#').trim();
                            if !tag.is_empty() {
                                push_unique(&mut tags, tag);
                            }
                            index += 1;
                        } else if trimmed.is_empty() {
                            index += 1;
                        } else {
                            break;
                        }
                    }
                } else {
                    for tag in parse_tag_value(value) {
                        let tag = tag.trim().trim_start_matches('#').trim();
                        if !tag.is_empty() {
                            push_unique(&mut tags, tag);
                        }
                    }
                    index += 1;
                }
            }
            _ => index += 1,
        }
    }
    (tags, title)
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

fn extract_pdf_text(bytes: &[u8]) -> String {
    let streams = pdf_streams(bytes);
    let mut parts = Vec::new();
    if streams.is_empty() {
        push_pdf_literals(bytes, &mut parts);
    } else {
        for stream in streams {
            push_pdf_literals(&stream, &mut parts);
        }
    }
    parts.join(" ")
}

fn pdf_streams(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut streams = Vec::new();
    let mut index = 0usize;
    while index + 6 < bytes.len() {
        let Some(rel) = find_bytes(&bytes[index..], b"stream") else {
            break;
        };
        let start = index + rel;
        if start >= 3 && &bytes[start - 3..start] == b"end" {
            index = start + 6;
            continue;
        }
        let mut data_start = start + b"stream".len();
        if bytes.get(data_start) == Some(&b'\r') {
            data_start += 1;
        }
        if bytes.get(data_start) == Some(&b'\n') {
            data_start += 1;
        }
        let Some(end_rel) = find_bytes(&bytes[data_start..], b"endstream") else {
            break;
        };
        let mut data_end = data_start + end_rel;
        if data_end > data_start && bytes[data_end - 1] == b'\n' {
            data_end -= 1;
        }
        if data_end > data_start && bytes[data_end - 1] == b'\r' {
            data_end -= 1;
        }
        let raw = &bytes[data_start..data_end];
        let lookback_from = start.saturating_sub(400);
        let flate = find_bytes(&bytes[lookback_from..start], b"FlateDecode").is_some();
        streams.push(if flate {
            inflate_pdf(raw).unwrap_or_else(|| raw.to_vec())
        } else {
            raw.to_vec()
        });
        index = data_start + end_rel + b"endstream".len();
    }
    streams
}

fn push_pdf_literals(data: &[u8], parts: &mut Vec<String>) {
    let mut index = 0usize;
    while index < data.len() {
        match data[index] {
            b'(' => {
                if let Some((text, next)) = parse_pdf_literal(data, index) {
                    if useful_pdf_text(&text) {
                        parts.push(text);
                    }
                    index = next;
                    continue;
                }
            }
            b'<' if data.get(index + 1) != Some(&b'<') => {
                if let Some((text, next)) = parse_pdf_hex(data, index) {
                    if useful_pdf_text(&text) {
                        parts.push(text);
                    }
                    index = next;
                    continue;
                }
            }
            _ => {}
        }
        index += 1;
    }
}

fn useful_pdf_text(text: &str) -> bool {
    text.chars()
        .any(|ch| ch.is_alphanumeric() || is_cjk_han(ch))
}

fn parse_pdf_literal(data: &[u8], start: usize) -> Option<(String, usize)> {
    let mut index = start + 1;
    let mut out = Vec::new();
    let mut depth = 1i32;
    while index < data.len() {
        match data[index] {
            b'\\' if index + 1 < data.len() => {
                index += 1;
                match data[index] {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(0x08),
                    b'f' => out.push(0x0c),
                    b'(' | b')' | b'\\' => out.push(data[index]),
                    b'\n' => {}
                    b'\r' => {
                        if data.get(index + 1) == Some(&b'\n') {
                            index += 1;
                        }
                    }
                    digit if digit.is_ascii_digit() => out.push(pdf_octal(data, &mut index, digit)),
                    other => out.push(other),
                }
                index += 1;
            }
            b'(' => {
                depth += 1;
                out.push(b'(');
                index += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((pdf_bytes_to_string(&out), index + 1));
                }
                out.push(b')');
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    None
}

fn pdf_octal(data: &[u8], index: &mut usize, first: u8) -> u8 {
    let mut value = u16::from(first - b'0');
    let mut count = 1;
    while count < 3 {
        let Some(next) = data.get(*index + 1).copied() else {
            break;
        };
        if !next.is_ascii_digit() {
            break;
        }
        *index += 1;
        value = (value << 3) | u16::from(next - b'0');
        count += 1;
    }
    value as u8
}

fn parse_pdf_hex(data: &[u8], start: usize) -> Option<(String, usize)> {
    let mut index = start + 1;
    let mut hex_chars = String::new();
    while index < data.len() && data[index] != b'>' {
        if data[index].is_ascii_hexdigit() {
            hex_chars.push(data[index] as char);
        }
        index += 1;
    }
    if index >= data.len() {
        return None;
    }
    if hex_chars.len() % 2 == 1 {
        hex_chars.push('0');
    }
    let raw = hex_chars.as_bytes();
    let mut bytes = Vec::with_capacity(raw.len() / 2);
    let mut cursor = 0;
    while cursor + 1 < raw.len() {
        let hi = hex_value(raw[cursor])?;
        let lo = hex_value(raw[cursor + 1])?;
        bytes.push((hi << 4) | lo);
        cursor += 2;
    }
    Some((pdf_bytes_to_string(&bytes), index + 1))
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn pdf_bytes_to_string(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn inflate_pdf(data: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut zlib = flate2::read::ZlibDecoder::new(data);
    let mut out = Vec::new();
    if zlib.read_to_end(&mut out).is_ok() && !out.is_empty() {
        return Some(out);
    }
    let mut raw = flate2::read::DeflateDecoder::new(data);
    let mut out = Vec::new();
    if raw.read_to_end(&mut out).is_ok() && !out.is_empty() {
        Some(out)
    } else {
        None
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_roundtrip_preserves_body() {
        let meta = NoteFrontMatter {
            id: "doc_ab12cd34".to_string(),
            title: "Hello: 无人机".to_string(),
            space: "uav-mec-rl".to_string(),
            tags: vec!["mappo".to_string()],
            source: "human".to_string(),
            created_at: "2026-12-13T00:00:00Z".to_string(),
            updated_at: "2026-12-13T00:00:00Z".to_string(),
        };
        let body = "  line\n\n[[Target Note]] and [[Target|Alias]]\n#uav-mec-rl\n";
        let rendered = render_note_markdown(&meta, body);
        let (parsed, parsed_body) = parse_note_markdown(&rendered).unwrap();
        assert_eq!(parsed, meta);
        assert_eq!(parsed_body, body);
    }

    #[test]
    fn wikilinks_and_tags_skip_headings_and_urls() {
        let body = "# heading\n\nSee [[Target Note]] and [[Target|Alias]].\nUse #uav-mec-rl in https://example.com/a#frag\n";
        assert_eq!(
            extract_wikilinks(body),
            vec!["Target Note".to_string(), "Target".to_string()]
        );
        assert_eq!(extract_inline_tags(body), vec!["uav-mec-rl".to_string()]);
    }

    #[test]
    fn chunker_builds_hierarchical_heading_breadcrumbs() {
        let body = "\
# Method

intro

## Reward

dense

### Sparse

penalty

```
# Not A Heading
## Still ignored
```

~~~
# Also ignored
~~~

## Other

tail
";
        let chunks = chunk_markdown(body, 900);
        let headings: Vec<&str> = chunks.iter().map(|chunk| chunk.heading.as_str()).collect();
        assert!(headings.contains(&"Method"), "{headings:?}");
        assert!(headings.contains(&"Method > Reward"), "{headings:?}");
        assert!(
            headings.contains(&"Method > Reward > Sparse"),
            "{headings:?}"
        );
        assert!(headings.contains(&"Method > Other"), "{headings:?}");
        assert!(
            chunks
                .iter()
                .any(|chunk| chunk.text.contains("# Not A Heading")),
            "fenced hashes must stay in chunk text"
        );
        assert!(
            !headings
                .iter()
                .any(|heading| heading.contains("Not A Heading")
                    || heading.contains("Still ignored")
                    || heading.contains("Also ignored")),
            "{headings:?}"
        );
    }

    #[test]
    fn chunker_keeps_utf8_spans() {
        let mut body = String::from("# 标题\n\n无人机轨迹优化\n\n## Detail\n\n");
        body.push_str(&"a".repeat(2000));
        let chunks = chunk_markdown(&body, 900);
        assert!(chunks.len() >= 2);
        assert!(chunks.iter().any(|chunk| chunk.heading == "标题"));
        assert!(chunks.iter().any(|chunk| chunk.heading == "标题 > Detail"));
        for chunk in &chunks {
            assert!(body.is_char_boundary(chunk.start_byte));
            assert!(body.is_char_boundary(chunk.end_byte));
            assert_eq!(&body[chunk.start_byte..chunk.end_byte], chunk.text);
        }
        let short = chunk_markdown("无人机轨迹", 2);
        assert!(!short.is_empty());
        for chunk in &short {
            assert!(chunk.text.chars().count() <= 2);
        }
    }

    #[test]
    fn pdf_literal_extraction() {
        let content = "BT /F1 12 Tf 100 700 Td (Hello PDF world) Tj ET";
        let pdf = format!(
            "%PDF-1.4\n1 0 obj << /Length {len} >>\nstream\n{content}\nendstream\nendobj\n%%EOF\n",
            len = content.len()
        );
        let text = extract_pdf_text(pdf.as_bytes());
        assert!(text.contains("Hello PDF world"), "{text}");
    }

    #[test]
    fn import_frontmatter_and_space_slug() {
        let text = "---\ntitle: Flight Plan\ntags:\n  - mappo\n  - uav\n---\nSee [[Target Note]]\n";
        let (tags, title, body) = split_import_frontmatter(text);
        assert_eq!(title.as_deref(), Some("Flight Plan"));
        assert_eq!(tags, vec!["mappo".to_string(), "uav".to_string()]);
        assert!(body.contains("[[Target Note]]"));
        assert_eq!(slugify_space("UAV Notes"), "uav-notes");
        assert_eq!(slugify_space("uav-mec-rl"), "uav-mec-rl");
        assert_eq!(slugify_space("无人机"), "general");
        assert!(should_skip_import_dir(".obsidian"));
        assert!(should_skip_import_dir("node_modules"));
        assert!(should_skip_import_dir("target"));
        assert!(!should_skip_import_dir("uav-mec-rl"));
    }

    #[test]
    fn import_missing_file_is_error() {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = crate::KoraPaths::from_root(dir.path());
        let conn = crate::open_db(&paths).unwrap();
        let missing = dir.path().join("gone.md");
        assert!(import_collected_file(
            &conn,
            &paths,
            &crate::LocalBilingualEmbedder,
            &missing,
            "general"
        )
        .is_err());
    }
}
