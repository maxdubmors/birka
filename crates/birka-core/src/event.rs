use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, Row, Transaction, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    ActorName, CloseReason, ExternalRef, IssueEdit, Label, LabelChanges, Result,
    issue::relations::{apply_blocker, apply_move, apply_parent},
    label::update_issue_labels,
};

#[cfg(test)]
mod payload_tests;
#[cfg(test)]
mod project_tests;

/// The only spelling of an event time: RFC 3339 UTC with milliseconds, so the web UI
/// gets UTC (ADR 0013) and text order is time order. `schema.sql` checks the shape.
#[derive(Clone, Debug)]
pub(crate) struct StoreTime(String);

impl StoreTime {
    pub(crate) fn now() -> Self {
        Utc::now().into()
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<DateTime<Utc>> for StoreTime {
    fn from(instant: DateTime<Utc>) -> Self {
        Self(instant.to_rfc3339_opts(SecondsFormat::Millis, true))
    }
}

/// Optional metadata shares the payload with the event so existing Store logs replay as-is.
#[derive(Serialize, Deserialize)]
pub(crate) struct StoredEvent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import: Option<Uuid>,
    #[serde(flatten)]
    pub event: Event,
}

/// Writes events on behalf of one Actor in the caller's Project transaction.
#[derive(Clone, Copy)]
pub(crate) struct EventWriter<'a> {
    pub tx: &'a Transaction<'a>,
    pub project: Uuid,
    actor: ActorName<'a>,
    import: Option<(Uuid, &'a StoreTime)>,
}

impl<'a> EventWriter<'a> {
    pub(crate) fn live(tx: &'a Transaction<'_>, project: Uuid, actor: ActorName<'a>) -> Self {
        Self {
            tx,
            project,
            actor,
            import: None,
        }
    }

    pub(crate) fn imported(
        tx: &'a Transaction<'_>,
        project: Uuid,
        actor: ActorName<'a>,
        run: Uuid,
        at: &'a StoreTime,
    ) -> Self {
        Self {
            tx,
            project,
            actor,
            import: Some((run, at)),
        }
    }

