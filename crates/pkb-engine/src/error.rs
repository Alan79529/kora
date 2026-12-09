use std::path::PathBuf;

/// Library errors for the PKB engine.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("sqlite error at {path}: {source}")]
    Sqlite {
        path: PathBuf,
        #[source]
        source: rusqlite::Error,
    },
    #[error("memory {id} not found")]
    MemoryNotFound { id: String },
    #[error("document {id} not found")]
    DocumentNotFound { id: String },
    #[error("invalid memory scope {value}")]
    InvalidScope { value: String },
    #[error("memory text is empty")]
    EmptyText,
    #[error("system clock is before unix epoch")]
    Clock,
    #[error("path is not utf-8: {path}")]
    NonUtf8Path { path: PathBuf },
    #[error("path escapes the vault: {path}")]
    PathEscape { path: PathBuf },
    #[error("not utf-8 text: {path}")]
    NotUtf8 { path: PathBuf },
    #[error("index error: {0}")]
    Index(String),
}

impl Error {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    pub(crate) fn sqlite(path: impl Into<PathBuf>, source: rusqlite::Error) -> Self {
        Self::Sqlite {
            path: path.into(),
            source,
        }
    }
}
