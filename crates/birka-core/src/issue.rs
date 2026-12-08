use std::{path::Path, str::FromStr};

use rusqlite::{
    Connection, OptionalExtension, Row, ToSql, Transaction, TransactionBehavior, params,
};
use serde::Serialize;
use uuid::Uuid;

use crate::{
    ActorName, Error, ErrorCode, ProjectOverride, Result, Store,
    config::RootRule,
    event::{CloseReason, Event, EventWriter, ExternalRef, IssueEdited, LabelChanges},
    label::resolve_names,
    project::{require_writable, resolve_project},
};

pub(crate) mod claim;
mod external_ref;
mod list;
pub(crate) mod relations;
pub use claim::AssigneeChange;
pub use list::{AssigneeFilter, LabelFilter, ListFilters, ListQuery, ListState, ListedIssue};
pub use relations::{MoveTo, ParentChange, RelationEdit};

use crate::sql::json_column;

const PROJECT_ISSUES: &str = concat!("SELECT i.*, p.number AS parent_number, d.display_name, d.source,
    COALESCE(i.assignee_prefix_len, ", crate::actor::session_prefix!("i.assignee"), ") AS resolved_prefix_len,
    (SELECT json_group_array(l.name ORDER BY l.name_key) FROM issue_labels il
     JOIN labels l USING (project_id, name_key) WHERE il.issue_id = i.id) AS labels,
    (SELECT json_group_array(json_object('system', system, 'key', key, 'url', url) ORDER BY system, key)
     FROM external_refs WHERE issue_id = i.id) AS external_refs
    FROM issues i LEFT JOIN issues p ON p.id = i.parent_id
    LEFT JOIN actor_display_names d ON d.actor = i.assignee WHERE i.project_id = ?1");

fn issue_state(open: bool) -> &'static str {
    if open { "open" } else { "closed" }
}

pub(crate) fn max_issue_number(conn: &Connection, project: Uuid) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT COALESCE(MAX(number), 0) FROM issues WHERE project_id = ?1",
        [project],
        |r| r.get(0),
    )
}

pub(crate) fn next_issue_number(max: i64) -> Result<i64> {
    max.checked_add(1).ok_or_else(|| {
        Error::new(ErrorCode::Invalid, "No higher Issue number is available.")
            .with_hint("Select a Project with space for new Issue numbers using --project.")
    })
}

pub(crate) fn validate_title(title: &str) -> Result<()> {
    if title.trim().is_empty() || title.contains(char::is_control) {
        return Err(Error::new(
            ErrorCode::Invalid,
            "An Issue title must be a nonempty, single line without control characters.",
        )
        .with_hint("Pass a nonempty, single-line title with --title."));
    }
    Ok(())
}

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct IssueRef {
    pub id: Uuid,
    pub number: i64,
}

impl IssueRef {
    pub(crate) fn record_creation(
        &self,
        writer: EventWriter<'_>,
        title: String,
        body: String,
        labels: &[String],
    ) -> Result<()> {
        let labels = resolve_names(writer.tx, writer.project, labels)?
            .into_iter()
            .collect();
        writer.record(Event::IssueCreated {
            id: self.id,
            number: self.number,
            title,
            body,
            labels,
        })
    }
}

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct Blocker {
    #[serde(flatten)]
    pub issue: IssueRef,
    pub state: String,
}

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct ChildIssue {
    #[serde(flatten)]
    pub issue: IssueRef,
    pub title: String,
    pub state: String,
    pub assignee: Option<String>,
    pub open_blockers: u64,
}

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct Comment {
    pub id: Uuid,
    pub author: String,
    #[serde(skip)]
    author_prefix_len: Option<usize>,
    #[serde(skip)]
    author_display: Option<crate::actor::DisplayName>,
    pub at: String,
    pub body: String,
}

impl Comment {
    #[must_use]
    pub fn author_name(&self) -> ActorName<'_> {
        ActorName::stored(&self.author, self.author_prefix_len)
            .with_display(self.author_display.as_ref())
    }
}

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct IssueHeading<Number = i64> {
    pub number: Number,
    pub title: String,
    pub state: &'static str,
}

