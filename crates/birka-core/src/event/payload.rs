use std::str::FromStr;

use serde::{Deserialize, Serialize, de::IntoDeserializer};
use unicase::UniCase;

use crate::LabelChanges;

// SQLite's built-in NOCASE only folds ASCII. Surrounding spaces would let two
// Labels look identical. Keep the display spelling separately.
pub(crate) fn name_key(name: &str) -> String {
    UniCase::new(name.trim()).to_folded_case()
}

/// The changes recorded in an `IssueEdited` event, after dropping unchanged fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct IssueEdited {
    pub title: Option<String>,
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "LabelChanges::is_empty")]
    pub labels: LabelChanges,
}

impl IssueEdited {
    pub(crate) fn changes_revision(&self) -> bool {
        self.title.is_some() || self.body.is_some()
    }
}

// `as_str` is the spelling in the payload and in `issues.close_reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CloseReason {
    Completed,
    NotPlanned,
}

impl FromStr for CloseReason {
    type Err = serde::de::value::Error;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        Self::deserialize(value.into_deserializer())
    }
}

impl CloseReason {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::NotPlanned => "not_planned",
        }
    }
}
