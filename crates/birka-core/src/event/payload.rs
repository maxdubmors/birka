use std::str::FromStr;

use serde::{Deserialize, Serialize, de::IntoDeserializer};
use unicase::UniCase;

// SQLite's built-in NOCASE only folds ASCII. Surrounding spaces would let two
// Labels look identical. Keep the display spelling separately.
pub(crate) fn name_key(name: &str) -> String {
    UniCase::new(name.trim()).to_folded_case()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Label {
    pub name: String,
    pub color: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct LabelChanges {
    pub add: Vec<String>,
    pub remove: Vec<String>,
}

impl LabelChanges {
    pub(crate) fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ExternalRef {
    pub system: String,
    pub key: String,
    pub url: Option<String>,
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