impl<Number: rusqlite::types::FromSql> IssueHeading<Number> {
    pub(crate) fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            number: row.get("number")?,
            title: row.get("title")?,
            state: issue_state(row.get_ref("close_reason")? == rusqlite::types::ValueRef::Null),
        })
    }
}

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct IssueFields {
    pub id: Uuid,
    #[serde(flatten)]
    pub heading: IssueHeading,
    pub body: String,
    pub author: String,
    pub created_at: String,
    pub updated_at: String,
    pub revision: u64,
    pub close_reason: Option<String>,
    pub closed_at: Option<String>,
    pub assignee: Option<String>,
    pub claimed_at: Option<String>,
    #[serde(skip)]
    assignee_prefix_len: Option<usize>,
    #[serde(skip)]
    assignee_display: Option<crate::actor::DisplayName>,
    pub labels: Vec<String>,
    pub parent: Option<IssueRef>,
    pub position: Option<i64>,
    pub blocked_by: Vec<Blocker>,
    pub open_blockers: u64,
    pub external_refs: Vec<ExternalRef>,
}

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct Issue {
    #[serde(flatten)]
    pub fields: IssueFields,
    pub comments: Vec<Comment>,
    pub children: Vec<ChildIssue>,
}

impl std::ops::Deref for IssueFields {
    type Target = IssueHeading;

    fn deref(&self) -> &Self::Target {
        &self.heading
    }
}

impl std::ops::Deref for Issue {
    type Target = IssueFields;

    fn deref(&self) -> &Self::Target {
        &self.fields
    }
}

fn comments(conn: &Connection, issue: Uuid) -> rusqlite::Result<Vec<Comment>> {
    let mut select = conn.prepare_cached(
        concat!("SELECT id, author, at, body, COALESCE(author_prefix_len, ", crate::actor::session_prefix!("comments.author"), "), d.display_name, d.source
         FROM comments LEFT JOIN actor_display_names d ON d.actor = author WHERE issue_id = ?1 ORDER BY position"),
    )?;
    select
        .query_map([issue], |row| {
            Ok(Comment {
                id: row.get(0)?,
                author: row.get(1)?,
                at: row.get(2)?,
                body: row.get(3)?,
                author_prefix_len: row.get(4)?,
                author_display: crate::actor::DisplayName::from_row(row)?,
            })
        })?
        .collect()
}

impl IssueFields {
    fn record_claim(
        &self,
        tx: &Transaction<'_>,
        project: Uuid,
        actor: ActorName<'_>,
    ) -> Result<()> {
        if self.close_reason.is_some() || self.assignee.is_some() {
            let mut error = Error::new(
                ErrorCode::ClaimConflict,
                "The Issue is closed or already assigned.",
            )
            .with_hint("Read its current assignment with birka view <number>.");
            error.data.insert("state".into(), self.state.into());
            error
                .data
                .insert("assignee".into(), self.assignee.clone().into());
            error
                .data
                .insert("claimed_at".into(), self.claimed_at.clone().into());
            return Err(error);
        }
        Event::IssueClaimed { id: self.id }.record(tx, project, actor)
    }

    #[must_use]
    pub fn assignee_name(&self) -> Option<ActorName<'_>> {
        self.assignee.as_deref().map(|full| {
            ActorName::stored(full, self.assignee_prefix_len)
                .with_display(self.assignee_display.as_ref())
        })
    }

    fn with_details(self, conn: &Connection) -> rusqlite::Result<Issue> {
        Ok(Issue {
            children: relations::children(conn, self.id)?,
            comments: comments(conn, self.id)?,
            fields: self,
        })
    }

    /// Reads a row of `PROJECT_ISSUES` with its blockers.
    fn read(conn: &Connection, row: &Row<'_>) -> rusqlite::Result<Self> {
        let mut fields = Self::from_row(row)?;
        (fields.blocked_by, fields.open_blockers) = relations::blockers(conn, fields.id)?;
        Ok(fields)
    }

    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let close_reason: Option<String> = row.get("close_reason")?;
        let parent = match row.get("parent_id")? {
            Some(id) => Some(IssueRef {
                id,
                number: row.get("parent_number")?,
            }),
            None => None,
        };
        Ok(Self {
            id: row.get("id")?,
            heading: IssueHeading::from_row(row)?,
            body: row.get("body")?,
            author: row.get("author")?,
            updated_at: row.get("updated_at")?,
            created_at: row.get("created_at")?,
            revision: row.get("revision")?,
            close_reason,
            closed_at: row.get("closed_at")?,
            assignee: row.get("assignee")?,
            claimed_at: row.get("claimed_at")?,
            assignee_prefix_len: row.get("resolved_prefix_len")?,
            assignee_display: crate::actor::DisplayName::from_row(row)?,
            labels: json_column(row, "labels")?,
            parent,
            position: row.get("position")?,
            blocked_by: vec![],
            open_blockers: 0,
            external_refs: json_column(row, "external_refs")?,
        })
    }
}

