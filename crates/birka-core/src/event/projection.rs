//! Applies the event log to its SQLite projection, on append and on rebuild.

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use uuid::Uuid;

use super::{CloseReason, Event, ExternalRef, Label, name_key};
use crate::{ActorName, Error, ErrorCode, Result};

#[cfg(test)]
mod tests;

pub(super) fn clear(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    // Bindings keep their foreign keys while their target Projects are recreated.
    tx.execute_batch(
        "PRAGMA defer_foreign_keys = ON;
         DELETE FROM actor_display_names;
         DELETE FROM issue_labels;
         DELETE FROM labels;
         DELETE FROM comments;
         DELETE FROM issue_blockers;
         DELETE FROM external_refs;
         DELETE FROM issues;
         DELETE FROM projects;",
    )
}

impl Event {
    #[expect(clippy::too_many_lines, reason = "One arm per stored event kind.")]
    pub(super) fn apply(
        &self,
        tx: &Transaction<'_>,
        project: Uuid,
        actor: ActorName<'_>,
        at: &str,
    ) -> Result<()> {
        match self {
            Self::Imported { .. } => {} // The preceding events already projected the snapshot.
            Self::ActorDisplayNameSet { actor, display_name, source } => {
                if let Some(name) = display_name {
                    tx.execute("INSERT INTO actor_display_names(actor, display_name, source) VALUES (?1, ?2, ?3)
                        ON CONFLICT(actor) DO UPDATE SET display_name = excluded.display_name, source = excluded.source",
                        params![actor, name, source])?;
                } else {
                    tx.execute("DELETE FROM actor_display_names WHERE actor = ?1", [actor])?;
                }
            }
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
            Self::ProjectArchived | Self::ProjectUnarchived => {
                tx.execute(
                    "UPDATE projects SET archived = ?2 WHERE id = ?1",
                    params![project, matches!(self, Self::ProjectArchived)],
                )?;
            }
            Self::LabelCreated { label } => insert_label(tx, project, label)?,
            Self::LabelEdited { old_name, label } => update_label(tx, project, old_name, label, at)?,
            Self::LabelDeleted { name } => delete_label(tx, project, name, at)?,
            Self::IssueCreated {
                id,
                number,
                title,
                body,
                labels,
            } => {
                // Both timestamps are required when the row is inserted.
                tx.execute(
                    "INSERT INTO issues (id, project_id, number, title, body, author, created_at, updated_at, revision)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, 1)",
                    params![id, project, number, title, body, actor.full, at],
                )?;
                update_issue_labels(tx, project, *id, labels, &[])?;
            }
            Self::IssueEdited { id, edit } => {
                tx.query_row(
                    "UPDATE issues SET title = COALESCE(?3, title), body = COALESCE(?4, body),
                     revision = revision + ?5
                     WHERE project_id = ?1 AND id = ?2 RETURNING id",
                    params![project, id, edit.title, edit.body, edit.changes_revision()],
                    |_| Ok(()),
                )?;
                update_issue_labels(tx, project, *id, &edit.labels.add, &edit.labels.remove)?;
            }
            Self::ParentChanged { id, parent } => apply_parent(tx, project, *id, *parent)?,
            Self::IssueMoved {
                id,
                parent,
                position,
            } => apply_move(tx, project, *id, *parent, *position)?,
            Self::BlockerAdded { id, blocker } => apply_blocker(tx, project, *id, *blocker)?,
            Self::BlockerRemoved { id, blocker } => tx.query_row(
                "DELETE FROM issue_blockers WHERE issue_id = ?1 AND blocker_id = ?2 RETURNING issue_id",
                params![id, blocker],
                |_| Ok(()),
            )?,
            Self::IssueClaimed { id } => set_assignee(tx, project, *id, Some(actor), at)?,
            Self::AssigneeChanged { id, assignee } => {
                let assignee = assignee.as_deref().map(ActorName::from);
                set_assignee(tx, project, *id, assignee, at)?;
            }
            Self::ExternalRefAdded {
                id,
                reference,
                related_only,
            } => attach_ref(tx, *id, reference, *related_only)?,
            Self::ExternalRefRemoved { id, reference } => detach_ref(tx, *id, reference)?,
            Self::IssueClosed { id, reason } => {
                set_close_reason(tx, project, *id, Some(*reason), at)?;
            }
            Self::IssueReopened { id } => {
                set_close_reason(tx, project, *id, None, at)?;
                set_assignee(tx, project, *id, None, at)?;
            }
            Self::CommentAdded {
                issue_id,
                id,
                body,
                standalone,
            } => {
                tx.execute(
                    "INSERT INTO comments (id, issue_id, author, at, body, standalone, author_prefix_len)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![id, issue_id, actor.full, at, body, standalone, actor.prefix_len],
                )?;
            }
        }
        if let Some(id) = self.issue_id() {
            touch_issue(tx, project, id, at)?;
        }
        Ok(())
    }
}

