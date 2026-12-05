use std::{env, ffi::OsString};

use schemars::JsonSchema;
use serde::Serialize;

use crate::config::{ActorConfig, ValueSource};
use crate::{Error, ErrorCode, Result};

mod display;
mod harness;
mod title;
pub(crate) use display::{DisplayName, StoredActorName, session_prefix};
#[cfg(test)]
mod tests;

use harness::Ancestor;

#[derive(Debug, Serialize, JsonSchema)]
pub struct ActorCandidate {
    pub actor: String,
    pub source: String,
    #[serde(flatten)]
    pub(crate) display: Option<DisplayName>,
    #[serde(skip)]
    snapshot: Option<DisplayName>,
    #[serde(skip)]
    prefix_len: Option<usize>,
}

impl ActorCandidate {
    fn named(actor: String, source: impl Into<String>) -> Self {
        Self {
            actor,
            source: source.into(),
            display: None,
            snapshot: None,
            prefix_len: None,
        }
    }

    fn session(prefix: &str, id: &str, source: String) -> Self {
        Self {
            actor: format!("{prefix}{id}"),
            source,
            display: None,
            snapshot: None,
            prefix_len: Some(prefix.len()),
        }
    }

    #[must_use]
    pub fn name(&self) -> ActorName<'_> {
        ActorName::stored(&self.actor, self.prefix_len).with_display(self.display.as_ref())
    }

    pub(crate) fn describe(&mut self, stored: StoredActorName) {
        self.prefix_len = self.prefix_len.or(stored.prefix_len);
        self.display = stored.display;
    }

    /// Takes one best-effort title snapshot before entering the write transaction.
    #[must_use]
    pub fn signature(&mut self) -> ActorName<'_> {
        self.snapshot = self.harness_title();
        ActorName {
            snapshot: self.snapshot.as_ref(),
            ..self.name()
        }
    }

    fn harness_title(&self) -> Option<DisplayName> {
        harness::snapshot(
            self.source.strip_prefix("builtin:")?,
            self.actor.get(self.prefix_len?..)?,
        )
    }
}

impl std::fmt::Display for ActorCandidate {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{} ({}", self.name().human(), self.source)?;
        if let Some(name) = &self.display {
            write!(out, ", {}", name.source)?;
        }
        write!(out, ")")
    }
}

/// A full signature and, for session rules, the boundary between prefix and id.
#[derive(Clone, Copy)]
pub struct ActorName<'a> {
    pub(crate) full: &'a str,
    pub(crate) prefix_len: Option<usize>,
    pub(crate) snapshot: Option<&'a DisplayName>,
    pub(crate) display: Option<&'a DisplayName>,
}

impl<'a, S: AsRef<str> + ?Sized> From<&'a S> for ActorName<'a> {
    fn from(name: &'a S) -> Self {
        Self::stored(name.as_ref(), None)
    }
}

impl<'a> ActorName<'a> {
    pub(crate) fn stored(full: &'a str, prefix_len: Option<usize>) -> Self {
        Self {
            full,
            prefix_len,
            snapshot: None,
            display: None,
        }
    }

    pub(crate) fn with_display(mut self, display: Option<&'a DisplayName>) -> Self {
        self.display = display;
        self
    }

    #[must_use]
    pub fn human(self) -> String {
        let short = self.short();
        match self.display {
            Some(name) => format!("{} ({short})", name.value),
            None => short,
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
        let Some((prefix, id)) = self.prefix_len.and_then(|n| actor.split_at_checked(n)) else {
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
            candidates.push(ActorCandidate::named(actor, "env"));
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
        let mut selected = candidates
            .next()
            .filter(|c| !c.actor.is_empty())
            .ok_or_else(|| {
                Error::new(ErrorCode::Usage, "An Actor is required.")
                    .with_hint("Pass --actor, set BIRKA_ACTOR or configure actor.fallback.")
            })?;
        let candidates: Vec<_> = candidates.collect();
        // A Plugin gets its caller's session Actor as BIRKA_ACTOR and inherits the
        // session, so its callbacks sign with the same short form as the caller.
        selected.prefix_len = selected.prefix_len.or_else(|| {
            candidates
                .iter()
                .find_map(|c| c.prefix_len.filter(|_| c.actor == selected.actor))
        });
        Ok(ActorResolution {
            selected,
            candidates,
            ambiguous,
        })
    }
}
