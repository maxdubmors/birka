use std::{collections::BTreeSet, fmt, str::FromStr};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Error, ErrorCode, Result,
    event::{Event, EventWriter},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ExternalRef {
    pub system: String,
    pub key: String,
    pub url: Option<String>,
}

impl ExternalRef {
    pub(crate) fn identity(&self) -> (&str, &str) {
        (&self.system, &self.key)
    }

    pub(crate) fn validate(&self) -> Result<()> {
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

/// Records the events that bring the `current` references of Issue `id` to this edit.
/// A pair that is already attached keeps its first URL, so `add` wins over `related`.
pub(super) fn edit_external_refs(
    writer: EventWriter<'_>,
    id: Uuid,
    current: &[ExternalRef],
    add: &[ExternalRef],
    related: &[ExternalRef],
    remove: &[ExternalRef],
) -> Result<()> {
    let added = || (add.iter().map(|r| (r, false))).chain(related.iter().map(|r| (r, true)));
    for reference in add.iter().chain(related).chain(remove) {
        reference.validate()?;
    }
    let remove: BTreeSet<_> = remove.iter().map(ExternalRef::identity).collect();
    if added().any(|(reference, _)| remove.contains(&reference.identity())) {
        return Err(Error::new(
            ErrorCode::Invalid,
            "The same external reference cannot be added and removed in one edit.",
        )
        .with_hint("Use only one of --add-ref and --remove-ref for each SYSTEM:KEY."));
    }
    for reference in current {
        if remove.contains(&reference.identity()) {
            let reference = reference.clone();
            writer.record(Event::ExternalRefRemoved { id, reference })?;
        }
    }
    let mut attached: BTreeSet<_> = current.iter().map(ExternalRef::identity).collect();
    for (reference, related_only) in added() {
        if attached.insert(reference.identity()) {
            writer.record(Event::ExternalRefAdded {
                id,
                reference: reference.clone(),
                related_only,
            })?;
        }
    }
    Ok(())
}
