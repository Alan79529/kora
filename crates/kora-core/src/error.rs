use std::path::PathBuf;

/// Library error for storage, vault, and search operations.
#[derive(Debug, thiserror::Error)]
pub enum KoraError {
    #[error("io error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("note {id} not found")]
    NotFound { id: String },
    #[error("path escapes the vault: {path}")]
    PathEscape { path: String },
    #[error("{message}")]
    Invalid { message: String },
    #[error("unsupported file type: {ext}")]
    Unsupported { ext: String },
}

/// Result alias for [`KoraError`].
pub type KoraResult<T> = Result<T, KoraError>;

impl KoraError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid {
            message: message.into(),
        }
    }

    pub(crate) fn is_busy(&self) -> bool {
        match self {
            Self::Sqlite(err) => sqlite_is_busy(err),
            _ => false,
        }
    }

    pub(crate) fn is_constraint(&self) -> bool {
        match self {
            Self::Sqlite(rusqlite::Error::SqliteFailure(code, _)) => {
                code.code == rusqlite::ErrorCode::ConstraintViolation
            }
            _ => false,
        }
    }
}

pub(crate) fn sqlite_is_busy(err: &rusqlite::Error) -> bool {
    match err {
        rusqlite::Error::SqliteFailure(code, _) => {
            code.code == rusqlite::ErrorCode::DatabaseBusy
                || code.code == rusqlite::ErrorCode::DatabaseLocked
        }
        _ => false,
    }
}
