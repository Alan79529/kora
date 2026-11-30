use std::path::Path;

use crate::index::Hit;
use crate::knowledge::{Document, IngestKind, Knowledge};
use crate::memory::{Memory, RememberRequest, Scope, Store};
use crate::paths::Paths;
use crate::Error;

/// Combined vault engine used by the JSON-RPC sidecar.
pub struct Engine {
    paths: Paths,
    memory: Store,
    knowledge: Knowledge,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Status {
    pub ok: bool,
    pub root: String,
    pub ready: bool,
}

impl Engine {
    pub fn open(paths: Paths) -> Result<Self, Error> {
        paths.ensure_layout()?;
        Ok(Self {
            memory: Store::open(&paths)?,
            knowledge: Knowledge::open(&paths)?,
            paths,
        })
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn status(&self) -> Status {
        Status {
            ok: true,
            root: self.paths.root.display().to_string(),
            ready: self.paths.index_dir().is_dir(),
        }
    }

    pub fn remember(&self, request: RememberRequest) -> Result<Memory, Error> {
        self.memory.remember(request)
    }

    pub fn list_memory(&self, scope: Option<Scope>) -> Result<Vec<Memory>, Error> {
        self.memory.list_memory(scope)
    }

    pub fn memory_digest(&self, budget_chars: usize) -> Result<String, Error> {
        self.memory.memory_digest(budget_chars)
    }

    pub fn set_pin(&self, id: &str, pinned: bool) -> Result<(), Error> {
        self.memory.set_pin(id, pinned)
    }

    pub fn ingest(&self, source: &Path, kind: IngestKind) -> Result<Document, Error> {
        self.knowledge.ingest(source, kind)
    }

    pub fn list_documents(&self) -> Result<Vec<Document>, Error> {
        self.knowledge.list_documents()
    }

    pub fn search(&self, query: &str) -> Result<Vec<Hit>, Error> {
        self.knowledge.search(query)
    }

    pub fn read(&self, path: &str) -> Result<String, Error> {
        self.knowledge.read(path)
    }
}
