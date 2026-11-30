use std::path::{Path, PathBuf};

use crate::Error;

/// Root of a PKB vault (`$DSH_HOME/pkb` or `<project>/.pkb`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    /// Global vault under `<dsh_home>/pkb`.
    pub fn global(dsh_home: impl AsRef<Path>) -> Self {
        Self {
            root: dsh_home.as_ref().join("pkb"),
        }
    }

    /// Project vault under `<project_root>/.pkb`.
    pub fn project(project_root: impl AsRef<Path>) -> Self {
        Self {
            root: project_root.as_ref().join(".pkb"),
        }
    }

    pub fn originals(&self) -> PathBuf {
        self.root.join("originals")
    }

    pub fn notes(&self) -> PathBuf {
        self.root.join("notes")
    }

    pub fn inbox(&self) -> PathBuf {
        self.root.join("inbox")
    }

    pub fn index_dir(&self) -> PathBuf {
        self.root.join("index")
    }

    pub fn catalog_db(&self) -> PathBuf {
        self.index_dir().join("catalog.sqlite")
    }

    pub fn tantivy_dir(&self) -> PathBuf {
        self.index_dir().join("tantivy")
    }

    /// Create `originals/`, `notes/`, `inbox/`, and `index/` under the vault root.
    pub fn ensure_layout(&self) -> Result<(), Error> {
        for dir in [
            self.root.clone(),
            self.originals(),
            self.notes(),
            self.inbox(),
            self.index_dir(),
        ] {
            std::fs::create_dir_all(&dir).map_err(|source| Error::io(&dir, source))?;
        }
        Ok(())
    }
}
