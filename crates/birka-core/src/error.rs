use std::{fmt, io};

use serde::Serialize;
use serde_json::{Map, Value};

/// The CLI contract from ADR 0006. The variant determines both the JSON code
/// (snake case) and the exit status (its discriminant).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum ErrorCode {
    Internal = 1,
    Usage = 2,
    ProjectNotFound = 3,
    NotFound = 4,
    ClaimConflict = 5,
    RevisionConflict = 6,
    Invalid = 7,
    Busy = 8,
    FrontierEmpty = 9,
    ConfigInvalid = 10,
    SqliteUnsupported = 11,
    SourceUnavailable = 12,
    ImportConflict = 13,
}

#[derive(Debug, Serialize)]
pub struct Error {
    pub code: ErrorCode,
    pub message: String,
    pub hint: Option<String>,
    pub data: Map<String, Value>,
}

impl Error {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hint: None,
            data: Map::new(),
        }
    }

    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub(crate) fn context(mut self, message: impl Into<String>) -> Self {
        self.data.entry("detail").or_insert(self.message.into());
        self.message = message.into();
        self
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode::{DatabaseBusy, DatabaseLocked};
        let mut result = if matches!(
            error.sqlite_error_code(),
            Some(DatabaseBusy | DatabaseLocked)
        ) {
            Self::new(ErrorCode::Busy, "The Store is busy.").with_hint("Retry the command.")
        } else {
            Self::new(ErrorCode::Internal, "The Store operation failed.")
        };
        result
            .data
            .insert("detail".into(), error.to_string().into());
        result
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::new(ErrorCode::Internal, error.to_string())
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::new(ErrorCode::Internal, error.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
