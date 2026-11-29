use std::collections::BTreeSet;

use rusqlite::params;
use uuid::Uuid;

use super::{ImportRun, SnapshotIssue, invalid};
use crate::{
    Error, ErrorCode, IssueRef, Result,
    issue::{max_issue_number, next_issue_number},
};

pub(super) struct Entry<'a> {
    pub source: &'a SnapshotIssue,
    pub target: IssueRef,
    pub create: bool,
}

impl ImportRun<'_> {
    /// Match all references before reserving numbers. A previously imported Issue
    /// keeps its local number even if the snapshot now asks for an occupied one.
    pub(super) fn allocate<'a>(&self, issues: &'a [SnapshotIssue]) -> Result<Vec<Entry<'a>>> {
        let mut max = max_issue_number(&self.tx, self.project)?;
        let mut reserved = BTreeSet::new();
        let mut conflicts = BTreeSet::new();
        let mut occupied = self
            .tx
            .prepare("SELECT EXISTS(SELECT 1 FROM issues WHERE project_id = ?1 AND number = ?2)")?;
        let mut matches = Vec::with_capacity(issues.len());
        for issue in issues {
            let existing = self.match_issue(issue)?;
            if existing.is_none()
                && let Some(n) = issue.number
                && (!reserved.insert(n)
                    || occupied.query_row(params![self.project, n], |r| r.get::<_, bool>(0))?)
            {
                conflicts.insert(n);
            }
            matches.push(existing);
        }
        if !conflicts.is_empty() {
            let numbers = conflicts
                .iter()
                .map(|n| format!("#{n}"))
                .collect::<Vec<_>>()
                .join(", ");
            let mut error = Error::new(
                ErrorCode::ImportConflict,
                format!("Issue numbers are already occupied: {numbers}."),
            )
            .with_hint("Choose unused numbers in the snapshot or import into another Project.");
            error
                .data
                .insert("numbers".into(), serde_json::to_value(conflicts)?);
            return Err(error);
        }
        issues
            .iter()
            .zip(matches)
            .map(|(source, existing)| {
                let create = existing.is_none();
                let target = if let Some(target) = existing {
                    target
                } else {
                    let number = match source.number {
                        Some(n) => n,
                        None => next_unreserved_number(max, &reserved)?,
                    };
                    max = max.max(number);
                    IssueRef {
                        id: Uuid::now_v7(),
                        number,
                    }
                };
                Ok(Entry {
                    source,
                    target,
                    create,
                })
            })
            .collect()
    }

    fn match_issue(&self, issue: &SnapshotIssue) -> Result<Option<IssueRef>> {
        let mut lookup = self.tx.prepare_cached(
            "SELECT i.id, i.number FROM external_refs r JOIN issues i ON i.id = r.issue_id
             WHERE r.system = ?1 AND r.key = ?2 AND i.project_id = ?3 AND NOT r.related_only LIMIT 2",
        )?;
        let source = issue.source_ref()?;
        let mut rows = lookup.query_map(params![source.system, source.key, self.project], |r| {
            Ok(IssueRef {
                id: r.get(0)?,
                number: r.get(1)?,
            })
        })?;
        let matched = rows.next().transpose()?;
        if rows.next().transpose()?.is_some() {
            return Err(invalid(format!(
                "The source reference for {:?} identifies multiple Issues.",
                issue.reference
            )));
        }
        Ok(matched)
    }
}

fn next_unreserved_number(max: i64, reserved: &BTreeSet<i64>) -> Result<i64> {
    let mut next = next_issue_number(max)?;
    for &number in reserved.range(next..) {
        if number != next {
            break;
        }
        next = next_issue_number(next)?;
    }
    Ok(next)
}
