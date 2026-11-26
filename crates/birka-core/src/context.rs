use std::{env, path::PathBuf};

use crate::{Error, ErrorCode, Result, config::Config};

/// Resolves the Store directory on both macOS and Linux.
///
/// # Errors
/// Returns an error if there is no configured or default data directory.
pub fn data_dir() -> Result<PathBuf> {
    let path = |key| {
        env::var_os(key)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = path("BIRKA_DATA_DIR") {
        return if dir.is_absolute() {
            Ok(dir)
        } else {
            Err(
                Error::new(ErrorCode::Usage, "BIRKA_DATA_DIR must be an absolute path.")
                    .with_hint("Set BIRKA_DATA_DIR to one directory outside your working copies."),
            )
        };
    }
    if let Some(dir) = path("XDG_DATA_HOME").filter(|p| p.is_absolute()) {
        return Ok(dir.join("birka"));
    }
    path("HOME")
        .filter(|p| p.is_absolute())
        .map(|dir| dir.join(".local/share/birka"))
        .ok_or_else(|| {
            Error::new(ErrorCode::Usage, "Cannot locate the Store.")
                .with_hint("Set BIRKA_DATA_DIR.")
        })
}

/// # Errors
/// Returns configuration errors or `usage` if no Actor can be resolved.
pub fn actor(explicit: Option<&str>) -> Result<String> {
    let config = Config::load()?;
    config.validate()?;
    Ok(config.actor.resolve(explicit)?.selected.actor)
}