#[derive(Clone, Copy, Debug)]
enum IssueKey {
    Id(Uuid),
    Number(i64),
}

/// A syntactically valid Issue reference, before resolving it in a Store.
#[derive(Clone, Debug)]
pub struct IssueSelector {
    qualifier: Option<String>,
    key: IssueKey,
}

/// An Issue reference scoped to a particular Project, even if its binding changes.
#[derive(Clone)]
pub struct IssueTarget {
    pub(crate) project: Uuid,
    key: IssueKey,
}

impl IssueTarget {
    pub(crate) fn resolve(
        conn: &Connection,
        cwd: &Path,
        project: Option<&str>,
        reference: &str,
        rules: &[RootRule],
    ) -> Result<Self> {
        let selector: IssueSelector = reference.parse()?;
        let explicit = ProjectOverride::select(selector.qualifier.as_deref().or(project), None);
        Ok(Self {
            project: resolve_project(conn, cwd, explicit, rules)?.project.id,
            key: selector.key,
        })
    }

    /// Reads the complete Issue in the snapshot of `conn`.
    pub(crate) fn read(&self, conn: &Connection) -> Result<Issue> {
        let fields = self
            .key
            .find(conn, self.project)?
            .ok_or_else(Error::not_found)?;
        Ok(fields.with_details(conn)?)
    }

    fn commit(&self, tx: Transaction<'_>) -> Result<Issue> {
        let issue = self.read(&tx)?;
        tx.commit()?;
        Ok(issue)
    }
}

impl FromStr for IssueSelector {
    type Err = Error;

    fn from_str(reference: &str) -> Result<Self> {
        if reference.len() == 36
            && let Ok(id) = Uuid::parse_str(reference)
        {
            return Ok(Self {
                qualifier: None,
                key: IssueKey::Id(id),
            });
        }
        let (project, digits) = match reference.split_once('#') {
            None => (None, reference),
            Some(("", number)) => (None, number),
            Some((name, number)) => (Some(name), number),
        };
        if digits.bytes().all(|b| b.is_ascii_digit())
            && let Ok(number @ 1..) = digits.parse::<i64>()
        {
            return Ok(Self {
                qualifier: project.map(str::to_owned),
                key: IssueKey::Number(number),
            });
        }
        Err(Error::new(
            ErrorCode::Usage,
            "Use an Issue number, #number, Project#number or full UUID.",
        )
        .with_hint(
            "Replace the Issue reference in your command with a value such as 1 or 'Demo#1'.",
        ))
    }
}

/// Reads the Issue with this number for the web panel, or None if the Project has none.
pub(crate) fn find_numbered(
    conn: &Connection,
    project: Uuid,
    number: i64,
) -> Result<Option<Issue>> {
    Ok(IssueKey::Number(number)
        .find(conn, project)?
        .map(|fields| fields.with_details(conn))
        .transpose()?)
}

