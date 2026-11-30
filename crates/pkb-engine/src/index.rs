use std::path::{Path, PathBuf};

use tantivy::collector::TopDocs;
use tantivy::directory::MmapDirectory;
use tantivy::query::QueryParser;
use tantivy::schema::{Field, Schema, Value, STORED, STRING, TEXT};
use tantivy::{doc, Index, IndexReader, IndexWriter, ReloadPolicy, TantivyDocument, Term};

use crate::paths::Paths;
use crate::Error;

const WRITER_HEAP_BYTES: usize = 15_000_000;
const SEARCH_LIMIT: usize = 20;

/// One BM25 hit over ingested knowledge files.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: PathBuf,
    pub hash: String,
    pub score: f32,
}

/// Tantivy index stored under `index/tantivy/`.
pub struct SearchIndex {
    index: Index,
    reader: IndexReader,
    hash: Field,
    path: Field,
    body: Field,
}

impl SearchIndex {
    pub fn open(paths: &Paths) -> Result<Self, Error> {
        paths.ensure_layout()?;
        let dir = paths.tantivy_dir();
        std::fs::create_dir_all(&dir).map_err(|source| Error::io(&dir, source))?;

        let schema = build_schema();
        let mmap = MmapDirectory::open(&dir).map_err(index_err)?;
        let index = Index::open_or_create(mmap, schema.clone()).map_err(index_err)?;
        let hash = schema.get_field("hash").map_err(index_err)?;
        let path = schema.get_field("path").map_err(index_err)?;
        let body = schema.get_field("body").map_err(index_err)?;
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()
            .map_err(index_err)?;
        Ok(Self {
            index,
            reader,
            hash,
            path,
            body,
        })
    }

    pub fn upsert(&self, hash: &str, path: &str, body: &str) -> Result<(), Error> {
        let mut writer: IndexWriter<TantivyDocument> =
            self.index.writer(WRITER_HEAP_BYTES).map_err(index_err)?;
        writer.delete_term(Term::from_field_text(self.path, path));
        writer
            .add_document(doc!(
                self.hash => hash,
                self.path => path,
                self.body => body
            ))
            .map_err(index_err)?;
        writer.commit().map_err(index_err)?;
        self.reader.reload().map_err(index_err)?;
        Ok(())
    }

    pub fn delete_path(&self, path: &str) -> Result<(), Error> {
        let mut writer: IndexWriter<TantivyDocument> =
            self.index.writer(WRITER_HEAP_BYTES).map_err(index_err)?;
        writer.delete_term(Term::from_field_text(self.path, path));
        writer.commit().map_err(index_err)?;
        self.reader.reload().map_err(index_err)?;
        Ok(())
    }

    pub fn search(&self, query: &str) -> Result<Vec<Hit>, Error> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        self.reader.reload().map_err(index_err)?;
        let searcher = self.reader.searcher();
        let parser = QueryParser::for_index(&self.index, vec![self.body]);
        let parsed = match parser.parse_query(trimmed) {
            Ok(parsed) => parsed,
            Err(_) => return Ok(Vec::new()),
        };
        let top = searcher
            .search(&parsed, &TopDocs::with_limit(SEARCH_LIMIT))
            .map_err(index_err)?;
        let mut hits = Vec::new();
        for (score, addr) in top {
            let doc: TantivyDocument = searcher.doc(addr).map_err(index_err)?;
            let path = stored_text(&doc, self.path).unwrap_or_default();
            let hash = stored_text(&doc, self.hash).unwrap_or_default();
            hits.push(Hit {
                path: PathBuf::from(path),
                hash,
                score,
            });
        }
        Ok(hits)
    }
}

fn build_schema() -> Schema {
    let mut builder = Schema::builder();
    builder.add_text_field("hash", STRING | STORED);
    builder.add_text_field("path", STRING | STORED);
    builder.add_text_field("body", TEXT | STORED);
    builder.build()
}

fn stored_text(doc: &TantivyDocument, field: Field) -> Option<String> {
    doc.get_first(field)
        .and_then(|value| value.as_str())
        .map(ToOwned::to_owned)
}

fn index_err(err: impl std::fmt::Display) -> Error {
    Error::Index(err.to_string())
}

/// SHA-256 hex digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn path_to_utf8(path: &Path) -> Result<&str, Error> {
    path.to_str().ok_or_else(|| Error::NonUtf8Path {
        path: path.to_path_buf(),
    })
}
