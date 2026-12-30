use std::collections::HashSet;
use std::path::Path;

use rusqlite::Connection;

use crate::embedder::{Embedder, PendingEmbedder};
use crate::graph::{
    get_backlinks, suggest_wikilinks, sync_document_graph, unlink_target, BacklinkRef,
    WikilinkSuggestion,
};
use crate::vault::{
    self, extract_inline_tags, extract_wikilinks, list_notes, list_spaces, FolderImportReport,
    NoteDetail, NoteInput, NoteRecord, SpaceSummary, VoiceNoteMeta, VoiceNoteMetaInput,
    DEFAULT_IMPORT_MAX_FILES,
};
use crate::{KoraError, KoraResult};

use super::KoraEngine;

impl KoraEngine {
    /// Recursively import Markdown / text / PDF files from an Obsidian vault or folder.
    ///
    /// Filesystem work and (when neural) embedding are done outside the SQLite
    /// mutex. Each file is committed in its own short transaction so `/health`
    /// and search stay responsive during bulk import.
    pub fn import_folder(
        &self,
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
        let (files, walk_errors) = vault::collect_import_files(dir, max_files);
        let explicit = space.map(str::trim).filter(|value| !value.is_empty());
        let mut report = FolderImportReport {
            failed: walk_errors.len(),
            errors: walk_errors,
            ..FolderImportReport::default()
        };

        let mut hashed = Vec::new();
        for path in files {
            let file_space = vault::space_for_import(dir, &path, explicit);
            match vault::hash_import_file(&path, file_space) {
                Ok(item) => hashed.push(item),
                Err(err) => {
                    report.failed += 1;
                    report.errors.push(format!("{}: {err}", path.display()));
                }
            }
        }

        let existing = {
            let conn = self.lock()?;
            let mut found = HashSet::new();
            for item in &hashed {
                if vault::hash_exists_in_space(&conn, &item.hash, &item.space)? {
                    found.insert(import_key(&item.hash, &item.space));
                }
            }
            found
        };

        let pending = PendingEmbedder {
            name: self.embedder.model_name().to_string(),
            dim: self.embedder.dim(),
        };
        let neural = self.embedder.is_neural();

        for item in hashed {
            if existing.contains(&import_key(&item.hash, &item.space)) {
                report.skipped_unchanged += 1;
                continue;
            }
            let embedder: &dyn Embedder = if neural {
                &pending
            } else {
                self.embedder.as_ref()
            };
            let prepared = match vault::prepare_import_offline(&self.paths, embedder, &item) {
                Ok(prepared) => prepared,
                Err(err) => {
                    report.failed += 1;
                    report
                        .errors
                        .push(format!("{}: {err}", item.path.display()));
                    continue;
                }
            };
            let mut tags = prepared.record.tags.clone();
            for tag in extract_inline_tags(&prepared.body) {
                if !tags.iter().any(|existing| existing == &tag) {
                    tags.push(tag);
                }
            }
            let wikilinks = extract_wikilinks(&prepared.body);
            let outcome: KoraResult<Option<String>> = (|| {
                let conn = self.lock()?;
                if vault::hash_exists_in_space(&conn, &item.hash, &item.space)? {
                    return Ok(None);
                }
                vault::commit_prepared_import(&conn, &prepared)?;
                if let Err(err) = sync_document_graph(
                    &conn,
                    &prepared.record.id,
                    &prepared.record.space,
                    &prepared.record.title,
                    &prepared.body,
                    &tags,
                    &wikilinks,
                ) {
                    eprintln!(
                        "kora-core: graph sync after import of {} failed: {err}",
                        prepared.record.id
                    );
                }
                Ok(Some(prepared.record.id.clone()))
            })();
            match outcome {
                Ok(None) => {
                    report.skipped_unchanged += 1;
                    let _ = std::fs::remove_file(&prepared.note_path);
                }
                Ok(Some(id)) => {
                    report.imported += 1;
                    report.doc_ids.push(id);
                }
                Err(err) => {
                    report.failed += 1;
                    report
                        .errors
                        .push(format!("{}: {err}", item.path.display()));
                    let _ = std::fs::remove_file(&prepared.note_path);
                }
            }
        }
        Ok(report)
    }

