use std::{env, path::PathBuf};

use crate::{Error, ErrorCode, Result};

/// Resolves the Store directory on both macOS and Linux.
///
/// # Errors
/// Returns an error if there is no configured or default data directory.
pub fn data_dir() -> Result<PathBuf> {
    optional_data_dir()?.ok_or_else(|| {
        Error::new(ErrorCode::Usage, "Cannot locate the Store.").with_hint("Set BIRKA_DATA_DIR.")
    })
}

pub(crate) fn optional_data_dir() -> Result<Option<PathBuf>> {
    let path = |key| {
        env::var_os(key)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = path("BIRKA_DATA_DIR") {
        return if dir.is_absolute() {
            Ok(Some(dir))
        } else {
            Err(
                Error::new(ErrorCode::Usage, "BIRKA_DATA_DIR must be an absolute path.")
                    .with_hint("Set BIRKA_DATA_DIR to one directory outside your working copies."),
            )
        };
    }
    if let Some(dir) = path("XDG_DATA_HOME").filter(|p| p.is_absolute()) {
        return Ok(Some(dir.join("birka")));
    }
    Ok(path("HOME")
        .filter(|p| p.is_absolute())
        .map(|dir| dir.join(".local/share/birka")))
}
