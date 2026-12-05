use rusqlite::{Connection, OptionalExtension};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{Error, ErrorCode, Result};

/// A session boundary is known from a signed event even after its name is cleared.
macro_rules! session_prefix {
    ($actor:literal) => {
        concat!(
            "(SELECT sig.actor_prefix_len FROM events sig WHERE sig.actor = ",
            $actor,
            " AND sig.actor_prefix_len IS NOT NULL ORDER BY sig.seq DESC LIMIT 1)"
        )
    };
}
pub(crate) use session_prefix;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct StoredActorName {
    pub(crate) prefix_len: Option<usize>,
    pub(crate) display: Option<DisplayName>,
}

impl StoredActorName {
    /// Schema v3 records signed session prefixes without a Display name projection.
    pub(crate) fn read_v3(conn: &Connection, actor: &str) -> rusqlite::Result<Self> {
        let prefix_len = conn
            .prepare_cached(concat!("SELECT ", session_prefix!("?1")))?
            .query_row([actor], |row| row.get(0))?;
        Ok(Self {
            prefix_len,
            display: None,
        })
    }

    pub(crate) fn read(conn: &Connection, actor: &str) -> rusqlite::Result<Self> {
        conn.prepare_cached(concat!(
            "SELECT ",
            session_prefix!("?1"),
            ", d.display_name, d.source
            FROM (SELECT ?1 AS actor) a LEFT JOIN actor_display_names d USING(actor)"
        ))?
        .query_row([actor], |row| {
            Ok(Self {
                prefix_len: row.get(0)?,
                display: DisplayName::from_row(row)?,
            })
        })
    }

    pub(crate) fn name<'a>(&'a self, full: &'a str, prefix: Option<usize>) -> super::ActorName<'a> {
        super::ActorName::stored(full, prefix.or(self.prefix_len))
            .with_display(self.display.as_ref())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct DisplayName {
    #[serde(rename = "display_name")]
    pub(crate) value: String,
    #[serde(rename = "display_name_source")]
    pub(crate) source: String,
}

impl DisplayName {
    const EXPLICIT: &'static str = "explicit";

    pub(crate) fn explicit(raw: &str) -> Result<Self> {
        Self::new(raw, Self::EXPLICIT.to_owned())
    }

    pub(super) fn from_harness(harness: &str, raw: &str) -> Result<Self> {
        Self::new(raw, format!("harness:{harness}"))
    }

    fn new(raw: &str, source: String) -> Result<Self> {
        let value = normalized(raw, source == Self::EXPLICIT)?;
        Ok(Self { value, source })
    }

    pub(crate) fn replaces(&self, current: Option<&Self>) -> bool {
        let Some(current) = current else {
            return !self.value.is_empty();
        };
        (current.source != Self::EXPLICIT || self.source == Self::EXPLICIT)
            && (self.value != current.value || self.source != current.source)
    }

    pub(crate) fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Option<Self>> {
        row.get::<_, Option<String>>("display_name")?
            .map(|value| {
                Ok(Self {
                    value,
                    source: row.get("source")?,
                })
            })
            .transpose()
    }

    pub(crate) fn read(conn: &Connection, actor: &str) -> rusqlite::Result<Option<Self>> {
        conn.prepare_cached(
            "SELECT display_name, source FROM actor_display_names WHERE actor = ?1",
        )?
        .query_row([actor], Self::from_row)
        .optional()
        .map(Option::flatten)
    }
}

fn normalized(raw: &str, explicit: bool) -> Result<String> {
    const LIMIT: usize = 80;
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.contains(char::is_control) {
        return Err(Error::new(
            ErrorCode::Invalid,
            "A Display name cannot contain control characters.",
        )
        .with_hint("Pass plain text with --display-name."));
    }
    if name.chars().count() <= LIMIT {
        return Ok(name);
    }
    if explicit {
        return Err(Error::new(
            ErrorCode::Invalid,
            "A Display name can contain at most 80 characters.",
        )
        .with_hint("Pass a shorter name with --display-name."));
    }
    Ok(name.chars().take(LIMIT - 1).chain(['…']).collect())
}