fn attach_ref(
    tx: &Transaction<'_>,
    id: Uuid,
    reference: &ExternalRef,
    related_only: bool,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO external_refs (issue_id, system, key, url, related_only) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, reference.system, reference.key, reference.url, related_only],
    )?;
    Ok(())
}

fn detach_ref(tx: &Transaction<'_>, id: Uuid, reference: &ExternalRef) -> rusqlite::Result<()> {
    tx.query_row(
        "DELETE FROM external_refs WHERE issue_id = ?1 AND system = ?2 AND key = ?3 RETURNING issue_id",
        params![id, reference.system, reference.key],
        |_| Ok(()),
    )
}

/// Projects a close or reopen. `closed_at` follows the reason.
fn set_close_reason(
    tx: &Transaction<'_>,
    project: Uuid,
    id: Uuid,
    reason: Option<CloseReason>,
    at: &str,
) -> rusqlite::Result<()> {
    tx.query_row(
        "UPDATE issues SET close_reason = ?3,
         closed_at = CASE WHEN ?3 IS NOT NULL THEN ?4 END
         WHERE project_id = ?1 AND id = ?2 RETURNING id",
        params![project, id, reason.map(CloseReason::as_str), at],
        |_| Ok(()),
    )
}

/// Projects a Claim or reassignment. `claimed_at` follows the assignee.
fn set_assignee(
    tx: &Transaction<'_>,
    project: Uuid,
    id: Uuid,
    assignee: Option<ActorName<'_>>,
    at: &str,
) -> rusqlite::Result<()> {
    tx.query_row(
        "UPDATE issues SET assignee = ?3, assignee_prefix_len = ?4,
         claimed_at = CASE WHEN ?3 IS NOT NULL THEN ?5 END
         WHERE project_id = ?1 AND id = ?2 RETURNING id",
        params![
            project,
            id,
            assignee.map(|a| a.full),
            assignee.and_then(|a| a.prefix_len),
            at
        ],
        |_| Ok(()),
    )
}

fn touch_issue(tx: &Transaction<'_>, project: Uuid, id: Uuid, at: &str) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "UPDATE issues SET updated_at = ?3 WHERE project_id = ?1 AND id = ?2 RETURNING id",
    )?
    .query_row(params![project, id, at], |_| Ok(()))
}

fn insert_label(tx: &Transaction<'_>, project: Uuid, label: &Label) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO labels (project_id, name_key, name, color, description)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            project,
            name_key(&label.name),
            label.name,
            label.color,
            label.description
        ],
    )?;
    Ok(())
}

