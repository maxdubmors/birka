use birka_core::Result;
use serde::Deserialize;

use super::{
    Author, Comment, Issue,
    graphql::{NodeData, query, unavailable},
};

const DOCUMENT: &str = "query ImportDuplicate($id: ID!) {
    node(id: $id) { ... on Issue {
        duplicateOf { url }
        timelineItems(last: 1, itemTypes: [CLOSED_EVENT]) {
            nodes { ... on ClosedEvent {
                actor { login }
                duplicateOf { ... on Issue { url } ... on PullRequest { url } }
            } }
        }
    } }
}";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Duplicate {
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

pub(super) fn comment(issue: &Issue) -> Result<Comment> {
    let data: NodeData<Duplicate> = query(DOCUMENT, &[("id", &issue.id)])?;
    let close = data
        .node
        .timeline_items
        .nodes
        .into_iter()
        .next()
        .unwrap_or_default();
    // Issue.duplicateOf points to an Issue. The closing event can also point to a PR.
    let target = data
        .node
        .duplicate_of
        .or(close.duplicate_of)
        .ok_or_else(|| {
            unavailable(format!(
                "Cannot read the original for duplicate #{}.",
                issue.number
            ))
        })?;
    let closed_at = issue.closed_at.clone().ok_or_else(|| {
        unavailable(format!(
            "Missing closure time for duplicate #{}.",
            issue.number
        ))
    })?;
    Ok(Comment {
        author: close.actor,
        created_at: closed_at,
        body: format!("Duplicate of {}", target.url),
    })
}
