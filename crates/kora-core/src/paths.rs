use std::path::{Component, Path, PathBuf};

use crate::{KoraError, KoraResult};

/// On-disk layout for one Kora home directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KoraPaths {
    pub root: PathBuf,
    pub notes_dir: PathBuf,
    pub originals_dir: PathBuf,
    pub index_dir: PathBuf,
    pub db_path: PathBuf,
}

impl KoraPaths {
    /// Resolve the vault root.
    ///
    /// Priority: `override_root`, then `KORA_HOME`, then `D:\kora_data` when
    /// that drive exists on Windows, then the platform local data directory.
    pub fn resolve(override_root: Option<&Path>) -> KoraResult<Self> {
        let root = if let Some(root) = override_root {
            root.to_path_buf()
        } else if let Some(root) = env_path("KORA_HOME") {
            root
        } else if let Some(root) = windows_d_drive() {
            root
        } else {
            platform_data_dir()
        };
        if root.as_os_str().is_empty() {
            return Err(KoraError::invalid("kora home path is empty"));
        }
        Ok(Self::from_root(root))
    }

    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let notes_dir = root.join("notes");
        let originals_dir = root.join("originals");
        let index_dir = root.join("index");
        let db_path = index_dir.join("kora.sqlite");
        Self {
            root,
            notes_dir,
            originals_dir,
            index_dir,
            db_path,
        }
    }

    /// Create `notes/`, `originals/`, and `index/` under the vault root.
    pub fn ensure_dirs(&self) -> KoraResult<()> {
        for dir in [
            &self.root,
            &self.notes_dir,
            &self.originals_dir,
            &self.index_dir,
        ] {
            std::fs::create_dir_all(dir).map_err(|source| KoraError::io(dir, source))?;
        }
        Ok(())
    }

    /// Join `relative` onto `base`, rejecting absolute paths and `..` traversal.
    pub fn safe_child_path(base: &Path, relative: &str) -> KoraResult<PathBuf> {
        if !is_safe_relative(relative) {
            return Err(KoraError::PathEscape {
                path: relative.to_string(),
            });
        }
        let joined = base.join(relative);
        let base_norm = normalize_lex(base);
        let joined_norm = normalize_lex(&joined);
        if !joined_norm.starts_with(&base_norm) {
            return Err(KoraError::PathEscape {
                path: relative.to_string(),
            });
        }
        Ok(joined)
    }

    pub fn resolve_child(&self, relative: &str) -> KoraResult<PathBuf> {
        Self::safe_child_path(&self.root, relative)
    }

    /// `$KORA_HOME/models/embedder` — optional local ONNX weights and vocab.
    #[must_use]
    pub fn embedder_dir(&self) -> PathBuf {
        self.root.join("models").join("embedder")
    }

    /// `$KORA_HOME/models/gate` — optional local Kora-Gate System-1 ONNX controller.
    #[must_use]
    pub fn gate_dir(&self) -> PathBuf {
        self.root.join("models").join("gate")
    }
}

fn env_path(key: &str) -> Option<PathBuf> {
    let value = std::env::var_os(key)?;
    if value.is_empty() {
        None
    } else {
        Some(PathBuf::from(value))
    }
}

fn windows_d_drive() -> Option<PathBuf> {
    if cfg!(windows) && Path::new(r"D:\").is_dir() {
        Some(PathBuf::from(r"D:\kora_data"))
    } else {
        None
    }
}

fn platform_data_dir() -> PathBuf {
    if let Some(local) = env_path("LOCALAPPDATA") {
        return local.join("Kora");
    }
    if let Some(home) = env_path("HOME") {
        return home.join(".local").join("share").join("kora");
    }
    if let Some(profile) = env_path("USERPROFILE") {
        return profile.join("AppData").join("Local").join("Kora");
    }
    PathBuf::from("kora_data")
}

fn is_safe_relative(relative: &str) -> bool {
    if relative.is_empty() || relative.trim().is_empty() {
        return false;
    }
    if relative.chars().any(char::is_control) {
        return false;
    }
    let trimmed = relative.trim();
    if trimmed.starts_with(['/', '\\', '~']) {
        return false;
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return false;
    }
    let normalized = trimmed.replace('\\', "/");
    let path = Path::new(&normalized);
    if path.is_absolute() {
        return false;
    }
    let mut has_normal = false;
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                let text = part.to_string_lossy();
                if text.is_empty() || text == ".." || text.contains('\0') {
                    return false;
                }
                has_normal = true;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    has_normal
}

fn normalize_lex(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_child_rejects_traversal_and_accepts_notes() {
        let base = Path::new(r"D:\kora_data");
        assert!(KoraPaths::safe_child_path(base, r"..\Windows").is_err());
        assert!(KoraPaths::safe_child_path(base, "notes/../../secret").is_err());
        assert!(KoraPaths::safe_child_path(base, "/etc/passwd").is_err());
        assert!(KoraPaths::safe_child_path(base, r"C:\Windows\system32").is_err());
        assert!(KoraPaths::safe_child_path(base, r"\\server\share").is_err());
        assert!(KoraPaths::safe_child_path(base, "").is_err());
        let child = KoraPaths::safe_child_path(base, "notes/doc_ab12cd34.md").unwrap();
        assert!(child.ends_with("doc_ab12cd34.md"));
        assert!(normalize_lex(&child).starts_with(normalize_lex(base)));
    }

    #[test]
    fn from_root_uses_forward_layout_names() {
        let root = Path::new(r"D:\kora_data");
        let paths = KoraPaths::from_root(root);
        assert_eq!(paths.notes_dir, root.join("notes"));
        assert_eq!(paths.originals_dir, root.join("originals"));
        assert_eq!(paths.index_dir, root.join("index"));
        assert_eq!(paths.db_path, root.join("index").join("kora.sqlite"));
        assert_eq!(paths.embedder_dir(), root.join("models").join("embedder"));
        assert_eq!(paths.gate_dir(), root.join("models").join("gate"));
    }
}
