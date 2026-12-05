use std::collections::BTreeMap;

use rusqlite::{
    Connection, OptionalExtension, Row, params, params_from_iter,
    types::{Value, ValueRef},
};
use serde::Serialize;
use uuid::Uuid;

use super::{ActorView, FilterOptions, IssueLink};
use crate::{
    LabelFilter, ListFilters, Result,
    label::find_label,
    sql::{bind, json_column},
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
        // The same snapshot resolves the URL's filters, so choices and selections agree.
        filter_options: FilterOptions,
        /// Alternate spellings from this URL mapped to the Project's display names.
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        label_aliases: BTreeMap<String, String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        former_assignee: Option<ActorView>,
    },
    Location {
        parent: Option<String>,
    },
    MissingIssue,
}

// Declaration order is the display order of the nonempty groups.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum GroupKind {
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
pub(super) struct ChildCount {
    pub(super) closed: usize,
    pub(super) total: usize,
}

#[derive(Serialize)]
pub(super) struct IssueRow {
    #[serde(flatten)]
    pub(super) issue: IssueLink,
    pub(super) children: ChildCount,
    open_blockers: Vec<String>,
    labels: Vec<String>,
    assignee: Option<ActorView>,
    updated_at: String,
}

impl IssueRow {
    fn grouped(row: &Row<'_>) -> rusqlite::Result<(GroupKind, Self)> {
        let assignee = (row.get_ref("assignee")? != ValueRef::Null)
            .then(|| ActorView::assignee(row))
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

fn rows(
    tx: &Connection,
    mut values: Vec<Value>,
    context: &str,
    order: &str,
    filters: &ListFilters,
) -> rusqlite::Result<Vec<(GroupKind, IssueRow)>> {
    let conditions = filters.conditions(&mut values);
    let sql = format!(
        "SELECT CAST(i.number AS TEXT) AS number, i.title, i.close_reason, i.assignee, COALESCE(i.assignee_prefix_len, {prefix}) AS assignee_prefix_len, d.display_name, d.source, i.updated_at,
                count(c.id) AS children, count(c.close_reason) AS closed_children,
                (SELECT json_group_array(CAST(number AS TEXT) ORDER BY number) FROM blocker_states
                 WHERE issue_id = i.id AND is_open) AS open_blockers,
                (SELECT json_group_array(l.name ORDER BY l.name_key) FROM issue_labels il
                 JOIN labels l USING (project_id, name_key) WHERE il.issue_id = i.id) AS labels
         FROM issues i LEFT JOIN issues c ON c.parent_id = i.id
         LEFT JOIN actor_display_names d ON d.actor = i.assignee
         WHERE {context}{conditions} GROUP BY i.id ORDER BY {order}",
         prefix = crate::actor::session_prefix!("i.assignee"),
    );
    tx.prepare(&sql)?
        .query_map(params_from_iter(values), IssueRow::grouped)?
        .collect()
}

pub(super) fn tree_rows(
    tx: &Connection,
    project: Uuid,
    number: i64,
    filters: &ListFilters,
) -> rusqlite::Result<Vec<(GroupKind, IssueRow)>> {
    let mut values = Vec::new();
    let p = bind(&mut values, project.into());
    let n = bind(&mut values, number.into());
    rows(
        tx,
        values,
        &format!("i.parent_id = (SELECT id FROM issues WHERE project_id = {p} AND number = {n})"),
        "i.position",
        filters,
    )
}

impl ListScope {
    pub(super) fn list(
        self,
        tx: &Connection,
        project: Uuid,
        filters: &ListFilters,
    ) -> Result<IssueList> {
        let (breadcrumbs, rows) = match self {
            Self::Around(number) => return locate(tx, project, number),
            Self::Tree(number) => {
                let path = ancestry(tx, project, number)?;
                if path.is_empty() {
                    return Ok(IssueList::MissingIssue);
                }
                (path, tree_rows(tx, project, number, filters)?)
            }
            Self::All | Self::Loose => {
                let mut values = Vec::new();
                let p = bind(&mut values, project.into());
                let mut context = format!("i.project_id = {p}");
                if matches!(self, Self::Loose) {
                    context.push_str(" AND i.parent_id IS NULL AND c.id IS NULL");
                }
                (
                    vec![],
                    rows(
                        tx,
                        values,
                        &context,
                        "i.updated_at DESC, i.number DESC",
                        filters,
                    )?,
                )
            }
        };
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for (kind, issue) in rows {
            groups.entry(kind).or_default().push(issue);
        }
        let filter_options = FilterOptions::read(tx, project)?;
        let former_assignee =
            ActorView::former_assignee(tx, project, &filters.assignee, &filter_options.assignees)?;
        Ok(IssueList::Groups {
            breadcrumbs,
            filter_options,
            label_aliases: label_aliases(tx, project, &filters.labels)?,
            former_assignee,
            groups: groups
                .into_iter()
                .map(|(kind, issues)| IssueGroup { kind, issues })
                .collect(),
        })
    }
}

/// Maps each URL spelling that differs from its Label's display name to that name.
fn label_aliases(
    tx: &Connection,
    project: Uuid,
    filter: &LabelFilter,
) -> Result<BTreeMap<String, String>> {
    let LabelFilter::AllOf(names) = filter else {
        return Ok(BTreeMap::new());
    };
    let mut aliases = BTreeMap::new();
    for name in names {
        if let Some(label) = find_label(tx, project, name)?
            && label.name != *name
        {
            aliases.insert(name.clone(), label.name);
        }
    }
    Ok(aliases)
}
