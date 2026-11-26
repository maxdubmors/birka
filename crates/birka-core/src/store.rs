use std::{
    ffi::OsStr,
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde::{Serialize, Serializer};
use uuid::Uuid;

use crate::{
    Error, ErrorCode, Issue, ProjectOverride, Result,
    binding::migrate_v1,
    config::RootRule,
    event::Event,
    filesystem::Filesystem,
    issue::{IssueKey, PROJECT_ISSUES},
    project::resolve_project,
};

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct StoreInfo {
    /// JSON uses a string for UTF-8 paths and an array of bytes for other Unix paths.
    #[serde(serialize_with = "serialize_path")]
    #[schemars(with = "PathJson")]
    pub path: PathBuf,
    pub user_version: u32,
    /// Logical database size in bytes, including committed pages still in the WAL.
    pub size_bytes: i64,
}

/// The schema of [`serialize_path`].
#[derive(schemars::JsonSchema)]
#[serde(untagged)]
#[expect(dead_code, reason = "describes the JSON shape only")]
pub(crate) enum PathJson {
    Text(String),
    Bytes(Vec<u8>),
}

pub(crate) fn serialize_path<S: Serializer>(
    path: &Path,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    match path.to_str() {
        Some(text) => serializer.serialize_str(text),
        None => serializer.serialize_bytes(path.as_os_str().as_bytes()),
    }
}

pub struct Store {
    pub(crate) conn: Connection,
    pub(crate) root_rules: Vec<RootRule>,
}

const SCHEMA_VERSION: u32 = 2;
const MIN_SQLITE_VERSION: i32 = 3_051_003;

/// How long a command waits for another writer. Test builds accept
/// `BIRKA_TEST_BUSY_TIMEOUT_MS`, so a `busy` scenario fails at once instead of
/// spending its deadline on the wait.
fn busy_timeout() -> Duration {
    #[cfg(feature = "testing")]
    if let Some(ms) = std::env::var("BIRKA_TEST_BUSY_TIMEOUT_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
    {
        return Duration::from_millis(ms);
    }
    Duration::from_secs(5)
}

impl Store {
    /// Opens a connection to the Store, initializing a new Store if necessary.
    ///
    /// # Errors
    /// Returns an error if the directory or SQLite Store cannot be opened or configured.
    pub fn open(dir: &Path) -> Result<Self> {
        Self::open_with_roots(dir, Vec::new())
    }

    /// Opens the Store using these rules for repository discovery, including legacy bindings.
    ///
    /// # Errors
    /// Returns the same errors as [`Self::open`].
    pub fn open_with_roots(dir: &Path, rules: Vec<RootRule>) -> Result<Self> {
        Self::open_with(
            dir,
            rules,
            rusqlite::version_number(),
            crate::filesystem::classify,
        )
    }

    fn open_with(
        dir: &Path,
        rules: Vec<RootRule>,
        sqlite_version: i32,
        classify_fs: impl Fn(&Path) -> std::io::Result<Filesystem>,
    ) -> Result<Self> {
        if sqlite_version < MIN_SQLITE_VERSION {
            return Err(Error::new(
                ErrorCode::SqliteUnsupported,
                "Opening the Store requires SQLite 3.51.3 or newer.",
            )
            .with_hint(
                "Run birka version to see the loaded SQLite version and how to update birka.",
            ));
        }
        let path = crate::filesystem::prepare_store_path(dir, classify_fs)?;
        let mut conn = Connection::open(path)?;
        let timeout = busy_timeout();
        conn.busy_timeout(timeout)?;
        // Check before enabling WAL: a newer binary owns the journal mode of its Store.
        let version = supported_schema_version(&conn)?;
        enable_wal(&mut conn, timeout)?;
        conn.execute_batch("PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON;")?;
        if version < SCHEMA_VERSION {
            if version > 0 {
                backup(&conn, dir, version)?;
            }
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            // Another process may have migrated the Store while we waited for the lock.
            match supported_schema_version(&tx)? {
                0 => tx.execute_batch(include_str!("schema.sql"))?,
                1 => migrate_v1(&tx, &rules)?,
                _ => (),
            }
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        Ok(Self {
            conn,
            root_rules: rules,
        })
    }

    pub(crate) fn transaction(&self, behavior: TransactionBehavior) -> Result<Transaction<'_>> {
        // Pin the schema check to the same snapshot or write lock as the operation.
        let tx = Transaction::new_unchecked(&self.conn, behavior)?;
        supported_schema_version(&tx)?;
        Ok(tx)
    }

    /// Describes the open Store as seen by SQLite.
    ///
    /// # Errors
    /// Returns an error if SQLite cannot read the database metadata.
    pub fn info(&self) -> Result<StoreInfo> {
        Ok(self.conn.query_row(
            "SELECT file, user_version, page_count * page_size
             FROM pragma_database_list, pragma_user_version, pragma_page_count, pragma_page_size
             WHERE name = 'main'",
            [],
            |row| {
                Ok(StoreInfo {
                    path: PathBuf::from(OsStr::from_bytes(row.get_ref(0)?.as_bytes()?)),
                    user_version: row.get(1)?,
                    size_bytes: row.get(2)?,
                })
            },
        )?)
    }

    /// Rebuilds the projection from the event log and returns the number of events replayed.
    ///
    /// # Errors
    /// Returns an error and rolls back if any event or restored reference is invalid.
    pub fn rebuild(&mut self) -> Result<u64> {
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        // Bindings keep their foreign keys while their target Projects are recreated.
        tx.execute_batch(
            "PRAGMA defer_foreign_keys = ON;
             DELETE FROM issues;
             DELETE FROM projects;",
        )?;
        let replayed = Event::replay(&tx)?;
        tx.commit()
            .map_err(|e| Error::from(e).context("Cannot commit the rebuilt Store."))?;
        Ok(replayed)
    }

    /// Reads all projected Projects in name order.
    ///
    /// # Errors
    /// Returns an error if the projection cannot be read.
    pub fn projects(&self) -> Result<Vec<Project>> {
        let mut select = self
            .conn
            .prepare("SELECT id, name FROM projects ORDER BY name")?;
        Ok(select
            .query_map([], |row| {
                Ok(Project {
                    id: row.get(0)?,
                    name: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Reads all projected Issues in a Project in number order.
    ///
    /// # Errors
    /// Returns an error if the projection cannot be read.
    pub fn issues(&self, project: Uuid) -> Result<Vec<Issue>> {
        let mut select = self
            .conn
            .prepare(&format!("{PROJECT_ISSUES} ORDER BY number"))?;
        Ok(select
            .query_map([project], Issue::from_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Allocates the next number in this Project and records the Issue.
    ///
    /// # Errors
    /// Returns an error for an empty title, a title with control characters or if the Store cannot commit.
    pub fn create(
        &mut self,
        project: Uuid,
        actor: &str,
        title: String,
        body: String,
    ) -> Result<Issue> {
        // Control characters would also let a title rewrite the reader's terminal.
        if title.trim().is_empty() || title.contains(char::is_control) {
            return Err(Error::new(
                ErrorCode::Invalid,
                "An Issue title must be a nonempty, single line without control characters.",
            ));
        }
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        let number = tx.query_row(
            "SELECT COALESCE(MAX(number), 0) + 1 FROM issues WHERE project_id = ?1",
            [project],
            |r| r.get(0),
        )?;
        let id = Uuid::now_v7();
        Event::IssueCreated {
            id,
            number,
            title,
            body,
        }
        .record(&tx, project, actor)?;
        let issue = IssueKey::Id(id).lookup(&tx, project)?;
        tx.commit()?;
        Ok(issue)
    }

    /// Reads an Issue. A Project-qualified number selects its own Project.
    ///
    /// # Errors
    /// Returns an error for malformed references, an unknown Project or a missing Issue.
    pub fn view(&self, cwd: &Path, project: Option<&str>, reference: &str) -> Result<Issue> {
        let (qualified, key) = IssueKey::parse(reference)?;
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        let explicit = ProjectOverride::select(qualified.or(project), None);
        let project = resolve_project(&tx, cwd, explicit, &self.root_rules)?
            .project
            .id;
        key.lookup(&tx, project)
    }
}

/// ADR 0002: copy the Store aside before any forward migration. Concurrent
/// openers may each write a copy, so the name includes the process.
fn backup(conn: &Connection, dir: &Path, version: u32) -> Result<()> {
    let backups = dir.join("backups");
    fs::create_dir_all(&backups)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let file = backups.join(format!("birka-v{version}-{stamp}-{}.db", process::id()));
    // SQLite takes the file name as text.
    let file = file.to_str().ok_or_else(|| {
        Error::new(
            ErrorCode::Invalid,
            "Cannot back up a Store whose path is not UTF-8.",
        )
        .with_hint("Set BIRKA_DATA_DIR to a UTF-8 path.")
    })?;
    conn.execute("VACUUM INTO ?1", [file])?;
    Ok(())
}

fn supported_schema_version(conn: &Connection) -> Result<u32> {
    let version: u32 = conn.pragma_query_one(None, "user_version")?;
    if version > SCHEMA_VERSION {
        return Err(Error::new(
            ErrorCode::Invalid,
            format!("Store schema version {version} is newer than the supported version {SCHEMA_VERSION}."),
        )
        .with_hint("Update birka through your installation channel. Run birka version for instructions."));
    }
    Ok(version)
}

fn enable_wal(conn: &mut Connection, timeout: Duration) -> Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        conn.busy_timeout(deadline.saturating_duration_since(Instant::now()))?;
        match conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0)) {
            Ok(mode) if mode == "wal" => {
                conn.busy_timeout(timeout)?;
                return Ok(());
            }
            Ok(_) => {
                return Err(Error::new(
                    ErrorCode::Internal,
                    "The Store requires SQLite WAL mode.",
                ));
            }
            Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) => {
                let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                    return Err(e.into());
                };
                // Two first openers can both hold a read lock. SQLite fails the WAL
                // upgrade immediately to break the deadlock. With the statement
                // released, wait for the other opener through SQLite's busy handler.
                conn.busy_timeout(remaining)?;
                conn.transaction_with_behavior(TransactionBehavior::Exclusive)?
                    .commit()?;
            }
            Err(e) => return Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Filesystem, Store};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn an_open_store_refuses_operations_after_another_connection_upgrades_it() -> TestResult {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("store");
        let mut store = Store::open(&dir)?;
        let project = store.init(root.path(), Some("Test"), "actor")?;
        store.create(project.id, "actor", "First".into(), String::new())?;
        let newer = rusqlite::Connection::open(dir.join("birka.db"))?;
        newer.pragma_update(None, "user_version", 3)?;

        for error in [
            store
                .create(project.id, "actor", "Late".into(), String::new())
                .err(),
            store.init(&dir, Some("Late"), "actor").err(),
            store.view(root.path(), None, "1").err(),
            store.project(root.path(), None).err(),
            store.rebuild().err(),
        ] {
            let error = error.ok_or("an operation used the newer Store schema")?;
            assert_eq!(error.code, crate::ErrorCode::Invalid);
            assert!(error.message.contains("schema version 3"));
        }
        Ok(())
    }

    #[test]
    fn a_store_on_a_network_filesystem_is_refused_before_creation() -> TestResult {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("missing/store");
        for refused in [Filesystem::Network, Filesystem::Unverified] {
            let error = Store::open_with(&dir, Vec::new(), 3_051_003, |path| {
                Ok(if path == root.path() {
                    refused
                } else {
                    Filesystem::Local
                })
            })
            .err()
            .ok_or("opened on a filesystem that may be remote")?;
            assert_eq!(error.code, crate::ErrorCode::Invalid);
            assert!(
                error
                    .hint
                    .as_deref()
                    .is_some_and(|hint| hint.contains("BIRKA_DATA_DIR"))
            );
            assert!(!dir.exists());
        }
        Ok(())
    }

    #[test]
    fn a_local_directory_cannot_hide_a_database_on_a_network_mount() -> TestResult {
        let root = tempfile::tempdir()?;
        let remote_db = root.path().join("remote.db");
        std::fs::write(&remote_db, b"existing Store")?;
        std::os::unix::fs::symlink(&remote_db, root.path().join("birka.db"))?;
        let remote_db = remote_db.canonicalize()?;
        let error = Store::open_with(root.path(), Vec::new(), 3_051_003, |path| {
            Ok(if path.canonicalize()? == remote_db {
                Filesystem::Network
            } else {
                Filesystem::Local
            })
        })
        .err()
        .ok_or("opened a remote database")?;
        assert_eq!(error.code, crate::ErrorCode::Invalid);
        assert!(
            error
                .hint
                .as_deref()
                .is_some_and(|hint| hint.contains("BIRKA_DATA_DIR"))
        );
        assert_eq!(std::fs::read(remote_db)?, b"existing Store");
        Ok(())
    }

    #[test]
    fn sqlite_must_be_at_least_3_51_3_to_open_the_store() -> TestResult {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("store");
        let error = Store::open_with(&dir, Vec::new(), 3_051_002, |_| Ok(Filesystem::Local))
            .err()
            .ok_or("opened with old SQLite")?;
        assert_eq!(serde_json::to_value(error.code)?, "sqlite_unsupported");
        assert_eq!(error.code as u8, 11);
        assert!(
            error
                .hint
                .as_deref()
                .is_some_and(|hint| hint.contains("birka version"))
        );
        assert!(!dir.exists());
        Store::open_with(&dir, Vec::new(), 3_051_003, |_| Ok(Filesystem::Local))?;
        Ok(())
    }

    #[test]
    fn open_switches_a_new_store_to_wal() -> TestResult {
        let root = tempfile::tempdir()?;
        let store = Store::open(&root.path().join("store"))?;
        let mode: String = store.conn.pragma_query_one(None, "journal_mode")?;
        assert_eq!(mode, "wal");
        Ok(())
    }
}
