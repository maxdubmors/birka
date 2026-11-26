use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fmt, fs, io,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf},
};

use rusqlite::{Row, Transaction, params};
use serde::{Serialize, Serializer, ser::SerializeStruct};
use uuid::Uuid;

use crate::{Error, ErrorCode, Result};

/// A directory, or a subtree shared by all checkouts of one repository.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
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

    /// The primary key in `bindings`. An empty `repo` marks a plain directory.
    pub(crate) fn key(&self) -> [&[u8]; 2] {
        let repo = self.repo_key.as_deref().unwrap_or(Path::new(""));
        [
            repo.as_os_str().as_bytes(),
            self.path.as_os_str().as_bytes(),
        ]
    }

    /// Reads the `repo` and `path` columns starting at `first`.
    pub(crate) fn from_row(row: &Row<'_>, first: usize) -> rusqlite::Result<Self> {
        let path = |i| row.get(i).map(|b| PathBuf::from(OsString::from_vec(b)));
        let repo = path(first)?;
        Ok(Self {
            repo_key: (!repo.as_os_str().is_empty()).then_some(repo),
            path: path(first + 1)?,
        })
    }
}

/// Schema 1 stored only `realpath(cwd)`. Re-key each binding by its repository,
/// so that the other worktrees share it. Worktrees bound to different Projects
/// and checkouts that cannot be read now keep their directory: the user binds
/// the shared subtree explicitly.
pub(crate) fn migrate_v1(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "ALTER TABLE bindings RENAME TO bindings_v1;
         CREATE TABLE bindings (
             repo       BLOB NOT NULL,
             path       BLOB NOT NULL,
             project_id BLOB NOT NULL REFERENCES projects(id),
             PRIMARY KEY (repo, path)
         );",
    )?;
    let mut groups: BTreeMap<Binding, Vec<(PathBuf, Uuid)>> = BTreeMap::new();
    {
        let mut stmt = tx.prepare("SELECT path, project_id FROM bindings_v1")?;
        let rows = stmt.query_map([], |row| {
            Ok((PathBuf::from(OsString::from_vec(row.get(0)?)), row.get(1)?))
        })?;
        for row in rows {
            let (dir, owner) = row?;
            let binding = canonical_directory(&dir)
                .and_then(|dir| Binding::from_directory(&dir))
                .unwrap_or_else(|_| Binding::directory(&dir));
            groups.entry(binding).or_default().push((dir, owner));
        }
    }
    let mut insert = tx.prepare(
        "INSERT INTO bindings (repo, path, project_id) VALUES (?1, ?2, ?3)
         ON CONFLICT DO NOTHING",
    )?;
    let mut bind = |binding: &Binding, owner: &Uuid| {
        let [repo, path] = binding.key();
        insert.execute(params![repo, path, owner]).map(drop)
    };
    for (binding, entries) in &groups {
        let owner = entries.first().map(|(_, id)| id);
        match owner {
            Some(owner) if entries.iter().all(|(_, id)| id == owner) => bind(binding, owner)?,
            _ => {
                for (dir, owner) in entries {
                    bind(&Binding::directory(dir), owner)?;
                }
            }
        }
    }
    drop(insert);
    tx.execute_batch("DROP TABLE bindings_v1;")?;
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
