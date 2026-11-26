use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fmt, fs, io,
    os::unix::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Serialize, Serializer, ser::SerializeStruct};
use uuid::Uuid;

use crate::{Error, ErrorCode, Result};

/// A directory, or a subtree shared by all checkouts of one repository.
#[derive(Debug, PartialEq, Eq)]
pub struct Binding {
    repo_key: Option<PathBuf>,
    pub(crate) path: PathBuf,
}

pub(crate) fn canonical_directory(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path)
        .ok()
        .filter(|dir| dir.is_dir())
        .ok_or_else(|| {
            Error::new(ErrorCode::Invalid, "Cannot open the binding directory.")
                .with_hint("Pass the path to an existing, accessible directory.")
        })
}

// A removed checkout has no realpath. Resolve symlinks in the surviving
// prefix, then append the missing components without touching the filesystem.
pub(crate) fn unbind_directory(path: &Path) -> Result<(PathBuf, bool)> {
    let absolute = std::path::absolute(path).map_err(|_| invalid_unbind_path())?;
    for ancestor in absolute.ancestors() {
        match ancestor.canonicalize() {
            Ok(dir) if dir.is_dir() => {
                let suffix = absolute
                    .strip_prefix(ancestor)
                    .map_err(|_| invalid_unbind_path())?;
                if suffix.as_os_str().is_empty() {
                    return Ok((dir, false));
                }
                if suffix.components().any(|c| c == Component::ParentDir) {
                    return Err(invalid_unbind_path());
                }
                return Ok((dir.join(suffix), true));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            _ => return Err(invalid_unbind_path()),
        }
    }
    Err(invalid_unbind_path())
}

fn invalid_unbind_path() -> Error {
    Error::new(ErrorCode::Invalid, "Cannot resolve the binding path.")
        .with_hint("Pass a directory or a binding shown by birka project list.")
}

impl Binding {
    fn display_path(&self) -> &Path {
        if self.path.as_os_str().is_empty() {
            Path::new(".")
        } else {
            &self.path
        }
    }

    /// A stale Git binding can be addressed exactly as listed, even for a
    /// separate Git directory. A conventional checkout also has a known path.
    pub(crate) fn matches_missing(&self, path: &Path, inferred: &Self) -> bool {
        if self == inferred {
            return true;
        }
        let Some(repo) = &self.repo_key else {
            return self.path == path;
        };
        let mut address = repo.as_os_str().to_owned();
        address.push(":");
        address.push(self.display_path());
        Path::new(&address) == path
            || (repo.file_name() == Some(OsStr::new(".git"))
                && repo
                    .parent()
                    .is_some_and(|root| root.join(&self.path) == path))
    }

    /// Discover the innermost repository of a canonical directory.
    pub(crate) fn from_directory(dir: &Path) -> Result<Self> {
        for root in dir.ancestors() {
            let marker = root.join(".git");
            let Some(metadata) = metadata_if_present(&marker)? else {
                continue;
            };
            let git_dir = if metadata.is_dir() {
                marker
            } else if metadata.is_file() {
                root.join(read_git_path(&marker, b"gitdir: ")?)
            } else {
                return Err(invalid_git());
            };
            let has_head = match fs::symlink_metadata(git_dir.join("HEAD")) {
                Ok(meta) => meta.is_file() || meta.is_symlink(),
                Err(e) if e.kind() == io::ErrorKind::NotFound => false,
                Err(_) => return Err(invalid_git()),
            };
            let common_file = git_dir.join("commondir");
            let common = match metadata_if_present(&common_file)? {
                None => git_dir,
                Some(meta) if meta.is_file() => git_dir.join(read_git_path(&common_file, b"")?),
                Some(_) => return Err(invalid_git()),
            };
            // A directory merely named .git (e.g. an empty test fixture)
            // does not mark a repository. HEAD belongs to the checkout, while
            // objects and refs belong to the common directory.
            if !(has_head && common.join("objects").is_dir() && common.join("refs").is_dir()) {
                if metadata.is_dir() {
                    continue;
                }
                return Err(invalid_git());
            }
            let common = common.canonicalize().map_err(|_| invalid_git())?;
            return Ok(Self {
                repo_key: Some(common),
                path: dir
                    .strip_prefix(root)
                    .map_err(|_| invalid_git())?
                    .to_owned(),
            });
        }
        Ok(Self::directory(dir))
    }

    pub(crate) fn directory(dir: &Path) -> Self {
        Self {
            repo_key: None,
            path: dir.to_owned(),
        }
    }

    // POSIX paths cannot contain NUL. The leading tag distinguishes structured
    // keys from the absolute paths written by the walking skeleton.
    pub(crate) fn key(&self) -> Vec<u8> {
        let path = self.path.as_os_str().as_bytes();
        match &self.repo_key {
            Some(repo) => [b"\0".as_slice(), repo.as_os_str().as_bytes(), b"\0", path].concat(),
            None => [b"\0".as_slice(), path].concat(),
        }
    }

    pub(crate) fn from_key(key: &[u8]) -> Self {
        let mut paths = key
            .strip_prefix(b"\0")
            .unwrap_or(key)
            .splitn(2, |b| *b == 0)
            .map(|part| PathBuf::from(OsStr::from_bytes(part)));
        let first = paths.next().unwrap_or_default();
        match paths.next() {
            Some(path) => Self {
                repo_key: Some(first),
                path,
            },
            None => Self {
                repo_key: None,
                path: first,
            },
        }
    }
}

pub(crate) fn has_directory_keys(conn: &Connection) -> Result<bool> {
    // All old keys start with '/'. This is an indexed range, including on an empty Store.
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM bindings WHERE path >= X'2F')",
        [],
        |r| r.get::<_, bool>(0),
    )?)
}

