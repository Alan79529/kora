use std::path::{Path, PathBuf};

use rusqlite::params;
use uuid::Uuid;

use crate::db::Catalog;
use crate::index::{path_to_utf8, sha256_hex, SearchIndex};
use crate::paths::Paths;
use crate::Error;

pub use crate::index::Hit;

/// Whether an ingested file is a human note or an uploaded original.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IngestKind {
    Note,
    Original,
}

impl IngestKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Original => "original",
        }
    }

    pub fn dir(self, paths: &Paths) -> PathBuf {
        match self {
            Self::Note => paths.notes(),
            Self::Original => paths.originals(),
        }
    }
}

/// Catalog row for one knowledge file.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Document {
    pub id: String,
    pub path: PathBuf,
    pub hash: String,
    pub kind: String,
    pub status: String,
    pub updated_at: i64,
}

/// Knowledge ingest, listing, and search over a vault.
pub struct Knowledge {
    paths: Paths,
    catalog: Catalog,
    index: SearchIndex,
}

impl Knowledge {
    pub fn open(paths: &Paths) -> Result<Self, Error> {
        Ok(Self {
            paths: paths.clone(),
            catalog: Catalog::open(paths)?,
            index: SearchIndex::open(paths)?,
        })
    }

    pub fn from_parts(paths: Paths, catalog: Catalog, index: SearchIndex) -> Self {
        Self {
            paths,
            catalog,
            index,
        }
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn ingest(&self, source: &Path, kind: IngestKind) -> Result<Document, Error> {
        let bytes = std::fs::read(source).map_err(|source_err| Error::io(source, source_err))?;
        let hash = sha256_hex(&bytes);
        let file_name = source.file_name().ok_or_else(|| Error::NonUtf8Path {
            path: source.to_path_buf(),
        })?;
        let dest_dir = kind.dir(&self.paths);
        std::fs::create_dir_all(&dest_dir).map_err(|err| Error::io(&dest_dir, err))?;
        let dest = dest_dir.join(file_name);
        std::fs::write(&dest, &bytes).map_err(|err| Error::io(&dest, err))?;
        let stored_path = vault_relative(&self.paths, &dest)?;
        let text_ext = is_text_extension(source);
        let utf8_body = text_ext.then(|| std::str::from_utf8(&bytes).ok()).flatten();
        let status = if utf8_body.is_some() {
            "indexed"
        } else {
            "pending_parse"
        };

        if let Some(existing) = self.document_by_path(&stored_path)? {
            let old_path = path_to_utf8(&existing.path)?;
            self.index.delete_path(old_path)?;
            self.delete_file_row(&existing.path)?;
        }

        if let Some(body) = utf8_body {
            self.index.upsert(&hash, &stored_path, body)?;
        }

        let document = Document {
            id: Uuid::new_v4().to_string(),
            path: PathBuf::from(&stored_path),
            hash,
            kind: kind.as_str().to_string(),
            status: status.to_string(),
            updated_at: unix_now()?,
        };
        self.insert_file_row(&document)?;
        Ok(document)
    }

    pub fn list_documents(&self) -> Result<Vec<Document>, Error> {
        let conn = self.catalog.connection();
        let mut stmt = conn
            .prepare(
                "SELECT id, path, hash, kind, status, updated_at
                 FROM files
                 ORDER BY updated_at DESC, path ASC",
            )
            .map_err(|source| self.catalog.sqlite_err(source))?;
        let rows = stmt
            .query_map([], map_document)
            .map_err(|source| self.catalog.sqlite_err(source))?;
        let mut docs = Vec::new();
        for row in rows {
            docs.push(row.map_err(|source| self.catalog.sqlite_err(source))?);
        }
        Ok(docs)
    }

    pub fn search(&self, query: &str) -> Result<Vec<Hit>, Error> {
        self.index.search(query)
    }

    pub fn read(&self, path: &str) -> Result<String, Error> {
        let abs = confined_vault_path(&self.paths.root, path)?;
        let bytes = std::fs::read(&abs).map_err(|source| Error::io(&abs, source))?;
        String::from_utf8(bytes).map_err(|_| Error::NotUtf8 { path: abs })
    }

    fn document_by_path(&self, path: &str) -> Result<Option<Document>, Error> {
        let conn = self.catalog.connection();
        let mut stmt = conn
            .prepare("SELECT id, path, hash, kind, status, updated_at FROM files WHERE path = ?1")
            .map_err(|source| self.catalog.sqlite_err(source))?;
        let mut rows = stmt
            .query(params![path])
            .map_err(|source| self.catalog.sqlite_err(source))?;
        match rows
            .next()
            .map_err(|source| self.catalog.sqlite_err(source))?
        {
            Some(row) => Ok(Some(
                map_document(row).map_err(|source| self.catalog.sqlite_err(source))?,
            )),
            None => Ok(None),
        }
    }

    fn delete_file_row(&self, path: &Path) -> Result<(), Error> {
        let stored = path_to_utf8(path)?;
        self.catalog
            .connection()
            .execute("DELETE FROM files WHERE path = ?1", params![stored])
            .map_err(|source| self.catalog.sqlite_err(source))?;
        Ok(())
    }

    fn insert_file_row(&self, document: &Document) -> Result<(), Error> {
        let stored = path_to_utf8(&document.path)?;
        self.catalog
            .connection()
            .execute(
                "INSERT INTO files (id, path, hash, kind, status, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    document.id,
                    stored,
                    document.hash,
                    document.kind,
                    document.status,
                    document.updated_at
                ],
            )
            .map_err(|source| self.catalog.sqlite_err(source))?;
        Ok(())
    }
}

fn map_document(row: &rusqlite::Row<'_>) -> rusqlite::Result<Document> {
    let path: String = row.get(1)?;
    Ok(Document {
        id: row.get(0)?,
        path: PathBuf::from(path),
        hash: row.get(2)?,
        kind: row.get(3)?,
        status: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

fn is_text_extension(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("md" | "txt" | "markdown")
    )
}

fn confined_vault_path(root: &Path, requested: &str) -> Result<PathBuf, Error> {
    let trimmed = requested.trim();
    let as_path = Path::new(trimmed);
    if trimmed.is_empty() || as_path.is_absolute() {
        return Err(Error::PathEscape {
            path: PathBuf::from(trimmed),
        });
    }
    for component in as_path.components() {
        match component {
            std::path::Component::Normal(_) | std::path::Component::CurDir => {}
            _ => {
                return Err(Error::PathEscape {
                    path: PathBuf::from(trimmed),
                });
            }
        }
    }
    let joined = root.join(as_path);
    let root_canon = std::fs::canonicalize(root).map_err(|source| Error::io(root, source))?;
    let file_canon = std::fs::canonicalize(&joined).map_err(|source| Error::io(&joined, source))?;
    if !file_canon.starts_with(&root_canon) {
        return Err(Error::PathEscape { path: joined });
    }
    Ok(file_canon)
}

fn vault_relative(paths: &Paths, dest: &Path) -> Result<String, Error> {
    match dest.strip_prefix(&paths.root) {
        Ok(relative) => path_to_utf8(relative).map(ToOwned::to_owned),
        Err(_) => path_to_utf8(dest).map(ToOwned::to_owned),
    }
}

fn unix_now() -> Result<i64, Error> {
    let duration = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| Error::Clock)?;
    i64::try_from(duration.as_secs()).map_err(|_| Error::Clock)
}
