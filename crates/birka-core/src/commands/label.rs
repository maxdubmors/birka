use rusqlite::{Connection, TransactionBehavior};
use uuid::Uuid;

use crate::{
    Error, ErrorCode, Label, Result, Store,
    event::{Event, name_key},
    label::{find_label, unknown_label},
};

#[derive(Debug, Default)]
pub struct LabelEdit {
    pub name: Option<String>,
    pub color: Option<String>,
    pub description: Option<String>,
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

fn occupied(name: &str) -> Error {
    Error::new(
        ErrorCode::Invalid,
        format!("Label '{name}' already exists."),
    )
    .with_hint(
        "Choose an unused name with birka label list, or change the Label with birka label edit.",
    )
}

/// The latest rename or delete that vacated one of `keys`. Metadata or
/// case-only edits leave the owner in place and must not hide a committed
/// rename from a retry.
fn last_vacated_label(conn: &Connection, project: Uuid, keys: &[&str]) -> Result<Option<Event>> {
    let mut select =
        conn.prepare("SELECT payload FROM events WHERE project_id = ?1 ORDER BY seq DESC")?;
    let mut rows = select.query([project])?;
    while let Some(row) = rows.next()? {
        let event: Event = serde_json::from_str(&row.get::<_, String>(0)?)?;
        let vacated = match &event {
            Event::LabelEdited { old_name, label }
                if name_key(old_name) != name_key(&label.name) =>
            {
                name_key(old_name)
            }
            Event::LabelDeleted { name } => name_key(name),
            _ => continue,
        };
        if keys.contains(&vacated.as_str()) {
            return Ok(Some(event));
        }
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
                    last_vacated_label(&tx, project, &[&key, &name_key(new)])?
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
            old_name: current.name,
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
        let Some(label) = find_label(&tx, project, name)? else {
            if matches!(
                last_vacated_label(&tx, project, &[&name_key(name)])?,
                Some(Event::LabelDeleted { .. })
            ) {
                return Ok(());
            }
            return Err(unknown_label(&tx, project, name)?);
        };
        Event::LabelDeleted { name: label.name }.record(&tx, project, actor)?;
        tx.commit()?;
        Ok(())
    }
}
