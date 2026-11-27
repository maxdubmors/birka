use std::{cmp::Ordering, collections::BTreeSet};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use uuid::Uuid;

use super::{
    Blocker, ChildIssue, ExternalRef, IssueFields, IssueKey, IssueRef, IssueSelector,
    external_ref::edit_external_refs, issue_state, not_found,
};
use crate::{
    ActorName, Error, ErrorCode, Result,
    event::{Event, EventWriter},
    project::project_by_name,
};

#[derive(Clone, Debug, Default)]
pub enum ParentChange {
    #[default]
    Keep,
    Set(String),
    Clear,
}

#[derive(Clone, Debug, Default)]
pub struct RelationEdit {
    pub parent: ParentChange,
    pub add_blocked_by: Vec<String>,
    pub remove_blocked_by: Vec<String>,
    pub add_refs: Vec<ExternalRef>,
    /// Links to shared objects, such as a remote blocker, that never identify this Issue.
    pub add_related_refs: Vec<ExternalRef>,
    pub remove_refs: Vec<ExternalRef>,
}

impl RelationEdit {
    /// Records the changes to existing relations, or attaches them to a new Issue.
    pub(crate) fn record(
        &self,
        tx: &Transaction<'_>,
        project: Uuid,
        actor: ActorName<'_>,
        id: Uuid,
        current: Option<&IssueFields>,
    ) -> Result<()> {
        let writer = EventWriter::live(tx, project, actor);
        self.record_with(writer, id, current, |r| {
            related_id(tx, project, &r.parse()?)
        })
    }

    pub(crate) fn record_with(
        &self,
        writer: EventWriter<'_>,
        id: Uuid,
        current: Option<&IssueFields>,
        resolve: impl Fn(&str) -> Result<Uuid>,
    ) -> Result<()> {
        let parent = current
            .and_then(|issue| issue.parent.as_ref())
            .map(|p| p.id);
        let new_parent = match &self.parent {
            ParentChange::Keep => parent,
            ParentChange::Set(reference) => Some(resolve(reference)?),
            ParentChange::Clear => None,
        };
        if new_parent != parent {
            writer.record(Event::ParentChanged {
                id,
                parent: new_parent,
            })?;
        }
        let resolve_all = |refs: &[String]| {
            refs.iter()
                .map(|r| resolve(r))
                .collect::<Result<BTreeSet<_>>>()
        };
        edit_blockers(
            writer,
            id,
            resolve_all(&self.add_blocked_by)?,
            resolve_all(&self.remove_blocked_by)?,
        )?;
        edit_external_refs(
            writer,
            id,
            current.map_or(&[], |issue| &issue.external_refs),
            &self.add_refs,
            &self.add_related_refs,
            &self.remove_refs,
        )
    }
}

#[derive(Clone, Debug)]
pub enum MoveTo {
    Before(String),
    After(String),
    First,
    Last,
}

fn other_project() -> Error {
    Error::new(
        ErrorCode::Invalid,
        "Related Issues must belong to the same Project.",
    )
    .with_hint("Check the selected Project with birka project current and pass an Issue from it.")
}

pub(super) fn related_id(
    conn: &Connection,
    project: Uuid,
    reference: &IssueSelector,
) -> Result<Uuid> {
    if let Some(name) = &reference.qualifier
        && project_by_name(conn, name)?.id != project
    {
        return Err(other_project());
    }
    match reference.key {
        IssueKey::Id(id) => {
            let owner: Uuid = conn
                .query_row("SELECT project_id FROM issues WHERE id = ?1", [id], |r| {
                    r.get(0)
                })
                .optional()?
                .ok_or_else(not_found)?;
            if owner != project {
                return Err(other_project());
            }
            Ok(id)
        }
        IssueKey::Number(number) => conn
            .query_row(
                "SELECT id FROM issues WHERE project_id = ?1 AND number = ?2",
                params![project, number],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(not_found),
    }
}

pub(super) fn children(conn: &Connection, parent: Uuid) -> rusqlite::Result<Vec<ChildIssue>> {
    conn.prepare_cached(
        "SELECT id, number, title, close_reason IS NULL, assignee,
            (SELECT COUNT(*) FROM blocker_states b WHERE b.issue_id = i.id AND b.is_open)
         FROM issues i WHERE parent_id = ?1 ORDER BY position",
    )?
    .query_map([parent], |row| {
        Ok(ChildIssue {
            issue: IssueRef {
                id: row.get(0)?,
                number: row.get(1)?,
            },
            title: row.get(2)?,
            state: issue_state(row.get(3)?).into(),
            assignee: row.get(4)?,
            open_blockers: row.get(5)?,
        })
    })?
    .collect()
}

pub(crate) fn last_position(conn: &Connection, parent: Uuid) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT COALESCE(MAX(position), 0) FROM issues WHERE parent_id = ?1",
        [parent],
        |r| r.get(0),
    )
}

