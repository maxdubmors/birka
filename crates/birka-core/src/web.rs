//! Short Store snapshots for the read-only web UI.
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;

use crate::{
    ErrorCode, Project, ProjectOverride, Result, Store, issue::IssueHeading,
    project::resolve_project, store::SCHEMA_VERSION,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreRevision {
    Seq(i64),
    SchemaChanged,
}

#[derive(Serialize)]
pub struct IssueList {
    pub seq: i64,
    pub project: Option<String>,
    pub issues: Vec<IssueHeading>,
}

fn latest_seq(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("SELECT coalesce(max(seq), 0) FROM events", [], |r| r.get(0))?)
}

impl Store {
    /// A cheap invalidation token. Compare only values read on this connection.
    ///
    /// # Errors
    /// Returns an error if SQLite cannot read the token.
    pub fn data_version(&self) -> Result<i64> {
        Ok(self.conn.pragma_query_one(None, "data_version")?)
    }

    /// Reads the event cursor unless a newer binary now owns the schema.
    ///
    /// # Errors
    /// Returns an error if the Store cannot be read.
    pub fn web_revision(&self) -> Result<StoreRevision> {
        let tx = self.conn.unchecked_transaction()?;
        if tx.pragma_query_one::<u32>(None, "user_version")? > SCHEMA_VERSION {
            return Ok(StoreRevision::SchemaChanged);
        }
        Ok(StoreRevision::Seq(latest_seq(&tx)?))
    }

    /// Chooses the Project for a launch URL, including when reusing a listener.
    ///
    /// # Errors
    /// Returns an error for an unknown explicit Project or an unreadable Store.
    pub fn web_launch_project(&self, cwd: &Path, name: Option<&str>) -> Result<Option<Project>> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        self.web_project(&tx, cwd, name)
    }

    fn web_project(
        &self,
        conn: &Connection,
        cwd: &Path,
        name: Option<&str>,
    ) -> Result<Option<Project>> {
        let selected = ProjectOverride::select(name, None);
        match resolve_project(conn, cwd, selected, &self.root_rules) {
            Ok(current) => Ok(Some(current.project)),
            Err(error) if selected.is_none() && error.code == ErrorCode::ProjectNotFound => {
                Ok(conn
                    .query_row(
                        "SELECT p.id, p.name FROM events e JOIN projects p ON p.id = e.project_id
                     ORDER BY e.seq DESC LIMIT 1",
                        [],
                        Project::from_row,
                    )
                    .optional()?)
            }
            Err(error) => Err(error),
        }
    }

    /// Reads the Project, rows and global cursor from one WAL snapshot.
    ///
    /// # Errors
    /// Returns an error if the Store cannot be read. A Project that no longer
    /// exists produces an empty snapshot at the current sequence.
    pub fn web_issue_list(&self, cwd: &Path, name: Option<&str>) -> Result<IssueList> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        let project = match self.web_project(&tx, cwd, name) {
            Err(error) if error.code == ErrorCode::ProjectNotFound => None,
            result => result?,
        };
        let issues = if let Some(project) = &project {
            tx.prepare(
                "SELECT number, title, close_reason FROM issues
                 WHERE project_id = ?1 ORDER BY number",
            )?
            .query_map([project.id], IssueHeading::from_row)?
            .collect::<rusqlite::Result<_>>()?
        } else {
            Vec::new()
        };
        Ok(IssueList {
            seq: latest_seq(&tx)?,
            project: project.map(|p| p.name),
            issues,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn external_commits_invalidate_the_connection_but_only_events_advance_seq() -> TestResult {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path())?;
        let mut writer = Store::open(dir.path())?;
        let before = store.data_version()?;
        assert_eq!(store.web_revision()?, StoreRevision::Seq(0));
        writer.init(dir.path(), Some("One"), "agent")?;
        let after = store.data_version()?;
        assert_ne!(before, after);
        assert_eq!(store.web_revision()?, StoreRevision::Seq(1));
        let other = tempfile::tempdir()?;
        writer.bind("One", other.path())?;
        assert_ne!(after, store.data_version()?);
        assert_eq!(store.web_revision()?, StoreRevision::Seq(1));
        writer
            .conn
            .pragma_update(None, "user_version", SCHEMA_VERSION + 1)?;
        assert_eq!(store.web_revision()?, StoreRevision::SchemaChanged);
        Ok(())
    }

    #[test]
    fn list_uses_the_selected_project_and_falls_back_only_for_an_unbound_directory() -> TestResult {
        let dir = tempfile::tempdir()?;
        let first = tempfile::tempdir()?;
        let second = tempfile::tempdir()?;
        let mut store = Store::open(dir.path())?;
        let view = |store: &Store, cwd: &Path, project| -> Result<_> {
            Ok(serde_json::to_value(store.web_issue_list(cwd, project)?)?)
        };
        assert_eq!(
            view(&store, dir.path(), None)?,
            serde_json::json!({"project": null, "issues": [], "seq": 0})
        );
        let one = store.init(first.path(), Some("One"), "agent")?;
        store.init(second.path(), Some("Two"), "agent")?;
        store.create(one.id, "agent", "One Issue".into(), String::new())?;
        let expected = serde_json::json!({"seq": 3, "project": "One", "issues": [{"number": 1, "title": "One Issue", "state": "open"}]});
        assert_eq!(view(&store, dir.path(), None)?, expected);
        assert_eq!(view(&store, second.path(), Some("one"))?, expected);
        assert_eq!(
            view(&store, second.path(), None)?,
            serde_json::json!({"seq": 3, "project": "Two", "issues": []})
        );
        assert_eq!(
            view(&store, first.path(), Some("absent"))?,
            serde_json::json!({"seq": 3, "project": null, "issues": []})
        );
        assert_eq!(store.web_launch_project(dir.path(), None)?, Some(one));
        assert_eq!(
            store
                .web_launch_project(first.path(), Some("absent"))
                .err()
                .ok_or("opened an unknown Project")?
                .code,
            ErrorCode::ProjectNotFound
        );
        assert_eq!(
            view(&store, &dir.path().join("gone"), None)
                .err()
                .ok_or("masked an inaccessible directory")?
                .code,
            ErrorCode::Invalid
        );
        Ok(())
    }
}