/// Adopt the walking skeleton's absolute paths without changing the schema or
/// recording machine-local paths in the event log.
pub(crate) fn adopt_directory_keys(tx: &Transaction<'_>) -> Result<()> {
    let mut groups = BTreeMap::new();
    {
        let mut stmt = tx.prepare("SELECT path, project_id FROM bindings WHERE path >= X'2F'")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let old: Vec<u8> = row.get(0)?;
            let owner: Uuid = row.get(1)?;
            let path = Path::new(OsStr::from_bytes(&old));
            let Ok(binding) =
                canonical_directory(path).and_then(|dir| Binding::from_directory(&dir))
            else {
                // It may be a temporarily unmounted checkout. Keep its original key.
                continue;
            };
            groups
                .entry(binding.key())
                .or_insert_with(Vec::new)
                .push((old, owner));
        }
    }
    for (key, entries) in groups {
        let existing: Option<Uuid> = tx
            .query_row(
                "SELECT project_id FROM bindings WHERE path = ?1",
                [&key],
                |r| r.get(0),
            )
            .optional()?;
        // Two old worktrees could have different owners. Preserve their local
        // paths so the user can explicitly bind the shared subtree to either.
        let owner = existing.or_else(|| entries.first().map(|(_, id)| *id));
        let ambiguous = entries.iter().any(|(_, id)| Some(*id) != owner);
        for (old, id) in entries {
            let destination = if ambiguous {
                Binding::directory(Path::new(OsStr::from_bytes(&old))).key()
            } else {
                key.clone()
            };
            tx.execute("INSERT INTO bindings (path, project_id) VALUES (?1, ?2) ON CONFLICT(path) DO NOTHING", params![destination, id])?;
            tx.execute(
                "DELETE FROM bindings WHERE path = ?1
                 AND EXISTS(SELECT 1 FROM bindings WHERE path = ?2 AND project_id = ?3)",
                params![old, destination, id],
            )?;
        }
    }
    Ok(())
}

impl Serialize for Binding {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_struct("Binding", 2)?;
        fields.serialize_field(
            "repo_key",
            &self.repo_key.as_ref().map(|p| p.to_string_lossy()),
        )?;
        fields.serialize_field("path", &self.display_path().to_string_lossy())?;
        fields.end()
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(repo_key) = &self.repo_key {
            write!(f, "{}:", repo_key.to_string_lossy().escape_debug())?;
        }
        write!(
            f,
            "{}",
            self.display_path().to_string_lossy().escape_debug()
        )
    }
}

fn invalid_git() -> Error {
    Error::new(
        ErrorCode::Invalid,
        "Cannot read this checkout's Git metadata.",
    )
    .with_hint("Check the .git and commondir paths or select a Project with --project.")
}

fn metadata_if_present(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_symlink() => fs::metadata(path).map(Some).map_err(|_| invalid_git()),
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(invalid_git()),
    }
}

fn read_git_path(file: &Path, prefix: &[u8]) -> Result<PathBuf> {
    let bytes = fs::read(file).map_err(|_| invalid_git())?;
    let path = bytes.strip_prefix(prefix).ok_or_else(invalid_git)?;
    let path = path.strip_suffix(b"\n").unwrap_or(path);
    let path = path.strip_suffix(b"\r").unwrap_or(path);
    if path.is_empty() {
        return Err(invalid_git());
    }
    Ok(PathBuf::from(OsStr::from_bytes(path)))
}
