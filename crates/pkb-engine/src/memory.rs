use rusqlite::params;
use uuid::Uuid;

use crate::db::Catalog;
use crate::paths::Paths;
use crate::Error;

const DEFAULT_SOURCE: &str = "chat";
const DEFAULT_STATUS: &str = "active";
const TRUNCATION_MARK: &str = "\n[truncated]";

/// Memory visibility: global vault or current project vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Global,
    Project,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
        }
    }

    pub fn parse(value: &str) -> Result<Self, Error> {
        match value {
            "global" => Ok(Self::Global),
            "project" => Ok(Self::Project),
            other => Err(Error::InvalidScope {
                value: other.to_string(),
            }),
        }
    }
}

/// One durable memory row.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Memory {
    pub id: String,
    pub scope: Scope,
    pub pinned: bool,
    pub text: String,
    pub source: String,
    pub status: String,
    pub created_at: i64,
}

/// Input for inserting a memory.
#[derive(Debug, Clone)]
pub struct RememberRequest {
    pub scope: Scope,
    pub text: String,
    pub source: Option<String>,
}

/// SQLite-backed memory store.
pub struct Store {
    catalog: Catalog,
}

impl Store {
    pub fn open(paths: &Paths) -> Result<Self, Error> {
        Ok(Self {
            catalog: Catalog::open(paths)?,
        })
    }

    pub fn from_catalog(catalog: Catalog) -> Self {
        Self { catalog }
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn remember(&self, request: RememberRequest) -> Result<Memory, Error> {
        let memory = Memory {
            id: Uuid::new_v4().to_string(),
            scope: request.scope,
            pinned: false,
            text: request.text,
            source: request
                .source
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| DEFAULT_SOURCE.to_string()),
            status: DEFAULT_STATUS.to_string(),
            created_at: unix_now()?,
        };
        self.catalog
            .connection()
            .execute(
                "INSERT INTO memories (id, scope, pinned, text, source, status, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    memory.id,
                    memory.scope.as_str(),
                    i64::from(memory.pinned),
                    memory.text,
                    memory.source,
                    memory.status,
                    memory.created_at
                ],
            )
            .map_err(|source| self.catalog.sqlite_err(source))?;
        Ok(memory)
    }

    pub fn list_memory(&self, scope: Option<Scope>) -> Result<Vec<Memory>, Error> {
        let sql = if scope.is_some() {
            "SELECT id, scope, pinned, text, source, status, created_at
             FROM memories
             WHERE status = 'active' AND scope = ?1
             ORDER BY pinned DESC, created_at DESC"
        } else {
            "SELECT id, scope, pinned, text, source, status, created_at
             FROM memories
             WHERE status = 'active'
             ORDER BY pinned DESC, created_at DESC"
        };
        let conn = self.catalog.connection();
        let mut stmt = conn
            .prepare(sql)
            .map_err(|source| self.catalog.sqlite_err(source))?;
        let rows = match scope {
            Some(scope) => stmt
                .query_map(params![scope.as_str()], map_memory)
                .map_err(|source| self.catalog.sqlite_err(source))?,
            None => stmt
                .query_map([], map_memory)
                .map_err(|source| self.catalog.sqlite_err(source))?,
        };
        let mut memories = Vec::new();
        for row in rows {
            memories.push(row.map_err(|source| self.catalog.sqlite_err(source))??);
        }
        Ok(memories)
    }

    pub fn set_pin(&self, id: &str, pinned: bool) -> Result<(), Error> {
        let changed = self
            .catalog
            .connection()
            .execute(
                "UPDATE memories SET pinned = ?1 WHERE id = ?2",
                params![i64::from(pinned), id],
            )
            .map_err(|source| self.catalog.sqlite_err(source))?;
        if changed == 0 {
            return Err(Error::MemoryNotFound { id: id.to_string() });
        }
        Ok(())
    }

    /// Compile active memories into a budgeted prompt digest.
    ///
    /// Pinned rows come first (`ORDER BY pinned DESC, created_at DESC`).
    /// When the assembled text would exceed `budget_chars`, it is truncated
    /// and marked.
    pub fn memory_digest(&self, budget_chars: usize) -> Result<String, Error> {
        let memories = self.list_memory(None)?;
        let mut assembled = String::new();
        for memory in memories {
            if !assembled.is_empty() {
                assembled.push('\n');
            }
            assembled.push_str(&memory.text);
        }
        Ok(truncate_digest(&assembled, budget_chars))
    }
}

fn map_memory(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<Memory, Error>> {
    let scope: String = row.get(1)?;
    Ok(Ok(Memory {
        id: row.get(0)?,
        scope: match Scope::parse(&scope) {
            Ok(scope) => scope,
            Err(err) => return Ok(Err(err)),
        },
        pinned: row.get::<_, i64>(2)? != 0,
        text: row.get(3)?,
        source: row.get(4)?,
        status: row.get(5)?,
        created_at: row.get(6)?,
    }))
}

fn unix_now() -> Result<i64, Error> {
    let duration = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| Error::Clock)?;
    i64::try_from(duration.as_secs()).map_err(|_| Error::Clock)
}

fn truncate_digest(assembled: &str, budget_chars: usize) -> String {
    if assembled.chars().count() <= budget_chars {
        return assembled.to_string();
    }
    let mark = TRUNCATION_MARK;
    let mark_len = mark.chars().count();
    if budget_chars <= mark_len {
        return assembled.chars().take(budget_chars).collect();
    }
    let keep = budget_chars - mark_len;
    let mut out: String = assembled.chars().take(keep).collect();
    out.push_str(mark);
    out
}
