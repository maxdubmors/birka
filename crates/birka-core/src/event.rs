use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Row, Transaction, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{ActorName, Result};

mod payload;
pub use payload::{CloseReason, ExternalRef, Label, LabelChanges};
pub(crate) use payload::{IssueEdited, name_key};
pub(crate) use projection::last_position;
pub(crate) use read::{EventFilter, latest, project_has_actor, read};

#[cfg(test)]
mod payload_tests;
#[cfg(test)]
mod project_tests;
mod projection;
mod read;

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
struct StoredEvent {
    #[serde(skip_serializing_if = "Option::is_none")]
    import: Option<Uuid>,
    #[serde(flatten)]
    event: Event,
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

    pub(crate) fn set_display_name(self, name: &crate::actor::DisplayName) -> Result<()> {
        let current = crate::actor::DisplayName::read(self.tx, self.actor.full)?;
        if !name.replaces(current.as_ref()) {
            return Ok(());
        }
        self.append(Event::ActorDisplayNameSet {
            actor: self.actor.full.to_owned(),
            display_name: (!name.value.is_empty()).then(|| name.value.clone()),
            source: name.source.clone(),
        })
    }

    pub(crate) fn record(self, event: Event) -> Result<()> {
        self.append(event)?;
        if let Some(name) = self.actor.snapshot {
            self.set_display_name(name)?;
        }
        Ok(())
    }

    fn append(self, event: Event) -> Result<()> {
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
            "INSERT INTO events (id, project_id, at, actor, actor_prefix_len, payload, issue_id, assigned_actor) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![Uuid::now_v7(), self.project, at, self.actor.full, self.actor.prefix_len, serde_json::to_string(&payload)?, payload.event.issue_id(), payload.event.assigned_actor(self.actor.full)],
        )?;
        #[cfg(feature = "testing")]
        fail::fail_point!("after-event");
        payload.event.apply(self.tx, self.project, self.actor, at)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Event {
    ActorDisplayNameSet {
        actor: String,
        display_name: Option<String>,
        source: String,
    },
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
        #[serde(flatten)]
        edit: IssueEdited,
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
    pub(crate) fn assigned_actor<'a>(&'a self, signer: &'a str) -> Option<&'a str> {
        match self {
            Self::IssueClaimed { .. } => Some(signer),
            Self::AssigneeChanged { assignee, .. } => assignee.as_deref(),
            _ => None,
        }
    }

    /// The Issue this event changes. Project and Label events have none.
    pub(crate) fn issue_id(&self) -> Option<Uuid> {
        match self {
            Self::ActorDisplayNameSet { .. }
            | Self::ProjectCreated { .. }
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

    pub(crate) fn rebuild(tx: &Transaction<'_>) -> Result<u64> {
        projection::clear(tx)?;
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
            ActorName::stored(
                &row.get::<_, String>("actor")?,
                row.get("actor_prefix_len")?,
            ),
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
}