    pub(crate) fn record(self, event: Event) -> Result<()> {
        self.actor
            .validate("Pass a single-line name with --actor or set BIRKA_ACTOR.")?;
        let now;
        let (import, at) = if let Some((id, at)) = self.import {
            (Some(id), at.as_str())
        } else {
            now = StoreTime::now();
            (None, now.as_str())
        };
        let payload = StoredEvent { import, event };
        self.tx.execute(
            "INSERT INTO events (id, project_id, at, actor, actor_prefix_len, payload, issue_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![Uuid::now_v7(), self.project, at, self.actor.full, self.actor.prefix_len, serde_json::to_string(&payload)?, payload.event.issue_id()],
        )?;
        #[cfg(feature = "testing")]
        fail::fail_point!("after-event");
        payload.event.apply(self.tx, self.project, self.actor, at)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Event {
    ProjectCreated {
        name: String,
    },
    ProjectRenamed {
        old_name: String,
        name: String,
    },
    Imported {
        source: String,
        created: usize,
        skipped: usize,
    },
    LabelCreated {
        label: Label,
    },
    LabelEdited {
        old_name: String,
        label: Label,
    },
    LabelDeleted {
        name: String,
    },
    IssueCreated {
        id: Uuid,
        number: i64,
        title: String,
        body: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        labels: Vec<String>,
    },
    IssueEdited {
        id: Uuid,
        title: Option<String>,
        body: Option<String>,
        #[serde(default, skip_serializing_if = "LabelChanges::is_empty")]
        labels: LabelChanges,
    },
    ParentChanged {
        id: Uuid,
        parent: Option<Uuid>,
    },
    IssueMoved {
        id: Uuid,
        parent: Uuid,
        position: i64,
    },
    BlockerAdded {
        id: Uuid,
        blocker: Uuid,
    },
    BlockerRemoved {
        id: Uuid,
        blocker: Uuid,
    },
    IssueClaimed {
        id: Uuid,
    },
    AssigneeChanged {
        id: Uuid,
        assignee: Option<String>,
    },
    ExternalRefAdded {
        id: Uuid,
        reference: ExternalRef,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        related_only: bool,
    },
    ExternalRefRemoved {
        id: Uuid,
        reference: ExternalRef,
    },
    IssueClosed {
        id: Uuid,
        reason: CloseReason,
    },
    IssueReopened {
        id: Uuid,
    },
    CommentAdded {
        issue_id: Uuid,
        id: Uuid,
        body: String,
        standalone: bool,
    },
}

impl Event {
    /// The Issue this event changes. Project and Label events have none.
    pub(crate) fn issue_id(&self) -> Option<Uuid> {
        match self {
            Self::ProjectCreated { .. }
            | Self::ProjectRenamed { .. }
            | Self::Imported { .. }
            | Self::LabelCreated { .. }
            | Self::LabelEdited { .. }
            | Self::LabelDeleted { .. } => None,
            Self::IssueCreated { id, .. }
            | Self::IssueEdited { id, .. }
            | Self::ParentChanged { id, .. }
            | Self::IssueMoved { id, .. }
            | Self::BlockerAdded { id, .. }
            | Self::BlockerRemoved { id, .. }
            | Self::IssueClaimed { id }
            | Self::AssigneeChanged { id, .. }
            | Self::ExternalRefAdded { id, .. }
            | Self::ExternalRefRemoved { id, .. }
            | Self::IssueClosed { id, .. }
            | Self::IssueReopened { id }
            | Self::CommentAdded { issue_id: id, .. } => Some(*id),
        }
    }

    /// The name a Project had before its latest rename, if it was ever renamed.
    pub(crate) fn previous_name(conn: &Connection, project: Uuid) -> Result<Option<String>> {
        let mut select =
            conn.prepare("SELECT payload FROM events WHERE project_id = ?1 ORDER BY seq DESC")?;
        let mut rows = select.query([project])?;
        while let Some(row) = rows.next()? {
            if let Self::ProjectRenamed { old_name, .. } =
                serde_json::from_str(&row.get::<_, String>(0)?)?
            {
                return Ok(Some(old_name));
            }
        }
        Ok(None)
    }

    pub(crate) fn replay(tx: &Transaction<'_>) -> Result<u64> {
        let mut select = tx.prepare(
            "SELECT seq, project_id, actor, actor_prefix_len, at, payload FROM events ORDER BY seq",
        )?;
        let mut rows = select.query([])?;
        let mut replayed = 0;
        while let Some(row) = rows.next()? {
            let seq: i64 = row.get("seq")?;
            Self::replay_row(tx, row)
                .map_err(|e| e.context(format!("Cannot replay Store event {seq}.")))?;
            replayed += 1;
        }
        Ok(replayed)
    }

    fn replay_row(tx: &Transaction<'_>, row: &Row<'_>) -> Result<()> {
        let event: Self = serde_json::from_str(&row.get::<_, String>("payload")?)?;
        event.apply(
            tx,
            row.get("project_id")?,
            ActorName {
                full: &row.get::<_, String>("actor")?,
                prefix_len: row.get("actor_prefix_len")?,
            },
            &row.get::<_, String>("at")?,
        )
    }

    pub(crate) fn record<'a>(
        self,
        tx: &Transaction<'_>,
        project: Uuid,
        actor: impl Into<ActorName<'a>>,
    ) -> Result<()> {
        EventWriter::live(tx, project, actor.into()).record(self)
    }

    fn apply(
        &self,
        tx: &Transaction<'_>,
        project: Uuid,
        actor: ActorName<'_>,
        at: &str,
    ) -> Result<()> {
        match self {
            Self::Imported { .. } => {} // The preceding events already projected the snapshot.
            Self::ProjectCreated { name } => {
                tx.execute(
                    "INSERT INTO projects (id, name) VALUES (?1, ?2)",
                    params![project, name],
                )?;
            }
            Self::ProjectRenamed { name, .. } => {
                tx.execute(
                    "UPDATE projects SET name = ?2 WHERE id = ?1",
                    params![project, name],
                )?;
            }
            Self::LabelCreated { label } => label.insert(tx, project)?,
            Self::LabelEdited { old_name, label } => label.update(tx, project, old_name, at)?,
            Self::LabelDeleted { name } => Label::delete(tx, project, name, at)?,
            Self::IssueCreated {
                id,
                number,
                title,
                body,
                labels,
            } => {
                tx.execute(
                    "INSERT INTO issues (id, project_id, number, title, body, author, created_at, updated_at, revision)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, 1)",
                    params![id, project, number, title, body, actor.full, at],
                )?;
                update_issue_labels(tx, project, *id, labels, &[])?;
            }
            Self::IssueEdited {
                id,
                title,
                body,
                labels,
            } => {
                let revises = IssueEdit::changes_revision(title.as_deref(), body.as_deref());
                tx.query_row(
                    "UPDATE issues SET title = COALESCE(?3, title), body = COALESCE(?4, body),
                     updated_at = ?5, revision = revision + ?6
                     WHERE project_id = ?1 AND id = ?2 RETURNING id",
                    params![project, id, title, body, at, revises],
                    |_| Ok(()),
                )?;
                update_issue_labels(tx, project, *id, &labels.add, &labels.remove)?;
            }
            Self::ParentChanged { id, parent } => apply_parent(tx, project, *id, *parent, at)?,
            Self::IssueMoved {
                id,
                parent,
                position,
            } => {
                apply_move(tx, project, *id, *parent, *position, at)?;
            }
            Self::BlockerAdded { id, blocker } => {
                apply_blocker(tx, project, *id, *blocker)?;
                touch_issue(tx, project, *id, at)?;
            }
            Self::BlockerRemoved { id, blocker } => {
                tx.query_row(
                    "DELETE FROM issue_blockers WHERE issue_id = ?1 AND blocker_id = ?2 RETURNING issue_id",
                    params![id, blocker],
                    |_| Ok(()),
                )?;
                touch_issue(tx, project, *id, at)?;
            }
            Self::IssueClaimed { id } => set_assignee(tx, project, *id, Some(actor), at)?,
            Self::AssigneeChanged { id, assignee } => {
                let assignee = assignee.as_deref().map(ActorName::from);
                set_assignee(tx, project, *id, assignee, at)?;
            }
            Self::ExternalRefAdded {
                id,
                reference,
                related_only,
            } => reference.attach(tx, project, *id, at, *related_only)?,
            Self::ExternalRefRemoved { id, reference } => reference.detach(tx, project, *id, at)?,
            Self::IssueClosed { id, reason } => {
                set_close_reason(tx, project, *id, Some(*reason), at)?;
            }
            Self::IssueReopened { id } => {
                set_close_reason(tx, project, *id, None, at)?;
                set_assignee(tx, project, *id, None, at)?;
            }
            Self::CommentAdded {
                issue_id,
                id,
                body,
                standalone,
            } => {
                touch_issue(tx, project, *issue_id, at)?;
                tx.execute(
                    "INSERT INTO comments (id, issue_id, author, at, body, standalone, author_prefix_len)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![id, issue_id, actor.full, at, body, standalone, actor.prefix_len],
                )?;
            }
        }
        Ok(())
    }
}

/// Projects a close or reopen. `closed_at` follows the reason.
fn set_close_reason(
    tx: &Transaction<'_>,
    project: Uuid,
    id: Uuid,
    reason: Option<CloseReason>,
    at: &str,
) -> rusqlite::Result<()> {
    tx.query_row(
        "UPDATE issues SET close_reason = ?3,
         closed_at = CASE WHEN ?3 IS NOT NULL THEN ?4 END, updated_at = ?4
         WHERE project_id = ?1 AND id = ?2 RETURNING id",
        params![project, id, reason.map(CloseReason::as_str), at],
        |_| Ok(()),
    )
}

/// Projects a Claim or reassignment. `claimed_at` follows the assignee.
fn set_assignee(
    tx: &Transaction<'_>,
    project: Uuid,
    id: Uuid,
    assignee: Option<ActorName<'_>>,
    at: &str,
) -> rusqlite::Result<()> {
    tx.query_row(
        "UPDATE issues SET assignee = ?3, assignee_prefix_len = ?4,
         claimed_at = CASE WHEN ?3 IS NOT NULL THEN ?5 END, updated_at = ?5
         WHERE project_id = ?1 AND id = ?2 RETURNING id",
        params![
            project,
            id,
            assignee.map(|a| a.full),
            assignee.and_then(|a| a.prefix_len),
            at
        ],
        |_| Ok(()),
    )
}

pub(crate) fn touch_issue(
    tx: &Transaction<'_>,
    project: Uuid,
    id: Uuid,
    at: &str,
) -> rusqlite::Result<()> {
    tx.query_row(
        "UPDATE issues SET updated_at = ?3 WHERE project_id = ?1 AND id = ?2 RETURNING id",
        params![project, id, at],
        |_| Ok(()),
    )
}