pub(super) fn move_child(
    tx: &Transaction<'_>,
    project: Uuid,
    actor: ActorName<'_>,
    issue: &IssueFields,
    to: &MoveTo,
) -> Result<()> {
    let (Some(parent), Some(current)) = (&issue.parent, issue.position) else {
        return Err(
            Error::new(ErrorCode::Invalid, "Only children have an order.")
                .with_hint("Assign a parent with birka edit --parent before moving this Issue."),
        );
    };
    let position = match to {
        MoveTo::First => 1,
        MoveTo::Last => last_position(tx, parent.id)?,
        MoveTo::Before(reference) | MoveTo::After(reference) => {
            let sibling = related_id(tx, project, &reference.parse()?)?;
            let anchor: Option<i64> = tx
                .query_row(
                    "SELECT position FROM issues WHERE id = ?1 AND parent_id = ?2",
                    params![sibling, parent.id],
                    |r| r.get(0),
                )
                .optional()?;
            // Account for the gap left by the moving child on either side of the anchor.
            match anchor.map(|p| (p, current.cmp(&p))) {
                Some((p, Ordering::Less)) => p - i64::from(matches!(to, MoveTo::Before(_))),
                Some((p, Ordering::Greater)) => p + i64::from(matches!(to, MoveTo::After(_))),
                _ => {
                    return Err(Error::new(
                        ErrorCode::Invalid,
                        "The move target must be another child of the same parent.",
                    )
                    .with_hint("Pass a sibling with --before or --after."));
                }
            }
        }
    };
    record_position(
        EventWriter::live(tx, project, actor),
        issue.id,
        parent.id,
        current,
        position,
    )
}

pub(crate) fn record_position(
    writer: EventWriter<'_>,
    id: Uuid,
    parent: Uuid,
    current: i64,
    position: i64,
) -> Result<()> {
    if position != current {
        writer.record(Event::IssueMoved {
            id,
            parent,
            position,
        })?;
    }
    Ok(())
}

enum Edge {
    Parent,
    Blocker,
}

