use birka_core::Result;
use serde::Deserialize;

use super::{Author, Comment, Issue, graphql::unavailable};

/// Selected with every Issue, so a duplicate costs no request of its own.
pub(super) const FIELDS: &str = "duplicateOf { url }
    timelineItems(last: 1, itemTypes: [CLOSED_EVENT]) {
        nodes { ... on ClosedEvent {
            actor { login }
            duplicateOf { ... on Issue { url } ... on PullRequest { url } }
        } }
    }";

#[derive(Deserialize)]
pub(super) struct ClosedEvents {
    nodes: Vec<ClosedEvent>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClosedEvent {
    actor: Option<Author>,
    duplicate_of: Option<Link>,
}

#[derive(Deserialize)]
pub(super) struct Link {
    url: String,
}

/// The snapshot has no duplicate reason, so the link to the original becomes a comment.
pub(super) fn comment(issue: &mut Issue) -> Result<Comment> {
    let close = issue.timeline_items.nodes.pop().unwrap_or_default();
    // Issue.duplicateOf points to an Issue. The closing event can also point to a PR.
    let target = issue
        .duplicate_of
        .take()
        .or(close.duplicate_of)
        .ok_or_else(|| {
            unavailable(format!(
                "Cannot read the original for duplicate #{}.",
                issue.number
            ))
        })?;
    let created_at = issue.closed_at.clone().ok_or_else(|| {
        unavailable(format!(
            "Missing closure time for duplicate #{}.",
            issue.number
        ))
    })?;
    Ok(Comment {
        author: close.actor,
        created_at,
        body: format!("Duplicate of {}", target.url),
    })
}