impl IssueKey {
    fn find(&self, conn: &Connection, project: Uuid) -> rusqlite::Result<Option<IssueFields>> {
        let (column, value): (_, &dyn ToSql) = match self {
            Self::Id(id) => ("id", id),
            Self::Number(number) => ("number", number),
        };
        let sql = format!("{PROJECT_ISSUES} AND i.{column} = ?2");
        conn.query_row(&sql, params![project, value], |row| {
            IssueFields::read(conn, row)
        })
        .optional()
    }
}

#[derive(Clone, Debug, Default)]
pub struct IssueEdit {
    pub title: Option<String>,
    pub body: Option<String>,
    pub if_revision: Option<u64>,
    pub assignee: AssigneeChange,
    pub labels: LabelChanges,
    pub relations: RelationEdit,
}

impl IssueEdit {
    fn record(
        self,
        tx: &Transaction<'_>,
        project: Uuid,
        actor: ActorName<'_>,
        issue: &IssueFields,
    ) -> Result<()> {
        if self
            .if_revision
            .is_some_and(|expected| expected != issue.revision)
        {
            let mut error = Error::new(
                ErrorCode::RevisionConflict,
                "The Issue revision has changed.",
            )
            .with_hint("Read the Issue with birka view and retry with its current --if-revision.");
            error.data.insert("revision".into(), issue.revision.into());
            return Err(error);
        }
        if let Some(title) = &self.title {
            validate_title(title)?;
        }
        let title = self.title.filter(|t| t != &issue.title);
        let body = self.body.filter(|b| b != &issue.body);
        let labels = self.labels.resolve(tx, project, &issue.labels)?;
        let edit = IssueEdited {
            title,
            body,
            labels,
        };
        if edit.changes_revision() || !edit.labels.is_empty() {
            Event::IssueEdited { id: issue.id, edit }.record(tx, project, actor)?;
        }
        self.assignee.record(tx, project, actor, issue)?;
        self.relations
            .record(tx, project, actor, issue.id, Some(issue))
    }
}

#[derive(Clone, Debug)]
pub enum IssueChange {
    Claim,
    // Keeps the other variants small (clippy::large_enum_variant).
    Edit(Box<IssueEdit>),
    Move(MoveTo),
    Close {
        reason: CloseReason,
        comment: Option<String>,
    },
    Reopen {
        comment: Option<String>,
    },
    Comment {
        body: String,
    },
}

impl IssueChange {
    fn record(
        self,
        tx: &Transaction<'_>,
        project: Uuid,
        issue: &IssueFields,
        actor: ActorName<'_>,
    ) -> Result<()> {
        if let Self::Comment { body }
        | Self::Close {
            comment: Some(body),
            ..
        }
        | Self::Reopen {
            comment: Some(body),
        } = &self
            && body.trim().is_empty()
        {
            // An editor closed without text must abort the comment, not post it.
            return Err(
                Error::new(ErrorCode::Invalid, "A comment must contain text.")
                    .with_hint("Pass nonblank Markdown text."),
            );
        }
        let id = issue.id;
        let standalone = matches!(self, Self::Comment { .. });
        let comment = match self {
            Self::Claim => return issue.record_claim(tx, project, actor),
            Self::Edit(edit) => return edit.record(tx, project, actor, issue),
            Self::Move(to) => return relations::move_child(tx, project, actor, issue, &to),
            Self::Close { reason, comment } => {
                if issue.close_reason.is_some() {
                    return Ok(());
                }
                Event::IssueClosed { id, reason }.record(tx, project, actor)?;
                comment
            }
            Self::Reopen { comment } => {
                if issue.close_reason.is_none() {
                    return Ok(());
                }
                Event::IssueReopened { id }.record(tx, project, actor)?;
                comment
            }
            Self::Comment { body } => {
                let already_posted: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM comments
                     WHERE issue_id = ?1 AND author = ?2 AND body = ?3 AND standalone)",
                    params![id, actor.full, body],
                    |row| row.get(0),
                )?;
                if already_posted {
                    return Ok(());
                }
                Some(body)
            }
        };
        if let Some(body) = comment {
            Event::CommentAdded {
                issue_id: id,
                id: Uuid::now_v7(),
                body,
                standalone,
            }
            .record(tx, project, actor)?;
        }
        Ok(())
    }
}

