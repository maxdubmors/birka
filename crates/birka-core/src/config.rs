use std::{
    env, fmt, fs, io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use schemars::JsonSchema;
use serde::{Serialize, Serializer};

use crate::store::{PathJson, serialize_path};
use crate::{Error, ErrorCode, Result};

mod parse;
mod syntax;
#[cfg(test)]
mod tests;

/// Like Store paths, configuration paths can contain arbitrary Unix bytes.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ConfigPath(
    #[serde(serialize_with = "serialize_path")]
    #[schemars(with = "PathJson")]
    pub PathBuf,
);

impl fmt::Display for ConfigPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for chunk in self.0.as_os_str().as_bytes().utf8_chunks() {
            f.write_str(chunk.valid())?;
            for byte in chunk.invalid() {
                write!(f, "\\x{byte:02x}")?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DirectorySource {
    Env,
    Xdg,
    Default,
}

impl fmt::Display for DirectorySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Env => "env",
            Self::Xdg => "xdg",
            Self::Default => "default",
        })
    }
}

#[derive(Clone, Debug, JsonSchema)]
#[schemars(with = "String")]
pub enum ValueSource {
    Default,
    File { file: ConfigPath, line: usize },
}

impl fmt::Display for ValueSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => f.write_str("default"),
            Self::File { file, line } => write!(f, "{file}:{line}"),
        }
    }
}

impl Serialize for ValueSource {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct Setting<T> {
    pub value: T,
    pub source: ValueSource,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ActorConfig {
    pub fallback: Setting<Option<String>>,
    pub session: Vec<SessionRule>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SessionRule {
    pub env: Setting<String>,
    pub prefix: Setting<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ServeConfig {
    pub port: Setting<u16>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct RootRule {
    pub marker: Setting<String>,
    pub repo: Setting<String>,
}

/// Compare and look up marker names relative to a common repository root.
pub(crate) fn marker_path(name: &str) -> &Path {
    let path = Path::new(name);
    path.strip_prefix(".")
        .unwrap_or(path)
        .components()
        .as_path()
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigProblem {
    pub file: ConfigPath,
    pub line: usize,
    pub key: String,
    pub message: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Config {
    pub directory: ConfigPath,
    pub directory_source: DirectorySource,
    pub files: Vec<ConfigPath>,
    pub root: Vec<RootRule>,
    pub actor: ActorConfig,
    pub serve: ServeConfig,
    pub errors: Vec<ConfigProblem>,
}

impl Config {
    /// # Errors
    /// Returns the first diagnostic as a CLI error before a command can use the configuration.
    pub fn validate(&self) -> Result<()> {
        if let Some(problem) = self.errors.first() {
            let mut error = Error::new(ErrorCode::ConfigInvalid, "Invalid user configuration.")
                .with_hint("Run birka config and fix the reported configuration entries.");
            error
                .data
                .insert("file".into(), serde_json::to_value(&problem.file)?);
            error.data.insert("line".into(), problem.line.into());
            error.data.insert("key".into(), problem.key.clone().into());
            error
                .data
                .insert("detail".into(), problem.to_string().into());
            return Err(error);
        }
        Ok(())
    }

    /// Locates and reads this machine's configuration, retaining diagnostics for inspection.
    ///
    /// # Errors
    /// Returns a usage error if the configuration directory cannot be located.
    pub fn load() -> Result<Self> {
        Self::from_env(|key| env::var_os(key))
    }

    fn from_env(variable: impl Fn(&str) -> Option<std::ffi::OsString>) -> Result<Self> {
        let path = |key| variable(key).filter(|s| !s.is_empty()).map(PathBuf::from);
        let (dir, source) = if let Some(dir) = path("BIRKA_CONFIG_DIR") {
            (dir, DirectorySource::Env)
        } else if let Some(xdg) = path("XDG_CONFIG_HOME").filter(|p| p.is_absolute()) {
            (xdg.join("birka"), DirectorySource::Xdg)
        } else {
            let home = path("HOME").filter(|p| p.is_absolute()).ok_or_else(|| {
                Error::new(
                    ErrorCode::Usage,
                    "Cannot locate the configuration directory.",
                )
                .with_hint("Set BIRKA_CONFIG_DIR.")
            })?;
            (home.join(".config/birka"), DirectorySource::Default)
        };
        Ok(Self::read(&dir, source))
    }

    #[must_use]
    pub fn read(dir: &Path, source: DirectorySource) -> Self {
        let mut config = Self {
            directory: ConfigPath(dir.to_owned()),
            directory_source: source,
            files: Vec::new(),
            root: Vec::new(),
            actor: ActorConfig {
                fallback: Setting {
                    value: None,
                    source: ValueSource::Default,
                },
                session: Vec::new(),
            },
            serve: ServeConfig {
                port: Setting {
                    value: 8080,
                    source: ValueSource::Default,
                },
            },
            errors: Vec::new(),
        };
        let mut scalars = parse::ScalarDeclarations::new();
        let main = dir.join("config.toml");
        match fs::symlink_metadata(&main) {
            Ok(_) => config.read_file(&main, &mut scalars),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => config.file_error(&main, &e),
        }
        for path in config.drop_ins(&dir.join("config.d")) {
            config.read_file(&path, &mut scalars);
        }
        config
    }

    /// `config.d/*.toml` in lexical order. A subdirectory isn't a drop-in, even
    /// if its name has the suffix, but a dangling `config.d` symlink is an error.
    fn drop_ins(&mut self, drops: &Path) -> Vec<PathBuf> {
        let entries = match fs::read_dir(drops) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound && !drops.is_symlink() => {
                return Vec::new();
            }
            Err(e) => {
                self.file_error(drops, &e);
                return Vec::new();
            }
        };
        let mut paths = Vec::new();
        for entry in entries {
            match entry.map(|entry| entry.path()) {
                Ok(path) if path.extension().is_some_and(|ext| ext == "toml") && !path.is_dir() => {
                    paths.push(path);
                }
                Ok(_) => (),
                Err(e) => self.file_error(drops, &e),
            }
        }
        paths.sort();
        paths
    }

    fn read_file(&mut self, path: &Path, scalars: &mut parse::ScalarDeclarations) {
        let read = || {
            if !fs::metadata(path)?.is_file() {
                return Err(io::Error::other("Expected a regular configuration file."));
            }
            fs::read(path)
        };
        match read() {
            Ok(bytes) => {
                let name = ConfigPath(path.to_owned());
                match std::str::from_utf8(&bytes) {
                    Ok(text) => parse::merge(self, &name, text, scalars),
                    Err(error) => self.errors.push(ConfigProblem {
                        file: name.clone(),
                        line: 1 + bytes
                            .iter()
                            .take(error.valid_up_to())
                            .filter(|&&b| b == b'\n')
                            .count(),
                        key: "<file>".into(),
                        message: "Expected UTF-8 text.".into(),
                    }),
                }
                self.files.push(name);
            }
            Err(e) => self.file_error(path, &e),
        }
    }

    fn file_error(&mut self, path: &Path, error: &io::Error) {
        self.errors.push(ConfigProblem {
            file: ConfigPath(path.to_owned()),
            line: 1,
            key: "<file>".to_owned(),
            message: error.to_string(),
        });
    }
}

impl fmt::Display for ConfigProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{} [{}] {}",
            self.file, self.line, self.key, self.message
        )
    }
}
