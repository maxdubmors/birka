use std::{
    fs,
    os::unix::ffi::OsStrExt,
    path::Path,
    time::{Duration, Instant},
};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use uuid::Uuid;

use crate::{Error, ErrorCode, Issue, Result, event::Event, issue::IssueKey};

#[derive(Debug, Serialize)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
}

pub struct Store {
    conn: Connection,
}

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

impl Store {
    /// Opens a connection to the Store, initializing a new Store if necessary.
    ///
    /// # Errors
    /// Returns an error if the directory or SQLite Store cannot be opened or configured.
    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let mut conn = Connection::open(dir.join("birka.db"))?;
        enable_wal(&mut conn)?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.execute_batch("PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON;")?;
        if schema_version(&conn)? == 0 {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            // Another process may have initialized the Store while we waited for the lock.
            if schema_version(&tx)? == 0 {
                tx.execute_batch(include_str!("schema.sql"))?;
            }
            tx.commit()?;
        }
        Ok(Self { conn })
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
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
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
        if let Some(name) = name {
            return self
                .conn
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
        let mut lookup = self
            .conn
            .prepare("SELECT project_id FROM bindings WHERE path = ?1")?;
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

fn schema_version(conn: &Connection) -> Result<u32> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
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