fn update_label(
    tx: &Transaction<'_>,
    project: Uuid,
    old_name: &str,
    label: &Label,
    at: &str,
) -> rusqlite::Result<()> {
    let key = name_key(old_name);
    touch_labeled_issues(tx, project, &key, Some(&label.name), at)?;
    tx.query_row(
        "UPDATE labels SET name_key = ?3, name = ?4, color = ?5, description = ?6
         WHERE project_id = ?1 AND name_key = ?2 RETURNING name",
        params![
            project,
            key,
            name_key(&label.name),
            label.name,
            label.color,
            label.description
        ],
        |_| Ok(()),
    )
}

fn delete_label(tx: &Transaction<'_>, project: Uuid, name: &str, at: &str) -> rusqlite::Result<()> {
    let key = name_key(name);
    touch_labeled_issues(tx, project, &key, None, at)?;
    tx.query_row(
        "DELETE FROM labels WHERE project_id = ?1 AND name_key = ?2 RETURNING name",
        params![project, key],
        |_| Ok(()),
    )
}

fn update_issue_labels(
    tx: &Transaction<'_>,
    project: Uuid,
    id: Uuid,
    add: &[String],
    remove: &[String],
) -> rusqlite::Result<()> {
    for name in add {
        tx.prepare_cached(
            "INSERT INTO issue_labels (project_id, issue_id, name_key) VALUES (?1, ?2, ?3)",
        )?
        .execute(params![project, id, name_key(name)])?;
    }
    for name in remove {
        tx.prepare_cached("DELETE FROM issue_labels WHERE project_id = ?1 AND issue_id = ?2 AND name_key = ?3 RETURNING issue_id")?
            .query_row(params![project, id, name_key(name)], |_| Ok(()))?;
    }
    Ok(())
}

/// Bumps `updated_at` on Issues whose visible Labels change: all of them on
/// delete (`new_name` is `None`), none on a metadata-only edit.
fn touch_labeled_issues(
    tx: &Transaction<'_>,
    project: Uuid,
    key: &str,
    new_name: Option<&str>,
    at: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE issues SET updated_at = ?4 WHERE id IN (
            SELECT i.issue_id FROM issue_labels i JOIN labels l USING (project_id, name_key)
            WHERE i.project_id = ?1 AND i.name_key = ?2 AND l.name IS NOT ?3
         )",
        params![project, key, new_name, at],
    )
    .map(drop)
}

pub(crate) fn last_position(conn: &Connection, parent: Uuid) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT COALESCE(MAX(position), 0) FROM issues WHERE parent_id = ?1",
        [parent],
        |r| r.get(0),
    )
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
            .ok_or_else(Error::not_found)?;
        if !local {
            return Err(Error::other_project());
        }
        if cycle {
            return Err(Error::new(ErrorCode::Invalid, message).with_hint(hint));
        }
        Ok(())
    }
}

fn apply_blocker(tx: &Transaction<'_>, project: Uuid, id: Uuid, blocker: Uuid) -> Result<()> {
    Edge::Blocker.validate(tx, project, id, blocker)?;
    tx.execute(
        "INSERT INTO issue_blockers (issue_id, blocker_id) VALUES (?1, ?2)",
        params![id, blocker],
    )?;
    Ok(())
}

fn apply_parent(tx: &Transaction<'_>, project: Uuid, id: Uuid, parent: Option<Uuid>) -> Result<()> {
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
    write_placement(tx, project, id, placement)?;
    Ok(())
}

fn apply_move(
    tx: &Transaction<'_>,
    project: Uuid,
    id: Uuid,
    parent: Uuid,
    position: i64,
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
    write_placement(tx, project, id, Some((parent, position)))?;
    Ok(())
}

fn write_placement(
    tx: &Transaction<'_>,
    project: Uuid,
    id: Uuid,
    placement: Option<(Uuid, i64)>,
) -> rusqlite::Result<()> {
    let (parent, position) = placement.unzip();
    tx.query_row(
        "UPDATE issues SET parent_id = ?3, position = ?4
         WHERE project_id = ?1 AND id = ?2 RETURNING id",
        params![project, id, parent, position],
        |_| Ok(()),
    )
}
