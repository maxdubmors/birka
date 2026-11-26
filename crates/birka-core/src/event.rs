use chrono::{SecondsFormat, Utc};
use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;

#[cfg(test)]
mod project_tests;

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Event {
    ProjectCreated {
        name: String,
    },
    ProjectRenamed {
        old_name: String,
        name: String,
    },
    IssueCreated {
        id: Uuid,
        number: i64,
        title: String,
        body: String,
    },
}

impl Event {
    pub(crate) fn record(&self, tx: &Transaction<'_>, project: Uuid, actor: &str) -> Result<()> {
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
            Self::IssueCreated {
                id,
                number,
                title,
                body,
            } => {
                tx.execute(
                    "INSERT INTO issues (id, project_id, number, title, body, author, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![id, project, number, title, body, actor, at],
                )?;
            }
        }
        Ok(())
    }
}
