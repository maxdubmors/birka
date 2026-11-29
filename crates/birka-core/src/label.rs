use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, Row, params};
use uuid::Uuid;

use crate::{
    Error, ErrorCode, Result,
    event::{Label, LabelChanges, name_key},
};

impl LabelChanges {
    pub(crate) fn resolve(
        &self,
        conn: &Connection,
        project: Uuid,
        current: &[String],
    ) -> Result<Self> {
        let add = resolve_names(conn, project, &self.add)?;
        let remove = resolve_names(conn, project, &self.remove)?;
        if !add.is_disjoint(&remove) {
            return Err(Error::new(
                ErrorCode::Invalid,
                "The same Label cannot be added and removed in one edit.",
            )
            .with_hint("Pass each Label to only one of --add-label and --remove-label."));
        }
        let current: BTreeSet<_> = current.iter().collect();
        Ok(Self {
            add: add
                .into_iter()
                .filter(|name| !current.contains(name))
                .collect(),
            remove: remove
                .into_iter()
                .filter(|name| current.contains(name))
                .collect(),
        })
    }
}

impl Label {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            name: row.get("name")?,
            color: row.get("color")?,
            description: row.get("description")?,
        })
    }

    pub(crate) fn validated(mut self) -> Result<Self> {
        if self.name.trim().is_empty() || self.name.contains(char::is_control) {
            return Err(Error::new(
                ErrorCode::Invalid,
                "A Label name must be a nonempty single line.",
            )
            .with_hint("Pass a nonblank Label name without control characters."));
        }
        self.name = self.name.trim().to_owned();
        if self
            .color
            .as_ref()
            .is_some_and(|s| s.contains(char::is_control))
        {
            return Err(
                Error::new(ErrorCode::Invalid, "A Label color must be a single line.")
                    .with_hint("Pass --color without control characters."),
            );
        }
        self.color = self.color.filter(|s| !s.is_empty());
        self.description = self.description.filter(|s| !s.is_empty());
        Ok(self)
    }
}

/// The Project's Labels in case-insensitive name order.
pub(crate) fn project_labels(conn: &Connection, project: Uuid) -> Result<Vec<Label>> {
    Ok(conn
        .prepare(
            "SELECT name, color, description FROM labels WHERE project_id = ?1 ORDER BY name_key",
        )?
        .query_map([project], Label::from_row)?
        .collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn find_label(conn: &Connection, project: Uuid, name: &str) -> Result<Option<Label>> {
    Ok(conn
        .prepare_cached(
            "SELECT name, color, description FROM labels WHERE project_id = ?1 AND name_key = ?2",
        )?
        .query_row(params![project, name_key(name)], Label::from_row)
        .optional()?)
}

pub(crate) fn resolve_names(
    conn: &Connection,
    project: Uuid,
    names: &[String],
) -> Result<BTreeSet<String>> {
    names
        .iter()
        .map(|name| match find_label(conn, project, name)? {
            Some(label) => Ok(label.name),
            None => Err(unknown_label(conn, project, name)?),
        })
        .collect()
}

pub(crate) fn unknown_label(conn: &Connection, project: Uuid, name: &str) -> Result<Error> {
    let key = name_key(name);
    let tolerance = (key.chars().count() / 3).clamp(1, 3);
    let mut matches = conn
        .prepare("SELECT name_key, name FROM labels WHERE project_id = ?1 ORDER BY name_key")?
        .query_map([project], |row| {
            let candidate: String = row.get(0)?;
            Ok((
                strsim::osa_distance(&key, &candidate),
                row.get::<_, String>(1)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    matches.retain(|(distance, _)| *distance <= tolerance);
    // A stable sort keeps equally close names in name order.
    matches.sort_by_key(|(distance, _)| *distance);
    let suggestions: Vec<_> = matches.into_iter().take(3).map(|(_, name)| name).collect();
    let mut hint =
        String::from("Check birka label list or create a Label with birka label create.");
    if !suggestions.is_empty() {
        hint = format!("Similar Labels: {}. {hint}", suggestions.join(", "));
    }
    let mut error =
        Error::new(ErrorCode::Invalid, format!("Unknown Label {name:?}.")).with_hint(hint);
    error.data.insert("suggestions".into(), suggestions.into());
    Ok(error)
}
