use std::path::{Component, Path, PathBuf};

use rusqlite::Connection;

use crate::db::with_immediate_tx;
use crate::embedder::Embedder;
use crate::{KoraError, KoraPaths, KoraResult};

use super::chunking::{apply_chunk_plan, plan_chunks, ChunkPlan};
use super::markdown::{
    parse_scalar, parse_tag_value, push_unique, render_note_markdown, NoteFrontMatter,
};
use super::pdf::extract_pdf_text;
use super::{
    clean_space, default_title, find_by_hash_and_space, insert_document, new_doc_id, prepare_input,
    safe_filename, sha256_hex, utc_now, write_file, write_new_document, NoteInput, NoteRecord,
};

/// Default file cap for [`import_folder`] when `max_files` is `0`.
pub const DEFAULT_IMPORT_MAX_FILES: usize = 500;

/// Maximum directory depth walked by [`import_folder`].
const IMPORT_MAX_DEPTH: usize = 10;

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

#[cfg(test)]
mod tests {
    use super::*;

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
