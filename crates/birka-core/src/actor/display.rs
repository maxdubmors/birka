use rusqlite::{Connection, OptionalExtension};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{Error, ErrorCode, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct DisplayName {
    #[serde(rename = "display_name")]
    pub(crate) value: String,
    #[serde(rename = "display_name_source")]
    pub(crate) source: String,
}

impl DisplayName {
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
        .query_row([actor], |row| {
            Ok(Self {
                value: row.get(0)?,
                source: row.get(1)?,
            })
        })
        .optional()
    }
}

pub(crate) fn normalized(raw: &str, source: &str) -> Result<String> {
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
    if source == "explicit" {
        return Err(Error::new(
            ErrorCode::Invalid,
            "A Display name can contain at most 80 characters.",
        )
        .with_hint("Pass a shorter name with --display-name."));
    }
    Ok(name.chars().take(LIMIT - 1).chain(['…']).collect())
}
