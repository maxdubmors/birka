use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use unicase::UniCase;
use uuid::Uuid;

use crate::{Error, ErrorCode, Result, Store, event::Event};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Label {
    pub name: String,
    pub color: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Default)]
pub struct LabelEdit {
    pub name: Option<String>,
    pub color: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct LabelChanges {
    pub add: Vec<String>,
    pub remove: Vec<String>,
}

impl LabelChanges {
    pub(crate) fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }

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

// SQLite's built-in NOCASE only folds ASCII. Surrounding spaces would let two
// Labels look identical. Keep the display spelling separately.
fn name_key(name: &str) -> String {
    UniCase::new(name.trim()).to_folded_case()
}

impl Label {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            name: row.get("name")?,
            color: row.get("color")?,
            description: row.get("description")?,
        })
    }

    pub(crate) fn insert(&self, tx: &Transaction<'_>, project: Uuid) -> Result<()> {
        tx.execute(
            "INSERT INTO labels (project_id, name_key, name, color, description)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                project,
                name_key(&self.name),
                self.name,
                self.color,
                self.description
            ],
        )?;
        Ok(())
    }

    pub(crate) fn update(
        &self,
        tx: &Transaction<'_>,
        project: Uuid,
        key: &str,
        at: &str,
    ) -> Result<()> {
        touch_labeled_issues(tx, project, key, Some(&self.name), at)?;
        tx.query_row(
            "UPDATE labels SET name_key = ?3, name = ?4, color = ?5, description = ?6
             WHERE project_id = ?1 AND name_key = ?2 RETURNING name",
            params![
                project,
                key,
                name_key(&self.name),
                self.name,
                self.color,
                self.description
            ],
            |_| Ok(()),
        )?;
        Ok(())
    }

    pub(crate) fn delete(tx: &Transaction<'_>, project: Uuid, key: &str, at: &str) -> Result<()> {
        touch_labeled_issues(tx, project, key, None, at)?;
        tx.query_row(
            "DELETE FROM labels WHERE project_id = ?1 AND name_key = ?2 RETURNING name",
            params![project, key],
            |_| Ok(()),
        )?;
        Ok(())
    }

    fn validated(mut self) -> Result<Self> {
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

impl LabelEdit {
    fn apply(self, label: Label) -> Result<Label> {
        Label {
            name: self.name.unwrap_or(label.name),
            color: self.color.or(label.color),
            description: self.description.or(label.description),
        }
        .validated()
    }
}

fn find_label(conn: &Connection, project: Uuid, name: &str) -> Result<Option<Label>> {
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

pub(crate) fn issue_labels(conn: &Connection, id: Uuid) -> rusqlite::Result<Vec<String>> {
    conn.prepare_cached(
        "SELECT l.name FROM issue_labels i JOIN labels l USING (project_id, name_key)
         WHERE i.issue_id = ?1 ORDER BY i.name_key",
    )?
    .query_map([id], |row| row.get(0))?
    .collect()
}

pub(crate) fn update_issue_labels(
    tx: &Transaction<'_>,
    project: Uuid,
    id: Uuid,
    add: &[String],
    remove: &[String],
) -> Result<()> {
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
) -> Result<()> {
    tx.execute(
        "UPDATE issues SET updated_at = ?4 WHERE id IN (
            SELECT i.issue_id FROM issue_labels i JOIN labels l USING (project_id, name_key)
            WHERE i.project_id = ?1 AND i.name_key = ?2 AND l.name IS NOT ?3
         )",
        params![project, key, new_name, at],
    )?;
    Ok(())
}

fn occupied(name: &str) -> Error {
    Error::new(
        ErrorCode::Invalid,
        format!("Label '{name}' already exists."),
    )
    .with_hint(
        "Choose an unused name with birka label list, or change the Label with birka label edit.",
    )
}

fn unknown_label(conn: &Connection, project: Uuid, name: &str) -> Result<Error> {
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

// Renames and deletes vacate a natural key. Metadata or case-only edits leave
// its owner in place and must not hide a committed rename from a retry.
fn last_vacated_label(
    conn: &Connection,
    project: Uuid,
    key: &str,
    other: Option<&str>,
) -> Result<Option<Event>> {
    let mut select = conn.prepare(
        "SELECT payload FROM events WHERE project_id = ?1
         AND payload ->> 'kind' IN ('label_edited', 'label_deleted')
         AND payload ->> 'key' IN (?2, ?3) ORDER BY seq DESC",
    )?;
    let mut rows = select.query(params![project, key, other])?;
    while let Some(row) = rows.next()? {
        let event = serde_json::from_str(&row.get::<_, String>(0)?)?;
        if let Event::LabelEdited { key, label } = &event
            && *key == name_key(&label.name)
        {
            continue;
        }
        return Ok(Some(event));
    }
    Ok(None)
}

impl Store {
    /// Lists the Labels in one Project in case-insensitive name order.
    ///
    /// # Errors
    /// Returns an error if the Store cannot be read.
    pub fn labels(&self, project: Uuid) -> Result<Vec<Label>> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        Ok(tx.prepare(
            "SELECT name, color, description FROM labels WHERE project_id = ?1 ORDER BY name_key",
        )?.query_map([project], Label::from_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// Creates a Label in the Project's vocabulary.
    ///
    /// # Errors
    /// Returns an error for invalid input, an occupied name or a Store failure.
    pub fn create_label(&mut self, project: Uuid, actor: &str, label: Label) -> Result<Label> {
        let label = label.validated()?;
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        if let Some(existing) = find_label(&tx, project, &label.name)? {
            return if existing == label {
                Ok(existing)
            } else {
                Err(occupied(&label.name))
            };
        }
        Event::LabelCreated {
            label: label.clone(),
        }
        .record(&tx, project, actor)?;
        tx.commit()?;
        Ok(label)
    }

    /// Changes the given fields, preserving Issue membership across renames.
    ///
    /// # Errors
    /// Returns an error for unknown or conflicting names, invalid input or a Store failure.
    pub fn edit_label(
        &mut self,
        project: Uuid,
        actor: &str,
        name: &str,
        edit: LabelEdit,
    ) -> Result<Label> {
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        let key = name_key(name);
        let Some(current) = find_label(&tx, project, name)? else {
            if let Some(new) = &edit.name
                && let Some(Event::LabelEdited { label: renamed, .. }) =
                    last_vacated_label(&tx, project, &key, Some(&name_key(new)))?
                && name_key(&renamed.name) == name_key(new)
                && let Some(label) = find_label(&tx, project, new)?
                && edit.apply(label.clone())? == label
            {
                return Ok(label);
            }
            return Err(unknown_label(&tx, project, name)?);
        };
        let label = edit.apply(current.clone())?;
        if label == current {
            return Ok(current);
        }
        if name_key(&label.name) != key && find_label(&tx, project, &label.name)?.is_some() {
            return Err(occupied(&label.name));
        }
        Event::LabelEdited {
            key,
            label: label.clone(),
        }
        .record(&tx, project, actor)?;
        tx.commit()?;
        Ok(label)
    }

    /// Removes a Label from the Project's vocabulary and from its Issues.
    ///
    /// # Errors
    /// Returns an error for an unknown Label or a Store failure.
    pub fn delete_label(&mut self, project: Uuid, actor: &str, name: &str) -> Result<()> {
        let tx = self.transaction(TransactionBehavior::Immediate)?;
        let key = name_key(name);
        if find_label(&tx, project, name)?.is_none() {
            if matches!(
                last_vacated_label(&tx, project, &key, None)?,
                Some(Event::LabelDeleted { .. })
            ) {
                return Ok(());
            }
            return Err(unknown_label(&tx, project, name)?);
        }
        Event::LabelDeleted { key }.record(&tx, project, actor)?;
        tx.commit()?;
        Ok(())
    }
}