impl Store {
    /// Reads all projected Issues in a Project in number order.
    ///
    /// # Errors
    /// Returns an error if the projection cannot be read.
    #[cfg(test)]
    pub fn issues(&self, project: Uuid) -> Result<Vec<Issue>> {
        let mut select = self
            .conn
            .prepare(&format!("{PROJECT_ISSUES} ORDER BY i.number"))?;
        Ok(select
            .query_map([project], |row| {
                IssueFields::read(&self.conn, row)?.with_details(&self.conn)
            })?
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
        self.create_with(project, actor, title, body, &[], &RelationEdit::default())
    }

    /// Creates an Issue with Labels and relations from the same Project in one
    /// transaction. Removing blockers from a new Issue has no effect.
    ///
    /// # Errors
    /// Returns an error for an invalid Issue, an unknown Label, an invalid
    /// relation or a Store failure.
    pub fn create_with<'a>(
        &mut self,
        project: Uuid,
        actor: impl Into<ActorName<'a>>,
        title: String,
        body: String,
        labels: &[String],
        relations: &RelationEdit,
    ) -> Result<Issue> {
        let actor = actor.into();
        let tx = self.project_write_transaction(project)?;
        validate_title(&title)?;
        let number = next_issue_number(max_issue_number(&tx, project)?)?;
        let id = Uuid::now_v7();
        IssueRef { id, number }.record_creation(
            EventWriter::live(&tx, project, actor),
            title,
            body,
            labels,
        )?;
        relations.record(&tx, project, actor, id, None)?;
        IssueTarget {
            project,
            key: IssueKey::Id(id),
        }
        .commit(tx)
    }

    /// Reads an Issue. A Project-qualified number selects its own Project.
    ///
    /// # Errors
    /// Returns an error for malformed references, an unknown Project or a missing Issue.
    pub fn view(&self, cwd: &Path, project: Option<&str>, reference: &str) -> Result<Issue> {
        self.read_issue(&self.issue_target(cwd, project, reference)?)
    }

    /// Resolves an Issue reference to a stable Project and Issue key.
    ///
    /// # Errors
    /// Returns an error for a malformed reference or unknown Project.
    pub fn issue_target(
        &self,
        cwd: &Path,
        project: Option<&str>,
        reference: &str,
    ) -> Result<IssueTarget> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        IssueTarget::resolve(&tx, cwd, project, reference, &self.root_rules)
    }

    /// Selects the Issue for a writer before opening an editor or reading a file.
    ///
    /// # Errors
    /// Returns an error for a malformed reference, unknown Project or archived Project.
    pub fn writable_issue_target(
        &self,
        cwd: &Path,
        project: Option<&str>,
        reference: &str,
    ) -> Result<IssueTarget> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        let target = IssueTarget::resolve(&tx, cwd, project, reference, &self.root_rules)?;
        require_writable(&tx, target.project)?;
        Ok(target)
    }

    /// Reads the Issue in the Project selected by the target.
    ///
    /// # Errors
    /// Returns an error if the Issue is missing or the Store cannot be read.
    pub fn read_issue(&self, target: &IssueTarget) -> Result<Issue> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        target.read(&tx)
    }

    /// Applies a change and returns the resulting Issue under the same write lock.
    ///
    /// # Errors
    /// Returns an error for invalid input, an unknown Issue, a revision conflict
    /// or a Store failure. An error rolls back the whole operation.
    pub fn change_issue<'a>(
        &mut self,
        target: &IssueTarget,
        actor: impl Into<ActorName<'a>>,
        change: IssueChange,
    ) -> Result<Issue> {
        let tx = self.project_write_transaction(target.project)?;
        let issue = target.read(&tx)?;
        change.record(&tx, target.project, &issue, actor.into())?;
        target.commit(tx)
    }
}
