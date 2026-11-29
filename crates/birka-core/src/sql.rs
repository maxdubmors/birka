//! Helpers for SQL that the core builds from parts and for JSON columns it reads back.
use rusqlite::{Row, types::Value};

/// Appends `value` and returns its explicit `?N` slot.
pub(crate) fn bind(values: &mut Vec<Value>, value: Value) -> String {
    values.push(value);
    format!("?{}", values.len())
}

/// Decodes a text column that SQLite built with `json_group_array` or `json_object`.
pub(crate) fn json_column<T: serde::de::DeserializeOwned>(
    row: &Row<'_>,
    name: &str,
) -> rusqlite::Result<T> {
    let text: String = row.get(name)?;
    serde_json::from_str(&text).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            row.as_ref().column_index(name).unwrap_or_default(),
            rusqlite::types::Type::Text,
            e.into(),
        )
    })
}
