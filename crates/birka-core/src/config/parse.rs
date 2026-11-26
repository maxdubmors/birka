use std::path::Component;
use toml::{
    Spanned,
    de::{DeTable, DeValue},
};

use super::{
    Config, ConfigPath, ConfigProblem, RootRule, SessionRule, Setting, ValueSource, marker_path,
};

pub(super) type ScalarDeclarations = std::collections::BTreeMap<&'static str, ValueSource>;

/// Spans from the TOML parser are byte offsets. Use the original text (including
/// comments and blank lines) to locate every declaration in this file.
struct Input<'a> {
    file: &'a ConfigPath,
    line_starts: Vec<usize>,
    errors: Vec<ConfigProblem>,
    syntax: Vec<toml::de::Error>,
    scalars: &'a mut ScalarDeclarations,
}

impl Input<'_> {
    fn line(&self, offset: usize) -> usize {
        self.line_starts.partition_point(|&start| start <= offset)
    }

    fn setting<T>(&self, value: T, offset: usize) -> Setting<T> {
        Setting {
            value,
            source: ValueSource::File {
                file: self.file.to_owned(),
                line: self.line(offset),
            },
        }
    }

    fn problem(&mut self, offset: usize, key: &str, message: impl Into<String>) {
        self.errors.push(ConfigProblem {
            file: self.file.to_owned(),
            line: self.line(offset),
            key: key.to_owned(),
            message: message.into(),
        });
    }

    /// The recovering parser can synthesize a value after a syntax error. Keep
    /// the diagnostic under the real TOML key and never merge that value.
    fn valid_value(&mut self, key: &str, start: usize, value: &Spanned<DeValue<'_>>) -> bool {
        let field = start..=value.span().end;
        let errors: Vec<_> = self
            .syntax
            .extract_if(.., |e| e.span().is_some_and(|s| field.contains(&s.start)))
            .collect();
        let valid = errors.is_empty();
        for error in errors {
            let offset = error.span().map_or(start, |s| s.start);
            self.problem(offset, key, error.message());
        }
        valid
    }

    fn scalar<T>(
        &mut self,
        dst: &mut Setting<T>,
        key: &'static str,
        offset: usize,
        raw: &Spanned<DeValue<'_>>,
        value: Option<T>,
        expected: &str,
    ) {
        let setting = self.setting(value, offset);
        let first = if let Some(previous) = self.scalars.get(key) {
            self.problem(offset, key, format!("Already set at {previous}."));
            false
        } else {
            self.scalars.insert(key, setting.source.clone());
            true
        };
        if !self.valid_value(key, offset, raw) {
            return;
        }
        if let Some(value) = setting.value {
            if first {
                *dst = Setting {
                    value,
                    source: setting.source,
                };
            }
        } else {
            self.problem(offset, key, expected);
        }
    }

    fn read_table(&mut self, config: &mut Config, section: &str, table: &DeTable<'_>) {
        for (key, value) in table {
            let name = key.get_ref().as_ref();
            let offset = key.span().start;
            match (section, name) {
                ("", "actor" | "serve") => {
                    if let Some(table) = value.get_ref().as_table() {
                        self.read_table(config, name, table);
                    } else {
                        self.problem(offset, name, "Expected a table.");
                    }
                }
                ("", "root") => self.read_roots(config, value),
                ("actor", "session") => {
                    for [(env, env_at), (prefix, prefix_at)] in
                        self.rule_fields("actor.session", value, ["env", "prefix"])
                    {
                        config.actor.session.push(SessionRule {
                            env: self.setting(env.to_owned(), env_at),
                            prefix: self.setting(prefix.to_owned(), prefix_at),
                        });
                    }
                }
                ("actor", "fallback") => {
                    let name = value
                        .get_ref()
                        .as_str()
                        .filter(|s| !s.is_empty() && !s.contains(char::is_control));
                    self.scalar(
                        &mut config.actor.fallback,
                        "actor.fallback",
                        offset,
                        value,
                        name.map(|s| Some(s.to_owned())),
                        "Expected a nonempty Actor name without control characters.",
                    );
                }
                ("serve", "port") => {
                    let port = value
                        .get_ref()
                        .as_integer()
                        .and_then(|n| i64::from_str_radix(n.as_str(), n.radix()).ok())
                        .and_then(|n| u16::try_from(n).ok());
                    self.scalar(
                        &mut config.serve.port,
                        "serve.port",
                        offset,
                        value,
                        port,
                        "Expected an integer port from 0 to 65535.",
                    );
                }
                _ => {
                    let path = if section.is_empty() {
                        name.to_owned()
                    } else {
                        format!("{section}.{name}")
                    };
                    self.problem(offset, &path, "Unknown configuration key.");
                }
            }
        }
    }

    fn read_roots(&mut self, config: &mut Config, value: &Spanned<DeValue<'_>>) {
        for [(marker, marker_at), (repo, repo_at)] in
            self.rule_fields("root", value, ["marker", "repo"])
        {
            if let Some(old) = config.root.iter().find(|rule| {
                marker_path(&rule.marker.value) == marker_path(marker) && rule.repo.value != repo
            }) {
                self.problem(
                    repo_at,
                    "root.repo",
                    format!(
                        "Marker {marker:?} already has a different repository key at {}.",
                        old.repo.source
                    ),
                );
            } else {
                config.root.push(RootRule {
                    marker: self.setting(marker.to_owned(), marker_at),
                    repo: self.setting(repo.to_owned(), repo_at),
                });
            }
        }
    }

    fn rule_fields<'t>(
        &mut self,
        section: &str,
        value: &'t Spanned<DeValue<'_>>,
        fields: [&str; 2],
    ) -> Vec<[(&'t str, usize); 2]> {
        let mut rows = Vec::new();
        let Some(array) = value.get_ref().as_array() else {
            self.problem(value.span().start, section, "Expected an array of tables.");
            return rows;
        };
        for entry in array {
            let header = entry.span().start;
            let Some(table) = entry.get_ref().as_table() else {
                self.problem(header, section, "Expected a rule table.");
                continue;
            };
            for key in table
                .keys()
                .filter(|k| !fields.contains(&k.get_ref().as_ref()))
            {
                self.problem(
                    key.span().start,
                    &format!("{section}.{}", key.get_ref()),
                    "Unknown configuration key.",
                );
            }
            let values = fields.map(|name| {
                let path = format!("{section}.{name}");
                let Some((key, value)) = table.get_key_value(name) else {
                    self.problem(header, &path, "Missing required key.");
                    return None;
                };
                let offset = key.span().start;
                if !self.valid_value(&path, offset, value) {
                    return None;
                }
                let Some(text) = value.get_ref().as_str() else {
                    self.problem(offset, &path, "Expected a string.");
                    return None;
                };
                if let Some(message) = invalid_rule_field(name, text) {
                    self.problem(offset, &path, message);
                    return None;
                }
                Some((text, offset))
            });
            if let [Some(a), Some(b)] = values {
                rows.push([a, b]);
            }
        }
        rows
    }
}

