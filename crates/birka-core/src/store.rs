use std::{
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Serialize, Serializer};
use uuid::Uuid;

use crate::{
    Error, ErrorCode, Issue, Result,
    event::Event,
    filesystem::Filesystem,
    issue::{IssueKey, PROJECT_ISSUES},
};

#[derive(Debug, PartialEq, Serialize)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct StoreInfo {
    /// JSON uses a string for UTF-8 paths and an array of bytes for other Unix paths.
    #[serde(serialize_with = "serialize_path")]
    pub path: PathBuf,
    pub user_version: u32,
    /// Logical database size in bytes, including committed pages still in the WAL.
    pub size_bytes: i64,
}

fn serialize_path<S: Serializer>(
    path: &Path,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    match path.to_str() {
        Some(text) => serializer.serialize_str(text),
        None => serializer.serialize_bytes(path.as_os_str().as_bytes()),
    }
}

pub struct Store {
    conn: Connection,
}

const SCHEMA_VERSION: u32 = 1;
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
        Self::open_with(dir, rusqlite::version_number(), crate::filesystem::classify)
    }

    fn open_with(
        dir: &Path,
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
        if version == 0 {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            // Another process may have initialized the Store while we waited for the lock.
            if supported_schema_version(&tx)? == 0 {
                tx.execute_batch(include_str!("schema.sql"))?;
                tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            }
            tx.commit()?;
        }
        Ok(Self { conn })
    }

    fn transaction(&self, behavior: TransactionBehavior) -> Result<Transaction<'_>> {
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

    /// Creates a Project and binds it to the directory.
    ///
    /// # Errors
    /// Returns an error for an invalid or occupied name, an existing binding or a Store error.
    pub fn init(&mut self, cwd: &Path, name: Option<&str>, actor: &str) -> Result<Project> {
        let cwd = cwd.canonicalize()?;
        let name = name
            .or_else(|| cwd.file_name()?.to_str())
            .unwrap_or_default()
            .replace(' ', "-");
        if !(1..=64).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err(Error::new(
                ErrorCode::Invalid,
                "Project names must be 1–64 characters from A–Z, a–z, 0–9, dot, underscore or hyphen.",
            )
            .with_hint("Pass a valid name: birka init <name>."));
        }
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE name = ?1)",
            [&name],
            |r| r.get(0),
        )? {
            return Err(Error::new(
                ErrorCode::Invalid,
                format!("Project '{name}' already exists."),
            )
            .with_hint("Use birka project bind to bind an existing Project."));
        }
        let path = cwd.as_os_str().as_bytes();
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM bindings WHERE path = ?1)",
            [path],
            |r| r.get(0),
        )? {
            return Err(Error::new(
                ErrorCode::Invalid,
                "This directory is already bound to a Project.",
            ));
        }
        let id = Uuid::now_v7();
        Event::ProjectCreated { name: name.clone() }.record(&tx, id, actor)?;
        tx.execute(
            "INSERT INTO bindings (path, project_id) VALUES (?1, ?2)",
            params![path, id],
        )?;
        tx.commit()?;
        Ok(Project { id, name })
    }

    /// Resolves an explicit Project or the closest directory binding.
    ///
    /// # Errors
    /// Returns `project_not_found` for an unknown name or unbound directory.
    pub fn project(&self, cwd: &Path, name: Option<&str>) -> Result<Uuid> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        Self::resolve_project(&tx, cwd, name)
    }

    fn resolve_project(conn: &Connection, cwd: &Path, name: Option<&str>) -> Result<Uuid> {
        if let Some(name) = name {
            return conn
                .query_row(
                    "SELECT id FROM projects WHERE name = ?1",
                    [name.replace(' ', "-")],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(|| {
                    Error::new(
                        ErrorCode::ProjectNotFound,
                        format!("Project '{name}' not found."),
                    )
                    .with_hint("Check the Project name or run birka init.")
                });
        }
        let path = cwd.canonicalize()?;
        let mut lookup = conn.prepare("SELECT project_id FROM bindings WHERE path = ?1")?;
        for ancestor in path.ancestors() {
            if let Some(id) = lookup
                .query_row([ancestor.as_os_str().as_bytes()], |r| r.get(0))
                .optional()?
            {
                return Ok(id);
            }
        }
        Err(Error::new(
            ErrorCode::ProjectNotFound,
            "No Project is bound to this directory.",
        )
        .with_hint("Run birka init or select a Project with --project."))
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
        let project = Self::resolve_project(&tx, cwd, qualified.or(project))?;
        key.lookup(&tx, project)
    }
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
        newer.pragma_update(None, "user_version", 2)?;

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
            assert!(error.message.contains("schema version 2"));
        }
        Ok(())
    }

    #[test]
    fn a_store_on_a_network_filesystem_is_refused_before_creation() -> TestResult {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("missing/store");
        for refused in [Filesystem::Network, Filesystem::Unverified] {
            let error = Store::open_with(&dir, 3_051_003, |path| {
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
        let error = Store::open_with(root.path(), 3_051_003, |path| {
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
        let error = Store::open_with(&dir, 3_051_002, |_| Ok(Filesystem::Local))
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
        Store::open_with(&dir, 3_051_003, |_| Ok(Filesystem::Local))?;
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
