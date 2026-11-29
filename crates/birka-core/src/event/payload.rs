use serde::{Deserialize, Serialize};
use unicase::UniCase;

use crate::{CloseReason, LabelChanges};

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

impl CloseReason {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::NotPlanned => "not_planned",
        }
    }
}
