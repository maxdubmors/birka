use std::{
    fmt,
    io::{self, Write},
};

use birka::terminal_text;
use birka_core::{ExternalRef, HistoryEvent, HistoryKind};

use super::external_ref_text;

fn write_ref_change(
    out: &mut impl Write,
    header: fmt::Arguments<'_>,
    number: i64,
    action: &str,
    reference: &ExternalRef,
) -> io::Result<()> {
    writeln!(
        out,
        "{header}#{number} {action} ref {}",
        external_ref_text(reference)
    )
}

#[expect(clippy::too_many_lines, reason = "One arm per HistoryKind variant.")]
pub(super) fn write_issue_history(out: &mut impl Write, events: &[HistoryEvent]) -> io::Result<()> {
    for event in events {
        let header = format_args!("{}  {}  ", event.at, event.actor_name().short());
        match &event.kind {
            // An Issue's history holds only Issue events.
            HistoryKind::ProjectCreated { .. }
            | HistoryKind::ProjectRenamed { .. }
            | HistoryKind::LabelCreated { .. }
            | HistoryKind::LabelEdited { .. }
            | HistoryKind::LabelDeleted { .. } => {}
            HistoryKind::IssueCreated {
                issue,
                title,
                body,
                labels,
            } => {
                writeln!(out, "{header}#{} created: {title}", issue.number)?;
                if !labels.is_empty() {
                    writeln!(out, "Labels: {}", labels.join(", "))?;
                }
                if !body.is_empty() {
                    writeln!(out, "{}", terminal_text(body.as_bytes(), true))?;
                }
            }
            HistoryKind::IssueEdited {
                issue,
                title,
                body,
                labels,
            } => {
                writeln!(out, "{header}#{} edited", issue.number)?;
                if !labels.add.is_empty() {
                    writeln!(out, "Added labels: {}", labels.add.join(", "))?;
                }
                if !labels.remove.is_empty() {
                    writeln!(out, "Removed labels: {}", labels.remove.join(", "))?;
                }
                if let Some(title) = title {
                    writeln!(out, "Title: {title}")?;
                }
                if let Some(body) = body {
                    writeln!(out, "Body: {}", terminal_text(body.as_bytes(), true))?;
                }
            }
            HistoryKind::ParentChanged { issue, parent } => match parent {
                Some(parent) => writeln!(
                    out,
                    "{header}#{} moved under #{}",
                    issue.number, parent.number
                )?,
                None => writeln!(out, "{header}#{} detached from its parent", issue.number)?,
            },
            HistoryKind::IssueMoved {
                issue,
                parent,
                position,
            } => {
                writeln!(
                    out,
                    "{header}#{} moved to position {position} under #{}",
                    issue.number, parent.number
                )?;
            }
            HistoryKind::BlockerAdded { issue, blocker } => {
                writeln!(
                    out,
                    "{header}#{} blocked by #{}",
                    issue.number, blocker.number
                )?;
            }
            HistoryKind::BlockerRemoved { issue, blocker } => {
                writeln!(
                    out,
                    "{header}#{} no longer blocked by #{}",
                    issue.number, blocker.number
                )?;
            }
            HistoryKind::IssueClaimed { issue } => {
                writeln!(out, "{header}#{} claimed", issue.number)?;
            }
            HistoryKind::AssigneeChanged { issue, assignee } => match assignee {
                Some(name) => writeln!(out, "{header}#{} assigned to {name}", issue.number)?,
                None => writeln!(out, "{header}#{} unassigned", issue.number)?,
            },
            HistoryKind::ExternalRefAdded { issue, reference } => {
                write_ref_change(out, header, issue.number, "added", reference)?;
            }
            HistoryKind::ExternalRefRemoved { issue, reference } => {
                write_ref_change(out, header, issue.number, "removed", reference)?;
            }
            HistoryKind::IssueClosed { issue, reason } => {
                writeln!(
                    out,
                    "{header}#{} closed ({})",
                    issue.number,
                    reason.as_str()
                )?;
            }
            HistoryKind::IssueReopened { issue } => {
                writeln!(out, "{header}#{} reopened", issue.number)?;
            }
            HistoryKind::CommentAdded { issue, body, .. } => {
                writeln!(out, "{header}#{} commented", issue.number)?;
                writeln!(out, "{}", terminal_text(body.as_bytes(), true))?;
            }
        }
    }
    Ok(())
}
