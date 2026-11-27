use std::{collections::BTreeSet, fmt, str::FromStr};

use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::RelationEdit;
use crate::{
    ActorName, Error, ErrorCode, Result,
    event::{Event, touch_issue},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ExternalRef {
    pub system: String,
    pub key: String,
    pub url: Option<String>,
}

impl ExternalRef {
    pub(super) fn identity(&self) -> (&str, &str) {
        (&self.system, &self.key)
    }

    fn validate(&self) -> Result<()> {
        if self.system.is_empty()
            || !self
                .system
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || self.key.is_empty()
            || self.key.contains('=')
            || self.url.as_ref().is_some_and(String::is_empty)
        {
            return Err(invalid_ref());
        }
        Ok(())
    }

    pub(crate) fn attach(
        &self,
        tx: &Transaction<'_>,
        project: Uuid,
        id: Uuid,
        at: &str,
    ) -> Result<()> {
        self.validate()?;
        touch_issue(tx, project, id, at)?;
        let (system, key) = self.identity();
        tx.execute(
            "INSERT INTO external_refs (issue_id, system, key, url) VALUES (?1, ?2, ?3, ?4)",
            params![id, system, key, self.url],
        )?;
        Ok(())
    }

    pub(crate) fn detach(
        &self,
        tx: &Transaction<'_>,
        project: Uuid,
        id: Uuid,
        at: &str,
    ) -> rusqlite::Result<()> {
        touch_issue(tx, project, id, at)?;
        let (system, key) = self.identity();
        tx.query_row(
            "DELETE FROM external_refs WHERE issue_id = ?1 AND system = ?2 AND key = ?3 RETURNING issue_id",
            params![id, system, key],
            |_| Ok(()),
        )
    }
}

fn invalid_ref() -> Error {
    Error::new(
        ErrorCode::Invalid,
        "Expected an external reference in the form SYSTEM:KEY[=URL].",
    )
    .with_hint("Use [a-z0-9-]+ for SYSTEM and a nonempty KEY without '='. Include '=URL' only when supplying a URL.")
}

impl FromStr for ExternalRef {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        let (system, rest) = value.split_once(':').ok_or_else(invalid_ref)?;
        let (key, url) = rest
            .split_once('=')
            .map_or((rest, None), |(key, url)| (key, Some(url.to_owned())));
        let reference = Self {
            system: system.into(),
            key: key.into(),
            url,
        };
        reference.validate()?;
        Ok(reference)
    }
}

impl fmt::Display for ExternalRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.system, self.key)?;
        if let Some(url) = &self.url {
            write!(f, "={url}")?;
        }
        Ok(())
    }
}

impl RelationEdit {
    pub(super) fn record_external_refs(
        &self,
        tx: &Transaction<'_>,
        project: Uuid,
        actor: ActorName<'_>,
        id: Uuid,
        current: &[ExternalRef],
    ) -> Result<()> {
        for reference in self.add_refs.iter().chain(&self.remove_refs) {
            reference.validate()?;
        }
        let remove: BTreeSet<_> = self.remove_refs.iter().map(ExternalRef::identity).collect();
        let mut attached: BTreeSet<_> = current.iter().map(ExternalRef::identity).collect();
        for reference in &self.add_refs {
            let pair = reference.identity();
            if remove.contains(&pair) {
                return Err(Error::new(
                    ErrorCode::Invalid,
                    "The same external reference cannot be added and removed in one edit.",
                )
                .with_hint("Use only one of --add-ref and --remove-ref for each SYSTEM:KEY."));
            }
            if attached.insert(pair) {
                Event::ExternalRefAdded {
                    id,
                    reference: reference.clone(),
                }
                .record(tx, project, actor)?;
            }
        }
        for reference in current {
            if remove.contains(&reference.identity()) {
                Event::ExternalRefRemoved {
                    id,
                    reference: reference.clone(),
                }
                .record(tx, project, actor)?;
            }
        }
        Ok(())
    }
}
