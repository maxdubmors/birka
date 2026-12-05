use rusqlite::Connection;
use serde::Serialize;
use uuid::Uuid;

use super::{
    ActorView, IssueLink,
    activity::ActivityEntry,
    list::{ChildCount, GroupKind, tree_rows},
    markdown::Markdown,
};
use crate::{ExternalRef, ListFilters, ListState, Result, issue::find_numbered};

#[cfg(test)]
mod tests;

#[derive(Serialize)]
pub struct IssuePanel {
    issue: Option<PanelIssue>,
}

#[derive(Serialize)]
struct PanelIssue {
    #[serde(flatten)]
    heading: IssueLink,
    close_reason: Option<String>,
    assignee: Option<ActorView>,
    labels: Vec<String>,
    author: ActorView,
    revision: u64,
    body_html: String,
    progress: ChildCount,
    children: Vec<PanelChild>,
    blocked_by: Vec<IssueLink>,
    blocks: Vec<IssueLink>,
    external_refs: Vec<PanelReference>,
    activity: Vec<ActivityEntry>,
}

#[derive(Serialize)]
struct PanelChild {
    #[serde(flatten)]
    issue: IssueLink,
    progress: ChildCount,
    frontier: bool,
}

#[derive(Serialize)]
struct PanelReference {
    label: String,
    href: Option<String>,
}

impl From<ExternalRef> for PanelReference {
    fn from(reference: ExternalRef) -> Self {
        // External references are opaque CLI input. Keep a non-web destination
        // visible as text, including its original URL.
        if let Some(url) = reference.url.as_deref()
            && ammonia::Url::parse(url)
                .is_ok_and(|parsed| matches!(parsed.scheme(), "http" | "https"))
        {
            return Self {
                label: format!("{}:{}", reference.system, reference.key),
                href: reference.url,
            };
        }
        Self {
            label: reference.to_string(),
            href: None,
        }
    }
}

fn blockers(tx: &Connection, id: Uuid) -> rusqlite::Result<(Vec<IssueLink>, Vec<IssueLink>)> {
    let mut select = tx.prepare(
        "SELECT CAST(i.number AS TEXT) AS number, i.title, i.close_reason, edge.incoming
         FROM (SELECT blocker_id AS id, 1 AS incoming FROM issue_blockers WHERE issue_id = ?1
               UNION ALL SELECT issue_id, 0 FROM issue_blockers WHERE blocker_id = ?1) edge
         JOIN issues i ON i.id = edge.id ORDER BY i.number",
    )?;
    let mut rows = select.query([id])?;
    let (mut blocked_by, mut blocks) = (Vec::new(), Vec::new());
    while let Some(row) = rows.next()? {
        let direction = if row.get("incoming")? {
            &mut blocked_by
        } else {
            &mut blocks
        };
        direction.push(IssueLink::from_row(row)?);
    }
    Ok((blocked_by, blocks))
}

impl IssuePanel {
    pub(super) fn read(tx: &Connection, project: Option<Uuid>, number: i64) -> Result<Self> {
        let Some(project) = project else {
            return Ok(Self { issue: None });
        };
        let Some(fields) = find_numbered(tx, project, number)?.map(|issue| issue.fields) else {
            return Ok(Self { issue: None });
        };
        let assignee = fields.assignee_name().map(ActorView::from);
        let markdown = Markdown::for_issue(tx, project, fields.id)?;
        let body_html = markdown.render(&fields.body)?;
        let activity = super::activity::read(&markdown, fields.id)?;
        let author = activity
            .first()
            .ok_or_else(|| {
                crate::Error::new(
                    crate::ErrorCode::Internal,
                    "The Issue has no creation event.",
                )
            })?
            .actor
            .clone();
        let (blocked_by, blocks) = blockers(tx, fields.id)?;
        let all = ListFilters {
            state: ListState::All,
            ..ListFilters::default()
        };
        let children: Vec<_> = tree_rows(tx, project, number, &all)?
            .into_iter()
            .map(|(kind, row)| PanelChild {
                issue: row.issue,
                progress: row.children,
                frontier: kind == GroupKind::Frontier,
            })
            .collect();
        let progress = ChildCount {
            closed: children
                .iter()
                .filter(|child| child.issue.state == "closed")
                .count(),
            total: children.len(),
        };
        Ok(Self {
            issue: Some(PanelIssue {
                heading: IssueLink {
                    number: fields.number.to_string(),
                    state: fields.state,
                    title: fields.heading.title,
                },
                close_reason: fields.close_reason,
                assignee,
                labels: fields.labels,
                author,
                revision: fields.revision,
                body_html,
                progress,
                children,
                blocked_by,
                blocks,
                external_refs: fields
                    .external_refs
                    .into_iter()
                    .map(PanelReference::from)
                    .collect(),
                activity,
            }),
        })
    }
}