    pub fn create_note(&self, input: &NoteInput) -> KoraResult<NoteRecord> {
        for _ in 0..4 {
            let prepared = vault::prepare_create_note(&self.paths, self.embedder.as_ref(), input)?;
            let outcome = {
                let conn = self.lock()?;
                match vault::commit_prepared_insert(&conn, &prepared) {
                    Ok(()) => {
                        self.attach_prepared(&conn, &prepared.record, &prepared.body)?;
                        Ok(Some(prepared.record.clone()))
                    }
                    Err(err) if err.is_constraint() => Ok(None),
                    Err(err) => Err(err),
                }
            };
            match outcome {
                Ok(Some(record)) => return Ok(record),
                Ok(None) => vault::restore_prepared_file(&prepared),
                Err(err) => {
                    vault::restore_prepared_file(&prepared);
                    return Err(err);
                }
            }
        }
        Err(KoraError::invalid("could not allocate a note id"))
    }

    pub fn update_note(&self, id: &str, input: &NoteInput) -> KoraResult<NoteRecord> {
        let existing = {
            let conn = self.lock()?;
            vault::fetch_record(&conn, id)?
                .ok_or_else(|| KoraError::NotFound { id: id.to_string() })?
        };
        let prepared =
            vault::prepare_update_note(&self.paths, self.embedder.as_ref(), &existing, input)?;
        let result = {
            let conn = self.lock()?;
            match vault::commit_prepared_update(&conn, &prepared) {
                Ok(()) => {
                    self.attach_prepared(&conn, &prepared.record, &prepared.body)?;
                    Ok(prepared.record.clone())
                }
                Err(err) => Err(err),
            }
        };
        if result.is_err() {
            vault::restore_prepared_file(&prepared);
        }
        result
    }

    pub fn get_note(&self, id: &str) -> KoraResult<NoteDetail> {
        let meta = {
            let conn = self.lock()?;
            vault::fetch_record(&conn, id)?
                .ok_or_else(|| KoraError::NotFound { id: id.to_string() })?
        };
        let mut detail = vault::load_note_detail(&self.paths, meta)?;
        let conn = self.lock()?;
        vault::enrich_note_detail(&conn, &mut detail)?;
        Ok(detail)
    }

    pub fn find_note_by_title(&self, title: &str) -> KoraResult<Option<NoteRecord>> {
        let conn = self.lock()?;
        vault::find_note_by_title(&conn, title)
    }

    pub fn append_to_note(&self, doc_id: &str, addition: &str) -> KoraResult<NoteDetail> {
        let existing = self.get_note(doc_id)?;
        let addition = addition.trim();
        if addition.is_empty() {
            return Err(KoraError::invalid("append text is empty"));
        }
        let body = if existing.body.trim().is_empty() {
            addition.to_string()
        } else {
            format!("{}\n\n{addition}", existing.body.trim_end())
        };
        self.update_note(
            doc_id,
            &NoteInput {
                title: existing.meta.title,
                body,
                space: existing.meta.space,
                tags: existing.meta.tags,
                source: existing.meta.source,
            },
        )?;
        self.get_note(doc_id)
    }

    pub fn set_voice_meta(
        &self,
        doc_id: &str,
        input: &VoiceNoteMetaInput,
    ) -> KoraResult<VoiceNoteMeta> {
        let conn = self.lock()?;
        vault::set_voice_meta(&conn, doc_id, input)
    }

    pub fn get_voice_meta(&self, doc_id: &str) -> KoraResult<Option<VoiceNoteMeta>> {
        let conn = self.lock()?;
        vault::get_voice_meta(&conn, doc_id)
    }

    pub fn mark_voice_feedback_sent(&self, doc_id: &str) -> KoraResult<()> {
        let conn = self.lock()?;
        vault::mark_voice_feedback_sent(&conn, doc_id)
    }

    pub fn get_backlinks(&self, doc_id: &str) -> KoraResult<Vec<BacklinkRef>> {
        let conn = self.lock()?;
        get_backlinks(&conn, doc_id)
    }

    pub fn suggest_wikilinks(
        &self,
        doc_id: Option<&str>,
        body: &str,
        limit: usize,
    ) -> KoraResult<Vec<WikilinkSuggestion>> {
        let conn = self.lock()?;
        suggest_wikilinks(&conn, doc_id, body, limit)
    }

