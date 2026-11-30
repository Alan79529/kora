use rusqlite::Connection;

use crate::paths::Paths;
use crate::Error;

const SCHEMA: &str = r"
CREATE TABLE IF NOT EXISTS memories (
  id TEXT PRIMARY KEY,
  scope TEXT NOT NULL,
  pinned INTEGER NOT NULL DEFAULT 0,
  text TEXT NOT NULL,
  source TEXT NOT NULL DEFAULT 'chat',
  status TEXT NOT NULL DEFAULT 'active',
  created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS files (
  id TEXT PRIMARY KEY,
  path TEXT NOT NULL UNIQUE,
  hash TEXT NOT NULL,
  kind TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'indexed',
  updated_at INTEGER NOT NULL
);
";

/// SQLite catalog (`index/catalog.sqlite`) for memory and knowledge metadata.
pub struct Catalog {
    path: std::path::PathBuf,
    conn: Connection,
}

impl Catalog {
    pub fn open(paths: &Paths) -> Result<Self, Error> {
        paths.ensure_layout()?;
        let path = paths.catalog_db();
        let conn = Connection::open(&path).map_err(|source| Error::sqlite(&path, source))?;
        conn.execute_batch(SCHEMA)
            .map_err(|source| Error::sqlite(&path, source))?;
        Ok(Self { path, conn })
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub(crate) fn sqlite_err(&self, source: rusqlite::Error) -> Error {
        Error::sqlite(&self.path, source)
    }
}
