use chrono::{SecondsFormat, Utc};
use rusqlite::{Row, Transaction, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    CloseReason, Error, ErrorCode, Label, LabelChanges, Result, label::update_issue_labels,
};

#[cfg(test)]
mod project_tests;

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
    LabelCreated {
        label: Label,
    },
    LabelEdited {
        key: String,
        label: Label,
    },
    LabelDeleted {
        key: String,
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
    pub(crate) fn replay(tx: &Transaction<'_>) -> Result<u64> {
        let mut select =
            tx.prepare("SELECT seq, project_id, actor, at, payload FROM events ORDER BY seq")?;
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
            &row.get::<_, String>("actor")?,
            &row.get::<_, String>("at")?,
        )
    }

    pub(crate) fn record(&self, tx: &Transaction<'_>, project: Uuid, actor: &str) -> Result<()> {
        if actor.is_empty() || actor.contains(char::is_control) {
            return Err(Error::new(
                ErrorCode::Invalid,
                "An Actor must be nonempty and contain no control characters.",
            )
            .with_hint("Pass a single-line name with --actor or set BIRKA_ACTOR."));
        }
        let at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        tx.execute(
            "INSERT INTO events (id, project_id, at, actor, payload) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                Uuid::now_v7(),
                project,
                at,
                actor,
                serde_json::to_string(self)?
            ],
        )?;
        self.apply(tx, project, actor, &at)
    }

    fn apply(&self, tx: &Transaction<'_>, project: Uuid, actor: &str, at: &str) -> Result<()> {
        match self {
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
            Self::LabelEdited { key, label } => label.update(tx, project, key, at)?,
            Self::LabelDeleted { key } => Label::delete(tx, project, key, at)?,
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
                    params![id, project, number, title, body, actor, at],
                )?;
                update_issue_labels(tx, project, *id, labels, &[])?;
            }
            Self::IssueEdited {
                id,
                title,
                body,
                labels,
            } => {
                tx.query_row(
                    "UPDATE issues SET title = COALESCE(?3, title), body = COALESCE(?4, body),
                     updated_at = ?5, revision = revision + (?3 IS NOT NULL OR ?4 IS NOT NULL)
                     WHERE project_id = ?1 AND id = ?2 RETURNING id",
                    params![project, id, title, body, at],
                    |_| Ok(()),
                )?;
                update_issue_labels(tx, project, *id, &labels.add, &labels.remove)?;
            }
            Self::IssueClosed { id, reason } => {
                tx.query_row(
                    "UPDATE issues SET close_reason = ?3, closed_at = ?4, updated_at = ?4
                     WHERE project_id = ?1 AND id = ?2 RETURNING id",
                    params![project, id, reason.as_str(), at],
                    |_| Ok(()),
                )?;
            }
            Self::IssueReopened { id } => {
                tx.query_row(
                    "UPDATE issues SET close_reason = NULL, closed_at = NULL, assignee = NULL,
                     claimed_at = NULL, updated_at = ?3 WHERE project_id = ?1 AND id = ?2 RETURNING id",
                    params![project, id, at],
                    |_| Ok(()),
                )?;
            }
            Self::CommentAdded {
                issue_id,
                id,
                body,
                standalone,
            } => {
                tx.query_row(
                    "UPDATE issues SET updated_at = ?3 WHERE project_id = ?1 AND id = ?2 RETURNING id",
                    params![project, issue_id, at],
                    |_| Ok(()),
                )?;
                tx.execute(
                    "INSERT INTO comments (id, issue_id, author, at, body, standalone)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![id, issue_id, actor, at, body, standalone],
                )?;
            }
        }
        Ok(())
    }
}
