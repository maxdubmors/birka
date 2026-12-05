//! Short Store snapshots for the read-only web UI.
use std::{collections::BTreeMap, path::Path};

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior};
use serde::Serialize;
use uuid::Uuid;

use crate::{
    ActorName, AssigneeFilter, ErrorCode, ListFilters, Project, ProjectOverride, Result, Store,
    issue::IssueHeading, project::resolve_project, store::SCHEMA_VERSION,
};

mod activity;
mod list;
mod markdown;
mod panel;
pub use list::{IssueList, ListScope};
pub use panel::IssuePanel;

impl Project {
    /// Browser URL for the Project. Browsers normalize even percent-encoded
    /// dot segments, so the router escapes those two Project names with '~'.
    #[must_use]
    pub fn web_path(&self) -> String {
        match self.name.as_str() {
            name @ ("." | "..") => format!("/p/~{name}"),
            name => format!("/p/{name}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreRevision {
    Seq(i64),
    SchemaChanged,
}

#[derive(Serialize)]
pub struct Snapshot<T> {
    pub seq: i64,
    pub project: Option<String>,
    #[serde(flatten)]
    pub view: T,
}

// The CLI serializes SQLite integers directly. Browsers need exact decimal
// strings for links above Number.MAX_SAFE_INTEGER.
type IssueLink = IssueHeading<String>;

#[derive(Clone, Serialize)]
pub struct ActorView {
    short: String,
    full: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    display: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
}

impl From<ActorName<'_>> for ActorView {
    fn from(name: ActorName<'_>) -> Self {
        Self {
            short: name.short(),
            full: name.full.to_owned(),
            display: name.display.map(|d| d.value.clone()),
            source: name.display.map(|d| d.source.clone()),
        }
    }
}

impl ActorView {
    fn assignee(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(ActorName::stored(
            row.get_ref("assignee")?.as_str()?,
            row.get("assignee_prefix_len")?,
        )
        .with_display(crate::actor::DisplayName::from_row(row)?.as_ref())
        .into())
    }

    fn former_assignee(
        tx: &Connection,
        project: Uuid,
        filter: &AssigneeFilter,
    ) -> rusqlite::Result<Option<Self>> {
        let AssigneeFilter::Actor(full) = filter else {
            return Ok(None);
        };
        let former = tx.query_row(
            "SELECT (SELECT actor_prefix_len FROM events WHERE project_id = ?1 AND actor = ?2
                     AND actor_prefix_len IS NOT NULL ORDER BY seq DESC LIMIT 1), d.display_name, d.source
             FROM (SELECT ?2 AS actor) f LEFT JOIN actor_display_names d USING (actor)
             WHERE NOT EXISTS (SELECT 1 FROM issues WHERE project_id = ?1 AND assignee = ?2)",
            rusqlite::params![project, full],
            |row| {
                let prefix: Option<usize> = row.get(0)?;
                let display = crate::actor::DisplayName::from_row(row)?;
                Ok((prefix.is_some() || display.is_some()).then(||
                    ActorName::stored(full, prefix).with_display(display.as_ref()).into()
                ))
            },
        ).optional()?;
        Ok(former.flatten())
    }
}

#[derive(Serialize)]
struct WorkingIssue {
    #[serde(flatten)]
    issue: IssueLink,
    assignee: ActorView,
}

#[derive(Serialize)]
pub struct Sidebar {
    projects: Vec<String>,
    trees: Vec<IssueLink>,
    working: Vec<WorkingIssue>,
}

/// Every choice of the filter bar, read with the rows it filters.
#[derive(Default, Serialize)]
pub struct FilterOptions {
    labels: Vec<String>,
    assignees: Vec<ActorView>,
}

impl FilterOptions {
    fn read(tx: &Connection, project: Uuid) -> rusqlite::Result<Self> {
        let labels = tx
            .prepare("SELECT name FROM labels WHERE project_id = ?1 ORDER BY name_key")?
            .query_map([project], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let assignees = tx
            .prepare("SELECT assignee, max(assignee_prefix_len) AS assignee_prefix_len, d.display_name, d.source
                      FROM issues LEFT JOIN actor_display_names d ON d.actor = assignee
                      WHERE project_id = ?1 AND assignee IS NOT NULL GROUP BY assignee ORDER BY assignee")?
            .query_map([project], ActorView::assignee)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self { labels, assignees })
    }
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

    fn web_snapshot<T>(
        &self,
        cwd: &Path,
        name: Option<&str>,
        read: impl FnOnce(&Connection, Option<Uuid>) -> Result<T>,
    ) -> Result<Snapshot<T>> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        let project = match self.web_project(&tx, cwd, name) {
            Err(error) if error.code == ErrorCode::ProjectNotFound => None,
            result => result?,
        };
        Ok(Snapshot {
            seq: latest_seq(&tx)?,
            view: read(&tx, project.as_ref().map(|p| p.id))?,
            project: project.map(|p| p.name),
        })
    }

