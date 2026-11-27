use std::{env, ffi::OsString, process::Command};

use schemars::JsonSchema;
use serde::Serialize;

use crate::config::{ActorConfig, ValueSource};
use crate::{Error, ErrorCode, Result};

mod harness;
#[cfg(test)]
mod tests;

use harness::Ancestor;

// Private round-trip metadata for birka callbacks. A configured session prefix
// cannot contain a newline, so the separator preserves even an empty prefix.
const PLUGIN_SESSION: &str = "_BIRKA_PLUGIN_SESSION";

#[derive(Debug, Serialize, JsonSchema)]
pub struct ActorCandidate {
    pub actor: String,
    pub source: String,
    #[serde(skip)]
    prefix_len: Option<usize>,
}

impl ActorCandidate {
    fn named(actor: String, source: impl Into<String>) -> Self {
        Self {
            actor,
            source: source.into(),
            prefix_len: None,
        }
    }

    fn session(prefix: &str, id: &str, source: String) -> Self {
        Self {
            actor: format!("{prefix}{id}"),
            source,
            prefix_len: Some(prefix.len()),
        }
    }

    #[must_use]
    pub fn name(&self) -> ActorName<'_> {
        ActorName {
            full: &self.actor,
            prefix_len: self.prefix_len,
        }
    }
}

/// A full signature and, for session rules, the boundary between prefix and id.
#[derive(Clone, Copy)]
pub struct ActorName<'a> {
    pub(crate) full: &'a str,
    pub(crate) prefix_len: Option<usize>,
}

impl<'a, S: AsRef<str> + ?Sized> From<&'a S> for ActorName<'a> {
    fn from(name: &'a S) -> Self {
        Self {
            full: name.as_ref(),
            prefix_len: None,
        }
    }
}

impl<'a> ActorName<'a> {
    fn session_parts(self) -> Option<(&'a str, &'a str)> {
        self.full.split_at_checked(self.prefix_len?)
    }

    /// Passes the full Actor to a Plugin and preserves its display form on callbacks.
    pub fn set_plugin_env(self, command: &mut Command) {
        command.env("BIRKA_ACTOR", self.full);
        if let Some((prefix, id)) = self.session_parts() {
            command.env(PLUGIN_SESSION, format!("{prefix}\n{id}"));
        } else {
            command.env_remove(PLUGIN_SESSION);
        }
    }

    pub(crate) fn validate(self, hint: &str) -> Result<()> {
        if self.full.is_empty() || self.full.contains(char::is_control) {
            return Err(Error::new(
                ErrorCode::Invalid,
                "An Actor must be nonempty and contain no control characters.",
            )
            .with_hint(hint));
        }
        Ok(())
    }

    #[must_use]
    pub fn short(self) -> String {
        let actor = self.full;
        let Some((prefix, id)) = self.session_parts() else {
            return actor.to_owned();
        };
        let start = id.char_indices().rev().nth(7).map_or(0, |(n, _)| n);
        format!("{prefix}{}", id.split_at(start).1)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ActorResolution {
    #[serde(flatten)]
    pub selected: ActorCandidate,
    pub candidates: Vec<ActorCandidate>,
    /// Process ancestry could not distinguish the highest-ranked built-in sessions.
    #[serde(skip)]
    pub ambiguous: bool,
}

impl ActorResolution {
    /// Explains a signature that harness priority chose because ancestry could not.
    #[must_use]
    pub fn warning(&self) -> Option<String> {
        self.ambiguous.then(|| {
            format!(
                "Warning: could not distinguish multiple harness sessions by ancestry. Using {} by priority.",
                self.selected.source
            )
        })
    }
}

impl ActorConfig {
    /// Resolves the current Actor and the other available signatures in priority order.
    ///
    /// # Errors
    /// Returns `usage` for an empty explicit Actor or if no source supplies an Actor.
    pub fn resolve(&self, explicit: Option<&str>) -> Result<ActorResolution> {
        self.resolve_with(explicit, |key| env::var_os(key), harness::ancestors)
    }

    fn resolve_with(
        &self,
        explicit: Option<&str>,
        variable: impl Fn(&str) -> Option<OsString>,
        ancestors: impl FnOnce() -> Vec<Ancestor>,
    ) -> Result<ActorResolution> {
        let variable = |key: &str| variable(key).filter(|value| !value.is_empty());
        let text = |key: &str| variable(key)?.into_string().ok();
        let mut candidates = Vec::new();
        if let Some(actor) = explicit {
            candidates.push(ActorCandidate::named(actor.to_owned(), "flag"));
        }
        if let Some(actor) = text("BIRKA_ACTOR") {
            let mut candidate = ActorCandidate::named(actor, "env");
            if let Some(session) = text(PLUGIN_SESSION)
                && let Some((prefix, id)) = session.split_once('\n')
                && candidate.actor.strip_prefix(prefix) == Some(id)
            {
                candidate.prefix_len = Some(prefix.len());
            }
            candidates.push(candidate);
        }
        for rule in &self.session {
            if let ValueSource::File { file, .. } = &rule.env.source
                && let Some(id) = text(&rule.env.value)
            {
                candidates.push(ActorCandidate::session(
                    &rule.prefix.value,
                    &id,
                    format!("config:{file}"),
                ));
            }
        }
        let (builtin, ambiguous) = harness::candidates(variable, ancestors, candidates.is_empty());
        candidates.extend(builtin);
        if let Some(actor) = &self.fallback.value
            && let ValueSource::File { file, .. } = &self.fallback.source
        {
            candidates.push(ActorCandidate::named(
                actor.clone(),
                format!("fallback:{file}"),
            ));
        }
        if let Some(actor) = text("USER") {
            candidates.push(ActorCandidate::named(actor, "user"));
        }
        let mut candidates = candidates.into_iter();
        let selected = candidates
            .next()
            .filter(|c| !c.actor.is_empty())
            .ok_or_else(|| {
                Error::new(ErrorCode::Usage, "An Actor is required.")
                    .with_hint("Pass --actor, set BIRKA_ACTOR or configure actor.fallback.")
            })?;
        Ok(ActorResolution {
            selected,
            candidates: candidates.collect(),
            ambiguous,
        })
    }
}
