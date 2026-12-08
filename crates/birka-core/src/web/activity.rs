use serde::Serialize;
use uuid::Uuid;

use super::{ActorView, markdown::Markdown};
use crate::{CloseReason, HistoryKind, LabelChanges, Result, history::issue_history};

#[derive(Serialize)]
pub(super) struct ActivityEntry {
    seq: i64,
    at: String,
    actor: ActorView,
    #[serde(flatten)]
    detail: Detail,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Detail {
    Created {
        title: String,
        labels: Vec<String>,
    },
    Edited {
        title: Option<String>,
        body_changed: bool,
        revision: Option<u64>,
        labels: LabelChanges,
    },
    ParentChanged {
        parent: Option<String>,
    },
    Moved {
        parent: String,
        position: i64,
    },
    BlockerAdded {
        blocker: String,
    },
    BlockerRemoved {
        blocker: String,
    },
    Claimed,
    Assigned {
        assignee: Option<ActorView>,
    },
    RefAdded {
        reference: String,
    },
    RefRemoved {
        reference: String,
    },
    Closed {
        reason: CloseReason,
    },
    Reopened,
    Comment {
        html: String,
    },
}

pub(super) fn read(md: &Markdown<'_>, id: Uuid) -> Result<(ActorView, Vec<ActivityEntry>)> {
    let events = issue_history(md.tx, id)?;
    let mut entries = Vec::with_capacity(events.len());
    let mut revision = 1;
    for event in events {
        let actor = event.actor_name().into();
        let detail = match event.kind {
            HistoryKind::IssueCreated { title, labels, .. } => Detail::Created { title, labels },
            HistoryKind::IssueEdited {
                title,
                body,
                labels,
                ..
            } => {
                let revision = event.changes_revision.then(|| {
                    revision += 1;
                    revision
                });
                Detail::Edited {
                    title,
                    body_changed: body.is_some(),
                    revision,
                    labels,
                }
            }
            HistoryKind::ParentChanged { parent, .. } => Detail::ParentChanged {
                parent: parent.map(|p| p.number.to_string()),
            },
            HistoryKind::IssueMoved {
                parent, position, ..
            } => Detail::Moved {
                parent: parent.number.to_string(),
                position,
            },
            HistoryKind::BlockerAdded { blocker, .. } => Detail::BlockerAdded {
                blocker: blocker.number.to_string(),
            },
            HistoryKind::BlockerRemoved { blocker, .. } => Detail::BlockerRemoved {
                blocker: blocker.number.to_string(),
            },
            HistoryKind::IssueClaimed { .. } => Detail::Claimed,
            HistoryKind::AssigneeChanged { .. } => Detail::Assigned {
                assignee: event.assignee_name().map(ActorView::from),
            },
            HistoryKind::ExternalRefAdded { reference, .. } => Detail::RefAdded {
                reference: reference.to_string(),
            },
            HistoryKind::ExternalRefRemoved { reference, .. } => Detail::RefRemoved {
                reference: reference.to_string(),
            },
            HistoryKind::IssueClosed { reason, .. } => Detail::Closed { reason },
            HistoryKind::IssueReopened { .. } => Detail::Reopened,
            HistoryKind::CommentAdded { body, .. } => Detail::Comment {
                html: md.render(&body)?,
            },
            HistoryKind::ActorDisplayNameSet { .. }
            | HistoryKind::ProjectCreated { .. }
            | HistoryKind::ProjectRenamed { .. }
            | HistoryKind::ProjectArchived { .. }
            | HistoryKind::ProjectUnarchived { .. }
            | HistoryKind::Imported { .. }
            | HistoryKind::LabelCreated { .. }
            | HistoryKind::LabelEdited { .. }
            | HistoryKind::LabelDeleted { .. } => continue,
        };
        entries.push(ActivityEntry {
            seq: event.seq,
            at: event.at,
            actor,
            detail,
        });
    }
    let author = entries
        .first()
        .ok_or_else(|| {
            crate::Error::new(
                crate::ErrorCode::Internal,
                "The Issue has no creation event.",
            )
        })?
        .actor
        .clone();
    Ok((author, entries))
}
