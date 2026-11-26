use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf},
};

use rusqlite::{Row, Transaction, params};
use serde::Serialize;
use uuid::Uuid;

use crate::{
    Error, ErrorCode, Result,
    config::{RootRule, marker_path},
};

/// A directory, or a subtree shared by all checkouts of one repository.
// JSON and its published schema both take the shape of `BindingJson`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, schemars::JsonSchema)]
#[serde(into = "BindingJson")]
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
    /// The configured repository key or Git common directory, or `None` for a plain directory.
    #[must_use]
    pub fn repo_key(&self) -> Option<&Path> {
        self.repo_key.as_deref()
    }

    /// The subtree inside the repository (`.` for its root), or the directory.
    #[must_use]
    pub fn display_path(&self) -> &Path {
        if self.path.as_os_str().is_empty() {
            Path::new(".")
        } else {
            &self.path
        }
    }

    /// The binding one level up: the parent subtree or directory.
    pub(crate) fn parent(&self) -> Option<Self> {
        Some(Self {
            repo_key: self.repo_key.clone(),
            path: self.path.parent()?.to_owned(),
        })
    }

    /// A stale binding can be addressed by its former directory or exactly as
    /// listed. The listed `repo:path` is compared both as the user typed it
    /// (a configured repository key is usually relative) and as resolved.
    /// A conventional checkout (`<root>/.git`) also has a known former path.
    pub(crate) fn matches_missing(&self, path: &Path, argument: &Path) -> bool {
        let Some(repo) = &self.repo_key else {
            return self.path == path;
        };
        let mut address = repo.as_os_str().to_owned();
        address.push(":");
        address.push(self.display_path());
        Path::new(&address) == argument
            || Path::new(&address) == path
            || (repo.file_name() == Some(OsStr::new(".git"))
                && repo
                    .parent()
                    .is_some_and(|root| root.join(&self.path) == path))
    }

    /// Discover the innermost repository of a canonical directory.
    pub(crate) fn from_directory(dir: &Path, rules: &[RootRule]) -> Result<Self> {
        for root in dir.ancestors() {
            if let Some(repo_key) = repository_at(root, rules)? {
                return Ok(Self {
                    repo_key: Some(repo_key),
                    path: dir
                        .strip_prefix(root)
                        .map_err(|_| invalid_git())?
                        .to_owned(),
                });
            }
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
pub(crate) fn migrate_v1(tx: &Transaction<'_>, rules: &[RootRule]) -> Result<()> {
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
                .and_then(|dir| Binding::from_directory(&dir, rules))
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

// Paths as text, with `.` for the root of a repository.
#[derive(Serialize, schemars::JsonSchema)]
struct BindingJson {
    repo_key: Option<String>,
    path: String,
}

impl From<Binding> for BindingJson {
    fn from(binding: Binding) -> Self {
        Self {
            path: binding.display_path().to_string_lossy().into_owned(),
            repo_key: binding.repo_key.map(|p| p.to_string_lossy().into_owned()),
        }
    }
}

fn invalid_git() -> Error {
    Error::new(
        ErrorCode::Invalid,
        "Cannot read this checkout's Git metadata.",
    )
    .with_hint("Check the .git and commondir paths or select a Project with --project.")
}

fn repository_at(root: &Path, rules: &[RootRule]) -> Result<Option<PathBuf>> {
    for rule in rules {
        let marker = root.join(marker_path(&rule.marker.value));
        let found = metadata_if_present(&marker).map_err(|e| {
            Error::library(
                ErrorCode::Invalid,
                "Cannot inspect a configured root marker.",
                e,
            )
            .with_hint("Check the marker configured in birka config.")
        })?;
        if found.is_some() {
            return Ok(Some(PathBuf::from(&rule.repo.value)));
        }
    }
    let git_metadata = |path: &Path| metadata_if_present(path).map_err(|_| invalid_git());
    let marker = root.join(".git");
    let Some(metadata) = git_metadata(&marker)? else {
        return Ok(None);
    };
    let git_dir = if metadata.is_dir() {
        marker
    } else if metadata.is_file() {
        root.join(read_git_path(&marker, b"gitdir: ")?)
    } else {
        return Err(invalid_git());
    };
    let has_head = git_metadata(&git_dir.join("HEAD"))?.is_some();
    let common_file = git_dir.join("commondir");
    let common = match git_metadata(&common_file)? {
        None => git_dir,
        Some(_) => git_dir.join(read_git_path(&common_file, b"")?),
    };
    // HEAD belongs to the checkout, objects and refs belong to the common
    // directory. An empty directory named .git is not a repository.
    if !(has_head && common.join("objects").is_dir() && common.join("refs").is_dir()) {
        return if metadata.is_dir() {
            Ok(None)
        } else {
            Err(invalid_git())
        };
    }
    common.canonicalize().map(Some).map_err(|_| invalid_git())
}

/// Follows a symlink. A dangling one is unusable rather than absent, so that a
/// broken `.git` or root marker never hands the directory over to a parent
/// binding. A file in place of a parent directory means the path is absent.
fn metadata_if_present(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
        Ok(_) => fs::metadata(path).map(Some),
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
