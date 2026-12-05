use std::{
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use rusqlite::{Connection, Transaction, TransactionBehavior, functions::FunctionFlags};
use serde::{Serialize, Serializer};
use unicase::UniCase;

use crate::{Error, ErrorCode, Result, config::RootRule, event::Event};

mod filesystem;
use filesystem::Filesystem;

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

/// ADR 0016: Stores from version 3 onward migrate in place.
pub(crate) const SCHEMA_VERSION: u32 = 4;
const MIN_SQLITE_VERSION: i32 = 3_051_003;

/// How long a command waits for another writer. Test builds accept
/// `BIRKA_TEST_BUSY_TIMEOUT_MS`, so a `busy` scenario fails at once instead of
/// spending its deadline on the wait.
fn busy_timeout() -> Duration {
    if let Some(ms) =
        test_knob!("BIRKA_TEST_BUSY_TIMEOUT_MS").and_then(|ms| ms.to_str()?.parse().ok())
    {
        return Duration::from_millis(ms);
    }
    Duration::from_secs(5)
}

/// Arms the faults a test requests through `BIRKA_TEST_*` knobs.
#[cfg(feature = "testing")]
fn arm_test_faults(conn: &mut Connection) -> Result<()> {
    if test_knob!("BIRKA_TEST_FULL_DISK").is_some() {
        // max_page_count is local to the writer's connection.
        let pages: u32 = conn.pragma_query_one(None, "page_count")?;
        conn.pragma_update(None, "max_page_count", pages)?;
    }
    if let Some(point) = test_knob!("BIRKA_TEST_KILL_AT") {
        use rustix::process::{Signal, getpid, kill_process};

        fail::cfg_callback(point.to_string_lossy(), || {
            kill_process(getpid(), Signal::KILL).unwrap_or_else(|_| std::process::abort());
        })
        .map_err(|e| Error::library(ErrorCode::Internal, "Cannot arm the test failpoint.", e))?;
        // SQLite calls this immediately before a write commits, across all write paths.
        conn.commit_hook(Some(|| {
            fail::fail_point!("before-commit");
            false
        }))?;
    }
    Ok(())
}

impl Store {
    /// Opens a connection to the Store, initializing a new Store if necessary.
    ///
    /// # Errors
    /// Returns an error if the directory or SQLite Store cannot be opened or configured.
    pub fn open(dir: &Path) -> Result<Self> {
        Self::open_with_roots(dir, Vec::new())
    }

    /// Opens the Store only if it exists. Reading an Actor before init creates no files.
    ///
    /// # Errors
    /// Returns an error if the path cannot be inspected or the Store cannot be opened.
    pub fn open_existing(dir: &Path) -> Result<Option<Self>> {
        crate::binding::metadata_if_present(&dir.join("birka.db"))?
            .is_some()
            .then(|| Self::open(dir))
            .transpose()
    }

    /// Opens the Store using these rules for repository discovery.
    ///
    /// # Errors
    /// Returns the same errors as [`Self::open`].
    pub fn open_with_roots(dir: &Path, rules: Vec<RootRule>) -> Result<Self> {
        Self::open_with(dir, rules, rusqlite::version_number(), filesystem::classify)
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
        let path = filesystem::prepare_store_path(dir, classify_fs)?;
        let mut conn = Connection::open(&path)?;
        // SQLite's lower() and NOCASE only fold ASCII. list searches literal Unicode text.
        conn.create_scalar_function(
            "birka_casefold",
            1,
            FunctionFlags::SQLITE_UTF8.union(FunctionFlags::SQLITE_DETERMINISTIC),
            |ctx| Ok(UniCase::new(ctx.get::<String>(0)?).to_folded_case()),
        )?;
        let timeout = busy_timeout();
        conn.busy_timeout(timeout)?;
        // Check before enabling WAL: a newer binary owns the journal mode of its Store.
        let version = supported_schema_version(&conn)?;
        enable_wal(&mut conn, timeout)?;
        conn.execute_batch("PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON;")?;
        #[cfg(feature = "testing")]
        arm_test_faults(&mut conn)?;
        if version != SCHEMA_VERSION {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            // Another opener may have initialized or migrated while we waited.
            let locked_version = supported_schema_version(&tx)?;
            if locked_version != SCHEMA_VERSION {
                if locked_version == 0 {
                    tx.execute_batch(include_str!("schema.sql"))?;
                } else {
                    backup_v3(&path, dir)?;
                }
                tx.execute_batch(include_str!("store/v4.sql"))?;
                #[cfg(feature = "testing")]
                fail::fail_point!("during-migration");
                tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            }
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
        let replayed = Event::rebuild(&tx)?;
        tx.commit()
            .map_err(|e| Error::from(e).context("Cannot commit the rebuilt Store."))?;
        Ok(replayed)
    }
}

/// The writer holds BEGIN IMMEDIATE. VACUUM INTO needs its own connection and
/// reads the last committed v3 snapshot through WAL (ADR 0002).
fn backup_v3(path: &Path, dir: &Path) -> Result<()> {
    let backups = dir.join("backups");
    std::fs::create_dir_all(&backups)?;
    let backup = backups.join(format!("v3-{}.db", uuid::Uuid::now_v7()));
    let pending = backup.with_extension("tmp");
    let reader = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    reader.execute(
        "VACUUM INTO CAST(?1 AS TEXT)",
        [pending.as_os_str().as_bytes()],
    )?;
    std::fs::rename(pending, backup)?;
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
    if matches!(version, 1 | 2) {
        return Err(Error::new(
            ErrorCode::Invalid,
            format!("Store schema version {version} comes from an earlier development build."),
        )
        .with_hint("birka migrates Stores only from schema version 3 on. Move the data directory (BIRKA_DATA_DIR) aside and run birka init again."));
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
        let target = store.issue_target(root.path(), None, "1")?;
        let newer = rusqlite::Connection::open(dir.join("birka.db"))?;
        newer.pragma_update(None, "user_version", 999)?;

        for error in [
            store
                .create(project.id, "actor", "Late".into(), String::new())
                .err(),
            store.init(&dir, Some("Late"), "actor").err(),
            store.view(root.path(), None, "1").err(),
            store.read_issue(&target).err(),
            store.project(root.path(), None).err(),
            store.rebuild().err(),
        ] {
            let error = error.ok_or("an operation used the newer Store schema")?;
            assert_eq!(error.code, crate::ErrorCode::Invalid);
            assert!(error.message.contains("schema version 999"));
        }
        Ok(())
    }

    #[test]
    fn upgrading_v3_keeps_its_issues_and_backs_up_the_original_journal() -> TestResult {
        use rusqlite::Connection;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("birka.db");
        // VACUUM INTO from v3 after init Archive, create, claim and project unbind.
        assert!(Store::open_existing(dir.path())?.is_none());
        assert!(!path.exists());
        std::fs::write(&path, include_bytes!("../tests/fixtures/store-v3.db"))?;
        let store = Store::open_existing(dir.path())?.ok_or("missing Store")?;
        let issue = store.view(dir.path(), None, "Archive#1")?;
        assert_eq!(issue.title, "Kept across migration");
        assert_eq!(issue.assignee.as_deref(), Some("fixture-author"));
        assert_eq!(store.info()?.user_version, 4);
        let mut backups = std::fs::read_dir(dir.path().join("backups"))?;
        let backup = backups.next().ok_or("missing backup")??.path();
        assert!(backups.next().is_none());
        let original = Connection::open(&backup)?;
        assert_eq!(original.pragma_query_one::<u32>(None, "user_version")?, 3);
        assert_eq!(
            original.query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))?,
            3
        );

        let fresh = tempfile::tempdir()?;
        let mut replica = Store::open(fresh.path())?;
        replica.conn.execute(
            "ATTACH ?1 AS v3",
            [backup.to_str().ok_or("non-UTF-8 test path")?],
        )?;
        replica
            .conn
            .execute("INSERT INTO main.events SELECT * FROM v3.events", [])?;
        assert_eq!(replica.rebuild()?, 3);
        assert_eq!(replica.view(fresh.path(), None, "Archive#1")?, issue);
        Ok(())
    }

    #[test]
    fn a_store_from_an_earlier_development_build_is_refused_not_migrated() -> TestResult {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("store");
        drop(Store::open(&dir)?);
        let db = rusqlite::Connection::open(dir.join("birka.db"))?;
        db.pragma_update(None, "user_version", 2)?;
        let error = Store::open(&dir).err().ok_or("opened an earlier Store")?;
        assert_eq!(error.code, crate::ErrorCode::Invalid);
        assert!(error.hint.is_some_and(|hint| hint.contains("birka init")));
        let version: u32 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        assert_eq!(version, 2);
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
