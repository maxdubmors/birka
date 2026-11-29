use birka_core::Result;
use serde::Deserialize;

use super::{Author, Comment, graphql::unavailable};

/// Selected with every Issue, so a duplicate costs no request of its own.
pub(super) const FIELDS: &str = "duplicateOf { url }
    timelineItems(last: 1, itemTypes: [CLOSED_EVENT]) {
        nodes { ... on ClosedEvent {
            actor { login }
            duplicateOf { ... on Issue { url } ... on PullRequest { url } }
        } }
    }";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Duplicate {
    duplicate_of: Option<Link>,
    timeline_items: ClosedEvents,
}

#[derive(Deserialize)]
struct ClosedEvents {
    nodes: Vec<ClosedEvent>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClosedEvent {
    actor: Option<Author>,
    duplicate_of: Option<Link>,
}

#[derive(Deserialize)]
struct Link {
    url: String,
}

impl Duplicate {
    /// The snapshot has no duplicate reason, so the link to the original becomes a comment.
    pub(super) fn into_comment(mut self, number: i64, closed_at: Option<&str>) -> Result<Comment> {
        let close = self.timeline_items.nodes.pop().unwrap_or_default();
        // Issue.duplicateOf points to an Issue. The closing event can also point to a PR.
        let target = self.duplicate_of.or(close.duplicate_of).ok_or_else(|| {
            unavailable(format!("Cannot read the original for duplicate #{number}."))
        })?;
        let created_at = closed_at
            .ok_or_else(|| unavailable(format!("Missing closure time for duplicate #{number}.")))?;
        Ok(Comment {
            author: close.actor,
            created_at: created_at.to_owned(),
            body: format!("Duplicate of {}", target.url),
        })
    }
}
