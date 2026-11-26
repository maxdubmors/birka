use std::{
    fs,
    path::Path,
    process,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, TransactionBehavior};
use serde::Serialize;
use uuid::Uuid;

use crate::{Error, ErrorCode, Issue, Result, binding::migrate_v1, event::Event, issue::IssueKey};

#[derive(Debug, Serialize)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
}

pub struct Store {
    pub(crate) conn: Connection,
}

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// Matches `PRAGMA user_version` in `schema.sql`.
const SCHEMA_VERSION: u32 = 2;

impl Store {
    /// Opens a connection to the Store, initializing a new Store if necessary.
    ///
    /// # Errors
    /// Returns an error if the directory or SQLite Store cannot be opened or configured.
    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let mut conn = Connection::open(dir.join("birka.db"))?;
        // Check the version first: a newer Store must stay untouched.
        let version = schema_version(&conn)?;
        enable_wal(&mut conn)?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.execute_batch("PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON;")?;
        if version < SCHEMA_VERSION {
            if version > 0 {
                backup(&conn, dir, version)?;
            }
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            // Another process may have migrated the Store while we waited for the lock.
            match schema_version(&tx)? {
                0 => tx.execute_batch(include_str!("schema.sql"))?,
                1 => {
                    migrate_v1(&tx)?;
                    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
                }
                _ => (),
            }
            tx.commit()?;
        }
        Ok(Self { conn })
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
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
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
        let project = self.project(cwd, qualified.or(project))?;
        key.lookup(&self.conn, project)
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

fn schema_version(conn: &Connection) -> Result<u32> {
    let version: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > SCHEMA_VERSION {
        return Err(
            Error::new(ErrorCode::Invalid, "This Store uses a newer schema.")
                .with_hint("Update birka before opening this Store."),
        );
    }
    Ok(version)
}

fn enable_wal(conn: &mut Connection) -> Result<()> {
    let deadline = Instant::now() + BUSY_TIMEOUT;
    loop {
        conn.busy_timeout(deadline.saturating_duration_since(Instant::now()))?;
        match conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0)) {
            Ok(mode) if mode == "wal" => return Ok(()),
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