fn invalid_rule_field(name: &str, value: &str) -> Option<&'static str> {
    match name {
        "marker" => {
            let path = marker_path(value);
            (path.as_os_str().is_empty()
                || value.contains('\0')
                || !path.components().all(|c| matches!(c, Component::Normal(_))))
            .then_some("Expected a marker path within the repository root.")
        }
        "repo" if value.is_empty() => Some("Expected a nonempty repository key."),
        "env" if value.is_empty() || value.contains(['\0', '=']) => {
            Some("Expected an environment variable name.")
        }
        "prefix" if value.contains(char::is_control) => {
            Some("Actor prefixes cannot contain control characters.")
        }
        _ => None,
    }
}

pub(super) fn merge(
    config: &mut Config,
    file: &ConfigPath,
    text: &str,
    scalars: &mut ScalarDeclarations,
) {
    let (mut doc, mut syntax) = DeTable::parse_recoverable(text);
    let declarations = if syntax.is_empty() {
        Vec::new()
    } else {
        super::syntax::declarations(text)
    };
    let repaired = super::syntax::without_incomplete(text, &declarations);
    if let Some(text) = &repaired {
        let (recovered, more) = DeTable::parse_recoverable(text);
        doc = recovered;
        for error in more {
            if !syntax
                .iter()
                .any(|e| e.span() == error.span() && e.message() == error.message())
            {
                syntax.push(error);
            }
        }
    }
    let mut input = Input {
        file,
        line_starts: std::iter::once(0)
            .chain(text.match_indices('\n').map(|(n, _)| n + 1))
            .collect(),
        errors: Vec::new(),
        syntax,
        scalars,
    };
    input.read_table(config, "", doc.get_ref());
    // A malformed header or duplicate key may have no node in the recovered document.
    for error in std::mem::take(&mut input.syntax) {
        let offset = error.span().map_or(0, |s| s.start);
        input.problem(
            offset,
            super::syntax::key_at(&declarations, offset),
            error.message(),
        );
    }
    input.errors.sort_by_key(|e| e.line);
    config.errors.extend(input.errors);
}
