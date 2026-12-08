use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::Path,
};

use rusqlite::{Transaction, TransactionBehavior};
use schemars::JsonSchema;
use serde::Serialize;
use uuid::Uuid;

use crate::{
    ActorName, Error, ErrorCode, Label, ProjectOverride, Result, Store,
    event::{Event, EventWriter, StoreTime, name_key},
    label::find_label,
    project::resolve_project,
};

mod allocation;
mod relations;
mod snapshot;
#[cfg(test)]
mod tests;

use allocation::Entry;
use snapshot::{Snapshot, SnapshotIssue};

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorCode::Invalid, message)
        .with_hint("Correct the snapshot using the version 1 format in docs/import.md.")
}

const LABELS_HINT: &str = "Check the Issue's labels or declare the missing Label in the snapshot's top-level labels array.";
const RELATIONS_HINT: &str = "Correct parent, position or blocked_by on the Issue in the snapshot. For --from scratch, check the source Markdown files for invalid Blocked by: lines.";

/// Points a graph or Label rule violation at the snapshot field to correct.
fn snapshot_hint(error: Error, hint: &str) -> Error {
    if error.code == ErrorCode::Invalid {
        error.with_hint(hint)
    } else {
        error
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PlannedIssue {
    #[serde(rename = "ref")]
    pub reference: String,
    pub number: i64,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct ImportPlan {
    pub created: Vec<PlannedIssue>,
    pub skipped: Vec<PlannedIssue>,
    pub labels: Vec<String>,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mapping: Option<BTreeMap<String, i64>>,
}

/// A snapshot can declare its Project's vocabulary, or derive Labels solely
/// from its Issues. Derived Labels only enter the Store with a new Issue.
pub enum ImportInput<R> {
    ProjectLabels(R),
    IssueLabels(R),
}

impl<R: Read> From<R> for ImportInput<R> {
    fn from(reader: R) -> Self {
        Self::ProjectLabels(reader)
    }
}

struct ImportRun<'conn> {
    tx: Transaction<'conn>,
    project: Uuid,
    id: Uuid,
}

impl ImportRun<'_> {
    fn writer<'a>(&'a self, actor: ActorName<'a>, at: &'a StoreTime) -> EventWriter<'a> {
        EventWriter::imported(&self.tx, self.project, actor, self.id, at)
    }

    fn create_labels(
        &self,
        labels: Vec<Label>,
        actor: ActorName<'_>,
        at: &StoreTime,
    ) -> Result<Vec<String>> {
        let mut created = Vec::new();
        for label in labels {
            if find_label(&self.tx, self.project, &label.name)?.is_none() {
                created.push(label.name.clone());
                self.writer(actor, at)
                    .record(Event::LabelCreated { label })?;
            }
        }
        Ok(created)
    }

    /// Project dated activity last so an older relation never overwrites `updated_at`.
    fn record_activity(&self, entry: &Entry<'_>) -> Result<()> {
        let issue = entry.source;
        let id = entry.target.id;
        let comments = issue.comments.iter().map(|c| {
            (
                &c.at,
                &c.author,
                Event::CommentAdded {
                    issue_id: id,
                    id: Uuid::now_v7(),
                    body: c.body.clone(),
                    standalone: true,
                },
            )
        });
        let closed = issue
            .closed_at
            .as_ref()
            .zip(issue.reason)
            .map(|(at, reason)| (at, &issue.author, Event::IssueClosed { id, reason }));
        let mut events: Vec<_> = comments.chain(closed).collect();
        // Stable: equal instants keep snapshot order, and a close follows its comments.
        events.sort_by_key(|(at, _, _)| at.instant);
        for (at, author, event) in events {
            self.writer(author.into(), &at.at).record(event)?;
        }
        Ok(())
    }
}

impl Store {
    /// Imports a snapshot or previews its effects in the selected Project.
    ///
    /// # Errors
    /// Returns an error for a missing Project, invalid snapshot, number conflict or Store failure.
    pub fn import<R: Read>(
        &self,
        cwd: &Path,
        project: Option<&str>,
        actor: ActorName<'_>,
        input: impl Into<ImportInput<R>>,
        dry_run: bool,
    ) -> Result<ImportPlan> {
        let (reader, issue_labels) = match input.into() {
            ImportInput::ProjectLabels(reader) => (reader, false),
            ImportInput::IssueLabels(reader) => (reader, true),
        };
        let mut snapshot = Snapshot::read(reader)?;
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        let selected = ProjectOverride::select(project, None);
        let project = resolve_project(&tx, cwd, selected, &self.root_rules)?.project;
        project.ensure_writable()?;
        let run = ImportRun {
            tx,
            project: project.id,
            id: Uuid::now_v7(),
        };
        let entries = run.allocate(&snapshot.issues)?;
        if issue_labels {
            let needed: BTreeSet<_> = entries
                .iter()
                .filter(|e| e.create)
                .flat_map(|e| e.source.labels.iter().map(|name| name_key(name)))
                .collect();
            snapshot
                .labels
                .retain(|label| needed.contains(&name_key(&label.name)));
        }
        let at = StoreTime::now();
        let mut plan = ImportPlan {
            labels: run.create_labels(snapshot.labels, actor, &at)?,
            ..ImportPlan::default()
        };
        for entry in &entries {
            let planned = PlannedIssue {
                reference: entry.source.reference.clone(),
                number: entry.target.number,
            };
            if entry.create {
                let issue = entry.source;
                entry
                    .target
                    .record_creation(
                        run.writer((&issue.author).into(), &issue.created_at.at),
                        issue.title.clone(),
                        issue.body.clone(),
                        &issue.labels,
                    )
                    .map_err(|e| snapshot_hint(e, LABELS_HINT))?;
                plan.created.push(planned);
            } else {
                plan.skipped.push(planned);
            }
        }
        run.record_relations(&entries)
            .map_err(|e| snapshot_hint(e, RELATIONS_HINT))?;
        for entry in entries.iter().filter(|e| e.create) {
            run.record_activity(entry)?;
        }
        if !plan.created.is_empty() || !plan.labels.is_empty() {
            run.writer(actor, &at).record(Event::Imported {
                source: snapshot.source,
                created: plan.created.len(),
                skipped: plan.skipped.len(),
            })?;
        }
        if dry_run {
            run.tx.rollback()?;
        } else {
            run.tx.commit()?;
            plan.mapping = Some(
                plan.created
                    .iter()
                    .chain(&plan.skipped)
                    .map(|issue| (issue.reference.clone(), issue.number))
                    .collect(),
            );
        }
        Ok(plan)
    }
}
