use std::{fmt, io};

use serde::Serialize;
use serde_json::{Map, Value};

macro_rules! error_codes {
    ($($code:ident = $status:literal),+ $(,)?) => {
        /// The CLI contract from ADR 0006. The variant determines both the JSON code
        /// (snake case) and the exit status (its discriminant).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize, schemars::JsonSchema)]
        #[serde(rename_all = "snake_case")]
        #[repr(u8)]
        pub enum ErrorCode { $($code = $status),+ }

        impl ErrorCode {
            pub const ALL: &[Self] = &[$(Self::$code),+];
        }
    };
}

error_codes! {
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
    PortInUse = 14,
    ProjectArchived = 15,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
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

    pub(crate) fn not_found() -> Self {
        Self::new(ErrorCode::NotFound, "Issue not found.")
    }

    pub(crate) fn other_project() -> Self {
        Self::new(
            ErrorCode::Invalid,
            "Related Issues must belong to the same Project.",
        )
        .with_hint(
            "Check the selected Project with birka project current and pass an Issue from it.",
        )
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

impl Error {
    /// Keeps a library's text out of the contract: the caller gets one fixed
    /// sentence, and the library's text goes to `data.detail`.
    pub fn library(code: ErrorCode, message: &str, detail: impl fmt::Display) -> Self {
        let mut error = Self::new(code, message);
        error
            .data
            .insert("detail".into(), detail.to_string().into());
        error
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode::{DatabaseBusy, DatabaseLocked};
        if matches!(
            error.sqlite_error_code(),
            Some(DatabaseBusy | DatabaseLocked)
        ) {
            Self::library(ErrorCode::Busy, "The Store is busy.", error)
                .with_hint("Retry the command.")
        } else {
            Self::library(ErrorCode::Internal, "The Store operation failed.", error)
        }
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::library(
            ErrorCode::Internal,
            "A Store event cannot be encoded or decoded.",
            error,
        )
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::library(
            ErrorCode::Internal,
            "A file system operation failed.",
            error,
        )
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_errors_keep_their_text_out_of_the_message() -> std::result::Result<(), String> {
        let Err(json) = serde_json::from_str::<u8>("not json") else {
            return Err("the JSON must be rejected".into());
        };
        let errors = [
            (
                rusqlite::Error::InvalidQuery.to_string(),
                Error::from(rusqlite::Error::InvalidQuery),
            ),
            (json.to_string(), Error::from(json)),
            (
                "disk\nfull".into(),
                Error::from(io::Error::other("disk\nfull")),
            ),
        ];
        for (detail, error) in errors {
            assert_eq!(error.data.get("detail"), Some(&Value::from(detail.clone())));
            assert!(!error.message.contains(&detail), "{}", error.message);
            assert!(error.message.ends_with('.') && !error.message.contains('\n'));
        }
        Ok(())
    }
}
