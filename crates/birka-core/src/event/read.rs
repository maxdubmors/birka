use rusqlite::{Connection, ToSql};
use uuid::Uuid;

use super::{Event, StoredEvent};
use crate::Result;

/// A former assignee may have been assigned by someone else, without signing this Project's log.
pub(crate) fn project_has_actor(
    conn: &Connection,
    project: Uuid,
    actor: &str,
) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM events WHERE project_id = ?1 AND actor = ?2 AND actor_prefix_len IS NOT NULL
                       UNION ALL
                       SELECT 1 FROM events WHERE project_id = ?1 AND assigned_actor = ?2)",
        rusqlite::params![project, actor],
        |row| row.get(0),
    )
}

/// Scans one Project newest first, stopping as soon as the caller selects a value.
pub(crate) fn latest<T>(
    conn: &Connection,
    project: Uuid,
    mut select: impl FnMut(Event) -> Option<T>,
) -> Result<Option<T>> {
    let mut stmt =
        conn.prepare("SELECT payload FROM events WHERE project_id = ?1 ORDER BY seq DESC")?;
    let mut rows = stmt.query([project])?;
    while let Some(row) = rows.next()? {
        let event = serde_json::from_str(&row.get::<_, String>(0)?)?;
        if let Some(value) = select(event) {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

/// The selections `history` reads in sequence order.
// Copy lets `read` take the filter by value under clippy::needless_pass_by_value.
#[derive(Clone, Copy)]
pub(crate) enum EventFilter {
    Issue(Uuid),
    ProjectSince { project: Uuid, seq: i64 },
    StoreSince(i64),
}

pub(crate) struct EventRow {
    pub seq: i64,
    pub at: String,
    pub actor: String,
    pub actor_prefix_len: Option<usize>,
    pub project_id: Uuid,
    pub import: Option<Uuid>,
    pub event: Event,
}

/// Maps the selected rows in sequence order without buffering decoded payloads.
pub(crate) fn read<T>(
    conn: &Connection,
    filter: EventFilter,
    mut map: impl FnMut(EventRow) -> Result<T>,
) -> Result<Vec<T>> {
    const EVENT_ROWS: &str =
        "SELECT seq, at, actor, actor_prefix_len, project_id, payload FROM events";
    let (sql, values): (_, &[&dyn ToSql]) = match &filter {
        EventFilter::Issue(id) => (
            format!("{EVENT_ROWS} WHERE issue_id = ?1 ORDER BY seq"),
            &[id],
        ),
        EventFilter::ProjectSince { project, seq } => (
            format!("{EVENT_ROWS} WHERE project_id = ?1 AND seq > ?2 ORDER BY seq"),
            &[project, seq],
        ),
        EventFilter::StoreSince(seq) => {
            (format!("{EVENT_ROWS} WHERE seq > ?1 ORDER BY seq"), &[seq])
        }
    };
    conn.prepare(&sql)?
        .query_and_then(values, |row| {
            let StoredEvent { import, event } =
                serde_json::from_str(&row.get::<_, String>("payload")?)?;
            map(EventRow {
                seq: row.get("seq")?,
                at: row.get("at")?,
                actor: row.get("actor")?,
                actor_prefix_len: row.get("actor_prefix_len")?,
                project_id: row.get("project_id")?,
                import,
                event,
            })
        })?
        .collect()
}