impl Edge {
    /// Check persisted UUIDs on the common path for new events and Store rebuild.
    fn validate(&self, tx: &Transaction<'_>, project: Uuid, id: Uuid, target: Uuid) -> Result<()> {
        let (next, message, hint) = match self {
            Self::Parent => (
                "SELECT i.parent_id FROM issues i JOIN reachable r ON i.id = r.id WHERE i.parent_id IS NOT NULL",
                "This parent would create a cycle.",
                "Choose a --parent outside this Issue's subtree.",
            ),
            Self::Blocker => (
                "SELECT b.blocker_id FROM issue_blockers b JOIN reachable r ON b.issue_id = r.id",
                "This blocker would create a cycle.",
                "Use birka view <number> to choose a blocker that does not depend on this Issue.",
            ),
        };
        let sql = format!("WITH RECURSIVE reachable(id) AS (VALUES (?1) UNION {next})
            SELECT s.project_id = ?3 AND t.project_id = ?3, EXISTS(SELECT 1 FROM reachable WHERE id = ?2)
            FROM issues s JOIN issues t ON t.id = ?1 WHERE s.id = ?2");
        let (local, cycle): (bool, bool) = tx
            .prepare_cached(&sql)?
            .query_row(params![target, id, project], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .ok_or_else(not_found)?;
        if !local {
            return Err(other_project());
        }
        if cycle {
            return Err(Error::new(ErrorCode::Invalid, message).with_hint(hint));
        }
        Ok(())
    }
}

pub(crate) fn apply_blocker(
    tx: &Transaction<'_>,
    project: Uuid,
    id: Uuid,
    blocker: Uuid,
) -> Result<()> {
    Edge::Blocker.validate(tx, project, id, blocker)?;
    tx.execute(
        "INSERT INTO issue_blockers (issue_id, blocker_id) VALUES (?1, ?2)",
        params![id, blocker],
    )?;
    Ok(())
}

pub(crate) fn apply_parent(
    tx: &Transaction<'_>,
    project: Uuid,
    id: Uuid,
    parent: Option<Uuid>,
    at: &str,
) -> Result<()> {
    let (old_parent, old_position): (Option<Uuid>, Option<i64>) = tx.query_row(
        "SELECT parent_id, position FROM issues WHERE id = ?1 AND project_id = ?2",
        params![id, project],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if old_parent == parent {
        return Ok(());
    }
    let placement = if let Some(parent) = parent {
        Edge::Parent.validate(tx, project, id, parent)?;
        Some((parent, last_position(tx, parent)? + 1))
    } else {
        None
    };
    tx.execute(
        "UPDATE issues SET position = position - 1 WHERE parent_id = ?1 AND position > ?2",
        params![old_parent, old_position],
    )?;
    write_placement(tx, project, id, placement, at)?;
    Ok(())
}

pub(crate) fn apply_move(
    tx: &Transaction<'_>,
    project: Uuid,
    id: Uuid,
    parent: Uuid,
    position: i64,
    at: &str,
) -> Result<()> {
    let previous: Option<i64> = tx
        .query_row(
            "SELECT position FROM issues WHERE id = ?1 AND project_id = ?2 AND parent_id = ?3
            AND ?4 BETWEEN 1 AND (SELECT MAX(position) FROM issues WHERE parent_id = ?3)",
            params![id, project, parent, position],
            |r| r.get(0),
        )
        .optional()?;
    let Some(previous) = previous else {
        return Err(Error::new(
            ErrorCode::Invalid,
            "The move is outside this Issue's sibling order.",
        )
        .with_hint("Check the parent's children with birka view <number>."));
    };
    // Only siblings between the old and new slots shift, one position each.
    tx.execute(
        "UPDATE issues SET position = position + CASE WHEN ?3 < ?4 THEN -1 ELSE 1 END
         WHERE parent_id = ?1 AND id != ?2 AND position BETWEEN MIN(?3, ?4) AND MAX(?3, ?4)",
        params![parent, id, previous, position],
    )?;
    write_placement(tx, project, id, Some((parent, position)), at)?;
    Ok(())
}

fn write_placement(
    tx: &Transaction<'_>,
    project: Uuid,
    id: Uuid,
    placement: Option<(Uuid, i64)>,
    at: &str,
) -> rusqlite::Result<()> {
    let (parent, position) = placement.unzip();
    tx.query_row(
        "UPDATE issues SET parent_id = ?3, position = ?4, updated_at = ?5
         WHERE project_id = ?1 AND id = ?2 RETURNING id",
        params![project, id, parent, position, at],
        |_| Ok(()),
    )
}

pub(super) fn blockers(conn: &Connection, issue: Uuid) -> rusqlite::Result<(Vec<Blocker>, u64)> {
    let mut select = conn.prepare_cached(
        "SELECT id, number, is_open FROM blocker_states WHERE issue_id = ?1 ORDER BY number",
    )?;
    let mut rows = select.query([issue])?;
    let mut blockers = Vec::new();
    let mut open = 0;
    while let Some(row) = rows.next()? {
        let is_open = row.get(2)?;
        open += u64::from(is_open);
        blockers.push(Blocker {
            issue: IssueRef {
                id: row.get(0)?,
                number: row.get(1)?,
            },
            state: issue_state(is_open).into(),
        });
    }
    Ok((blockers, open))
}

fn edit_blockers(
    writer: EventWriter<'_>,
    id: Uuid,
    add: BTreeSet<Uuid>,
    remove: BTreeSet<Uuid>,
) -> Result<()> {
    if !add.is_disjoint(&remove) {
        return Err(Error::new(
            ErrorCode::Invalid,
            "The same blocker cannot be added and removed in one edit.",
        )
        .with_hint("Use only one of --add-blocked-by and --remove-blocked-by for each blocker."));
    }
    let exists = |blocker: Uuid| -> rusqlite::Result<bool> {
        writer.tx.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM issue_blockers WHERE issue_id = ?1 AND blocker_id = ?2)",
        )?
        .query_row(params![id, blocker], |r| r.get(0))
    };
    for blocker in remove {
        if exists(blocker)? {
            writer.record(Event::BlockerRemoved { id, blocker })?;
        }
    }
    for blocker in add {
        if exists(blocker)? {
            continue;
        }
        writer.record(Event::BlockerAdded { id, blocker })?;
    }
    Ok(())
}
