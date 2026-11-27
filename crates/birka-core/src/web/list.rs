use std::collections::BTreeMap;

use rusqlite::{
    Connection, OptionalExtension, Row, params, params_from_iter,
    types::{Value, ValueRef},
};
use serde::Serialize;
use uuid::Uuid;

use super::{Assignee, IssueLink};
use crate::{
    Result,
    issue::{bind, json_column},
};

#[derive(Debug, Clone, Copy)]
pub enum ListScope {
    All,
    Loose,
    Tree(i64),
    /// Resolve the short permalink to its containing list.
    Around(i64),
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IssueList {
    Groups {
        breadcrumbs: Vec<IssueLink>,
        groups: Vec<IssueGroup>,
    },
    Location {
        parent: Option<String>,
    },
    MissingIssue,
}

// Declaration order is the display order of the nonempty groups.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum GroupKind {
    Frontier,
    InProgress,
    Blocked,
    Closed,
}

#[derive(Serialize)]
pub struct IssueGroup {
    kind: GroupKind,
    issues: Vec<IssueRow>,
}

#[derive(Serialize)]
struct ChildCount {
    closed: u64,
    total: u64,
}

#[derive(Serialize)]
struct IssueRow {
    #[serde(flatten)]
    issue: IssueLink,
    children: ChildCount,
    open_blockers: Vec<String>,
    labels: Vec<String>,
    assignee: Option<Assignee>,
    updated_at: String,
}

impl IssueRow {
    fn grouped(row: &Row<'_>) -> rusqlite::Result<(GroupKind, Self)> {
        let assignee = (row.get_ref("assignee")? != ValueRef::Null)
            .then(|| Assignee::from_row(row))
            .transpose()?;
        let open_blockers: Vec<String> = json_column(row, "open_blockers")?;
        let issue = IssueLink::from_row(row)?;
        let kind = if issue.state == "closed" {
            GroupKind::Closed
        } else if assignee.is_some() {
            GroupKind::InProgress
        } else if open_blockers.is_empty() {
            GroupKind::Frontier
        } else {
            GroupKind::Blocked
        };
        Ok((
            kind,
            Self {
                issue,
                assignee,
                open_blockers,
                children: ChildCount {
                    closed: row.get("closed_children")?,
                    total: row.get("children")?,
                },
                labels: json_column(row, "labels")?,
                updated_at: row.get("updated_at")?,
            },
        ))
    }
}

fn ancestry(tx: &Connection, project: Uuid, number: i64) -> rusqlite::Result<Vec<IssueLink>> {
    tx.prepare(
        "WITH RECURSIVE path(number, title, close_reason, parent_id, depth) AS (
             SELECT number, title, close_reason, parent_id, 0 FROM issues WHERE project_id = ?1 AND number = ?2
             UNION ALL
             SELECT p.number, p.title, p.close_reason, p.parent_id, path.depth + 1
             FROM path JOIN issues p ON p.id = path.parent_id
         ) SELECT CAST(number AS TEXT) AS number, title, close_reason FROM path ORDER BY depth DESC",
    )?
    .query_map(params![project, number], IssueLink::from_row)?
    .collect()
}

/// Finds the list that contains a short permalink's Issue: its parent's tree,
/// or the all-Issues view for a root.
fn locate(tx: &Connection, project: Uuid, number: i64) -> Result<IssueList> {
    let parent = tx
        .query_row(
            "SELECT CAST(p.number AS TEXT) FROM issues i LEFT JOIN issues p ON p.id = i.parent_id
             WHERE i.project_id = ?1 AND i.number = ?2",
            params![project, number],
            |row| row.get(0),
        )
        .optional()?;
    Ok(
        parent.map_or(IssueList::MissingIssue, |parent| IssueList::Location {
            parent,
        }),
    )
}

impl ListScope {
    pub(super) fn list(self, tx: &Connection, project: Uuid) -> Result<IssueList> {
        let mut values = vec![Value::from(project)];
        let flat_order = "i.updated_at DESC, i.number DESC";
        let (breadcrumbs, filter, order) = match self {
            Self::Around(number) => return locate(tx, project, number),
            Self::Tree(number) => {
                let path = ancestry(tx, project, number)?;
                if path.is_empty() {
                    return Ok(IssueList::MissingIssue);
                }
                let n = bind(&mut values, number.into());
                (
                    path,
                    format!(
                        "AND i.parent_id = (SELECT id FROM issues WHERE project_id = ?1 AND number = {n})"
                    ),
                    "i.position",
                )
            }
            Self::Loose => (
                vec![],
                "AND i.parent_id IS NULL AND c.id IS NULL".into(),
                flat_order,
            ),
            Self::All => (vec![], String::new(), flat_order),
        };
        let sql = format!(
            "SELECT CAST(i.number AS TEXT) AS number, i.title, i.close_reason, i.assignee, i.assignee_prefix_len, i.updated_at,
                    count(c.id) AS children, count(c.close_reason) AS closed_children,
                    (SELECT json_group_array(CAST(number AS TEXT) ORDER BY number) FROM blocker_states
                     WHERE issue_id = i.id AND is_open) AS open_blockers,
                    (SELECT json_group_array(l.name ORDER BY l.name_key) FROM issue_labels il
                     JOIN labels l USING (project_id, name_key) WHERE il.issue_id = i.id) AS labels
             FROM issues i LEFT JOIN issues c ON c.parent_id = i.id
             WHERE i.project_id = ?1 {filter} GROUP BY i.id ORDER BY {order}"
        );
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for row in tx
            .prepare(&sql)?
            .query_map(params_from_iter(values), IssueRow::grouped)?
        {
            let (kind, issue) = row?;
            groups.entry(kind).or_default().push(issue);
        }
        Ok(IssueList::Groups {
            breadcrumbs,
            groups: groups
                .into_iter()
                .map(|(kind, issues)| IssueGroup { kind, issues })
                .collect(),
        })
    }
}
