use std::{
    fs,
    path::Path,
    process,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde::Serialize;
use uuid::Uuid;

use crate::{
    Error, ErrorCode, Issue, ProjectOverride, Result, binding::migrate_v1, event::Event,
    filesystem::Filesystem, issue::IssueKey, project::resolve_project,
};

#[derive(Debug, Serialize)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
}

pub struct Store {
    pub(crate) conn: Connection,
}

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const SCHEMA_VERSION: u32 = 2;
const MIN_SQLITE_VERSION: i32 = 3_051_003;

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
        conn.busy_timeout(BUSY_TIMEOUT)?;
        // Check before enabling WAL: a newer binary owns the journal mode of its Store.
        let version = supported_schema_version(&conn)?;
        enable_wal(&mut conn)?;
        conn.execute_batch("PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON;")?;
        if version < SCHEMA_VERSION {
            if version > 0 {
                backup(&conn, dir, version)?;
            }
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            // Another process may have migrated the Store while we waited for the lock.
            match supported_schema_version(&tx)? {
                0 => tx.execute_batch(include_str!("schema.sql"))?,
                1 => migrate_v1(&tx)?,
                _ => (),
            }
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        Ok(Self { conn })
    }

    pub(crate) fn transaction(&self, behavior: TransactionBehavior) -> Result<Transaction<'_>> {
        // Pin the schema check to the same snapshot or write lock as the operation.
        let tx = Transaction::new_unchecked(&self.conn, behavior)?;
        supported_schema_version(&tx)?;
        Ok(tx)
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
        let project = resolve_project(&tx, cwd, explicit)?.project.id;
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

fn enable_wal(conn: &mut Connection) -> Result<()> {
    let deadline = Instant::now() + BUSY_TIMEOUT;
    loop {
        conn.busy_timeout(deadline.saturating_duration_since(Instant::now()))?;
        match conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0)) {
            Ok(mode) if mode == "wal" => {
                conn.busy_timeout(BUSY_TIMEOUT)?;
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
}
