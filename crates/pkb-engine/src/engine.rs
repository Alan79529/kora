use std::path::Path;

use crate::glossary::{self, DomainGlossary};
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

    /// Budgeted domain terms from pinned memories, other memories, then indexed notes.
    pub fn domain_glossary(&self, budget_tokens: usize) -> Result<DomainGlossary, Error> {
        if budget_tokens == 0 {
            return Ok(DomainGlossary {
                prompt: String::new(),
                terms: Vec::new(),
                estimated_tokens: 0,
                budget_tokens: 0,
            });
        }
        let mut candidates = Vec::new();
        let memories = self.list_memory(None)?;
        for memory in memories.iter().filter(|memory| memory.pinned) {
            candidates.extend(glossary::extract_terms(&memory.text));
        }
        for memory in memories
            .iter()
            .filter(|memory| !memory.pinned && memory.scope == Scope::Project)
        {
            candidates.extend(glossary::extract_terms(&memory.text));
        }
        for memory in memories
            .iter()
            .filter(|memory| !memory.pinned && memory.scope == Scope::Global)
        {
            candidates.extend(glossary::extract_terms(&memory.text));
        }
        for document in self.list_documents()? {
            if document.status != "indexed" {
                continue;
            }
            let stored = match document.path.to_str() {
                Some(path) => path.to_string(),
                None => continue,
            };
            let normalized = stored.replace('\\', "/");
            if !(normalized.starts_with("notes/") || normalized.starts_with("originals/")) {
                continue;
            }
            if let Some(stem) = document.path.file_stem().and_then(|stem| stem.to_str()) {
                if !glossary::is_hash_junk(stem) {
                    candidates.extend(glossary::extract_terms(stem));
                }
            }
            if let Ok(body) = self.read(&normalized).or_else(|_| self.read(&stored)) {
                candidates.extend(glossary::extract_terms(&body));
            }
        }
        Ok(glossary::assemble(candidates, budget_tokens))
    }

    /// Copy a snippet from an existing vault document into active memory.
    pub fn promote_to_memory(&self, path: &str, text: &str, scope: Scope) -> Result<Memory, Error> {
        self.read(path)?;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(Error::EmptyText);
        }
        self.remember(RememberRequest {
            scope,
            text: trimmed.to_string(),
            source: Some(format!("doc:{path}")),
        })
    }
}