    pub fn list_notes(
        &self,
        space_filter: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> KoraResult<Vec<NoteRecord>> {
        let conn = self.lock()?;
        list_notes(&conn, space_filter, limit, offset)
    }

    pub fn delete_note(&self, id: &str) -> KoraResult<()> {
        let conn = self.lock()?;
        vault::delete_note(&conn, &self.paths, id)?;
        unlink_target(&conn, "doc", id)
    }

    pub fn list_spaces(&self) -> KoraResult<Vec<SpaceSummary>> {
        let conn = self.lock()?;
        list_spaces(&conn)
    }

    pub fn ingest_file(
        &self,
        src_path: &Path,
        space: &str,
        title_override: Option<&str>,
    ) -> KoraResult<NoteRecord> {
        let hashed = vault::hash_ingest_file(src_path, space, title_override)?;
        {
            let conn = self.lock()?;
            if let Some(existing) = vault::find_file_by_hash(&conn, &hashed.hash)? {
                return Ok(existing);
            }
        }
        let prepared = vault::prepare_ingest_file(&self.paths, self.embedder.as_ref(), &hashed)?;
        let result = {
            let conn = self.lock()?;
            if let Some(existing) = vault::find_file_by_hash(&conn, &hashed.hash)? {
                Ok(existing)
            } else {
                vault::commit_prepared_insert(&conn, &prepared)?;
                self.attach_prepared(&conn, &prepared.record, &prepared.body)?;
                Ok(prepared.record.clone())
            }
        };
        match &result {
            Ok(record) if record.id == prepared.record.id => {}
            _ => vault::restore_prepared_file(&prepared),
        }
        result
    }

    pub fn reindex_document(&self, doc_id: &str) -> KoraResult<()> {
        let record = {
            let conn = self.lock()?;
            vault::fetch_record(&conn, doc_id)?.ok_or_else(|| KoraError::NotFound {
                id: doc_id.to_string(),
            })?
        };
        let (body, plan) =
            vault::plan_document_reindex(&self.paths, self.embedder.as_ref(), &record)?;
        let conn = self.lock()?;
        vault::commit_chunk_plan(&conn, &record, &plan)?;
        self.attach_prepared(&conn, &record, &body)?;
        Ok(())
    }

    fn attach_prepared(
        &self,
        conn: &Connection,
        record: &NoteRecord,
        body: &str,
    ) -> KoraResult<()> {
        let mut tags = record.tags.clone();
        for tag in extract_inline_tags(body) {
            if !tags.iter().any(|existing| existing == &tag) {
                tags.push(tag);
            }
        }
        sync_document_graph(
            conn,
            &record.id,
            &record.space,
            &record.title,
            body,
            &tags,
            &extract_wikilinks(body),
        )?;
        Ok(())
    }
}

fn import_key(hash: &str, space: &str) -> String {
    format!("{hash}\u{1f}{space}")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn status_stays_responsive_while_ingest_embeds() {
        use std::sync::Barrier;
        use std::time::{Duration, Instant};

        struct SlowEmb {
            started: Arc<Barrier>,
            dim: usize,
        }
        impl Embedder for SlowEmb {
            fn model_name(&self) -> &str {
                "slow-onnx"
            }
            fn dim(&self) -> usize {
                self.dim
            }
            fn embed(&self, text: &str) -> Vec<f32> {
                self.embed_batch(&[text]).into_iter().next().unwrap()
            }
            fn embed_batch(&self, texts: &[&str]) -> Vec<Vec<f32>> {
                self.started.wait();
                std::thread::sleep(Duration::from_millis(250));
                texts
                    .iter()
                    .map(|text| {
                        let mut vector = vec![0.0f32; self.dim];
                        if self.dim > 0 {
                            vector[0] = (text.len() as f32) + 1.0;
                            crate::embedder::l2_normalize(&mut vector);
                        }
                        vector
                    })
                    .collect()
            }
            fn is_neural(&self) -> bool {
                true
            }
        }

        let dir = tempfile::TempDir::new().expect("tempdir");
        let started = Arc::new(Barrier::new(2));
        let engine = Arc::new(
            KoraEngine::open(
                Some(dir.path()),
                Box::new(SlowEmb {
                    started: Arc::clone(&started),
                    dim: 16,
                }),
            )
            .expect("open"),
        );
        let src = dir.path().join("ingest.txt");
        std::fs::write(&src, "MAPPO UAV trajectory planning notes").expect("src");
        let worker = Arc::clone(&engine);
        let handle = std::thread::spawn(move || worker.ingest_file(&src, "general", None));
        started.wait();
        let t0 = Instant::now();
        engine.status().expect("status");
        let elapsed = t0.elapsed();
        assert!(
            elapsed < Duration::from_millis(120),
            "status blocked for {elapsed:?} during ingest embed"
        );
        handle.join().expect("join").expect("ingest");
    }
}