    /// Reads the Store's Projects and the selected Project's navigation.
    ///
    /// # Errors
    /// Returns an error if the Store or the launch directory cannot be read.
    pub fn web_sidebar(&self, cwd: &Path, name: Option<&str>) -> Result<Snapshot<Sidebar>> {
        self.web_snapshot(cwd, name, |tx, project| {
            let projects = tx
                .prepare("SELECT name FROM projects ORDER BY name")?
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let trees = tx
                .prepare(
                    "SELECT CAST(i.number AS TEXT) AS number, title, close_reason
                     FROM issues i WHERE project_id = ?1 AND parent_id IS NULL AND close_reason IS NULL
                     AND EXISTS (SELECT 1 FROM issues c WHERE c.parent_id = i.id) ORDER BY i.number",
                )?
                .query_map([project], IssueLink::from_row)?
                .collect::<rusqlite::Result<_>>()?;
            let working = tx
                .prepare(
                    "SELECT CAST(number AS TEXT) AS number, title, close_reason, assignee, assignee_prefix_len, d.display_name, d.source
                     FROM issues LEFT JOIN actor_display_names d ON d.actor = assignee WHERE project_id = ?1 AND close_reason IS NULL AND assignee IS NOT NULL
                     ORDER BY updated_at DESC, number DESC",
                )?
                .query_map([project], |row| {
                    Ok(WorkingIssue {
                        issue: IssueLink::from_row(row)?,
                        assignee: ActorView::assignee(row)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            Ok(Sidebar {
                projects,
                trees,
                working,
            })
        })
    }

    /// Reads the Project, rows and global cursor from one WAL snapshot.
    ///
    /// # Errors
    /// Returns an error if the Store or the launch directory cannot be read.
    pub fn web_issue_list(
        &self,
        cwd: &Path,
        name: Option<&str>,
        scope: ListScope,
        filters: &ListFilters,
    ) -> Result<Snapshot<IssueList>> {
        self.web_snapshot(cwd, name, |tx, project| match project {
            Some(id) => scope.list(tx, id, filters),
            None => Ok(IssueList::Groups {
                breadcrumbs: vec![],
                groups: vec![],
                filter_options: FilterOptions::default(),
                label_aliases: BTreeMap::new(),
                former_assignee: None,
            }),
        })
    }

    /// Reads an Issue panel at the same Store cursor as its rendered contents.
    ///
    /// # Errors
    /// Returns an error if the Store or the launch directory cannot be read.
    pub fn web_issue_panel(
        &self,
        cwd: &Path,
        name: Option<&str>,
        number: i64,
    ) -> Result<Snapshot<IssuePanel>> {
        self.web_snapshot(cwd, name, |tx, project| {
            IssuePanel::read(tx, project, number)
        })
    }
}

#[cfg(test)]
mod tests;
