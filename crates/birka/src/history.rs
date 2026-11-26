use std::io::{self, Write};

use birka::terminal_text;
use birka_core::{HistoryEvent, HistoryKind};

pub(super) fn write_issue_history(out: &mut impl Write, events: &[HistoryEvent]) -> io::Result<()> {
    for event in events {
        let header = format_args!("{}  {}  ", event.at, event.actor);
        match &event.kind {
            HistoryKind::ProjectCreated { .. } | HistoryKind::ProjectRenamed { .. } => {}
            HistoryKind::IssueCreated { issue, title, body } => {
                writeln!(out, "{header}#{} created: {title}", issue.number)?;
                if !body.is_empty() {
                    writeln!(out, "{}", terminal_text(body.as_bytes(), true))?;
                }
            }
            HistoryKind::IssueEdited { issue, title, body } => {
                writeln!(out, "{header}#{} edited", issue.number)?;
                if let Some(title) = title {
                    writeln!(out, "Title: {title}")?;
                }
                if let Some(body) = body {
                    writeln!(out, "Body: {}", terminal_text(body.as_bytes(), true))?;
                }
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
