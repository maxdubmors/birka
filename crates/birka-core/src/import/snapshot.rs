use std::{cmp::Ordering, collections::BTreeSet, io::Read};

use chrono::{DateTime, FixedOffset};
use serde::Deserialize;

use super::invalid;
use crate::{
    ActorName, CloseReason, Error, ErrorCode, ExternalRef, Label, Result, issue::validate_title,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    version: u32,
    pub(super) source: String,
    #[serde(deserialize_with = "objects")]
    pub(super) labels: Vec<Label>,
    #[serde(deserialize_with = "objects")]
    pub(super) issues: Vec<SnapshotIssue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SnapshotIssue {
    #[serde(rename = "ref")]
    pub reference: String,
    pub number: Option<i64>,
    pub title: String,
    pub body: String,
    state: String,
    #[serde(default, deserialize_with = "reason")]
    pub reason: Option<CloseReason>,
    pub created_at: Timestamp,
    pub closed_at: Option<Timestamp>,
    pub author: String,
    pub labels: Vec<String>,
    pub parent: Option<String>,
    pub position: Option<i64>,
    pub blocked_by: Vec<String>,
    #[serde(deserialize_with = "objects")]
    pub comments: Vec<SnapshotComment>,
    #[serde(deserialize_with = "objects")]
    pub refs: Vec<ExternalRef>,
}

// Serde's enum decoder also accepts {"completed":null}; v1 requires a string.
fn reason<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<CloseReason>, D::Error> {
    Option::<String>::deserialize(d)?
        .map(|s| s.parse().map_err(serde::de::Error::custom))
        .transpose()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SnapshotComment {
    pub author: String,
    pub at: Timestamp,
    pub body: String,
}

/// Keep the original spelling in history, compare instants across UTC offsets.
#[derive(Deserialize)]
#[serde(try_from = "String")]
pub(super) struct Timestamp {
    pub text: String,
    instant: DateTime<FixedOffset>,
}

impl Timestamp {
    pub(super) fn compare(&self, other: &Self) -> Ordering {
        // RFC 3339 permits more fractional digits than chrono's nanoseconds.
        fn fraction(text: &str) -> &str {
            text.split_once('.')
                .and_then(|(_, rest)| rest.split(['+', '-', 'Z', 'z']).next())
                .unwrap_or_default()
                .trim_end_matches('0')
        }
        self.instant
            .cmp(&other.instant)
            .then_with(|| fraction(&self.text).cmp(fraction(&other.text)))
    }
}

impl TryFrom<String> for Timestamp {
    type Error = chrono::ParseError;

    fn try_from(text: String) -> std::result::Result<Self, Self::Error> {
        let instant = DateTime::parse_from_rfc3339(&text)?;
        Ok(Self { text, instant })
    }
}

impl Snapshot {
    /// Reads the public JSON format before acquiring a Store lock.
    ///
    /// # Errors
    /// Returns `invalid` for malformed JSON or an unsupported snapshot.
    pub fn read(input: impl Read) -> Result<Self> {
        let mut json = serde_json::Deserializer::from_reader(input);
        let mut unknown = None;
        // Label and ExternalRef are also decoded by history and replay, which allow additive fields.
        let Object(mut snapshot): Object<Self> = serde_ignored::deserialize(&mut json, |path| {
            unknown.get_or_insert_with(|| path.to_string());
        })
        .and_then(|snapshot| json.end().map(|()| snapshot))
        .map_err(|error| {
            Error::library(
                ErrorCode::Invalid,
                "Cannot read the import snapshot.",
                error,
            )
            .with_hint("Pass a version 1 JSON snapshot as described in docs/import.md.")
        })?;
        if let Some(path) = unknown {
            return Err(invalid(format!("Unknown snapshot field {path:?}.")));
        }
        if snapshot.version != 1 {
            return Err(invalid("Unsupported import snapshot version."));
        }
        if snapshot.source.trim().is_empty() {
            return Err(invalid("The snapshot source must be nonempty."));
        }
        snapshot.labels = snapshot
            .labels
            .into_iter()
            .map(|label| {
                label.validated().map_err(|e| {
                    e.with_hint("Correct the Label name or color in the snapshot's labels array.")
                })
            })
            .collect::<Result<_>>()?;
        let mut handles = BTreeSet::new();
        let mut identities = BTreeSet::new();
        for issue in &snapshot.issues {
            if issue.reference.trim().is_empty() || !handles.insert(&issue.reference) {
                return Err(invalid(
                    "Every snapshot Issue needs a unique, nonempty ref.",
                ));
            }
            issue.validate()?;
            if !identities.insert(issue.source_ref()?.identity()) {
                return Err(invalid(
                    "Two snapshot Issues have the same source reference.",
                ));
            }
        }
        Ok(snapshot)
    }
}

// Serde also accepts positional arrays for named structs. The snapshot contract
// requires JSON objects, including the nested Label, comment and reference objects.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct ObjectVisitor<T>(std::marker::PhantomData<T>);

        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for ObjectVisitor<T> {
            type Value = Object<T>;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                T::deserialize(serde::de::value::MapAccessDeserializer::new(map)).map(Object)
            }
        }
        d.deserialize_map(ObjectVisitor(std::marker::PhantomData))
    }
}

fn objects<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<T>, D::Error> {
    Ok(Vec::<Object<T>>::deserialize(d)?
        .into_iter()
        .map(|Object(item)| item)
        .collect())
}

impl SnapshotIssue {
    pub(super) fn source_ref(&self) -> Result<&ExternalRef> {
        self.refs
            .first()
            .ok_or_else(|| invalid("An Issue needs an external reference for repeat imports."))
    }

    fn validate(&self) -> Result<()> {
        validate_title(&self.title)
            .map_err(|e| e.with_hint("Set a nonempty, single-line title in the snapshot."))?;
        for author in std::iter::once(&self.author).chain(self.comments.iter().map(|c| &c.author)) {
            ActorName::from(author)
                .validate("Set a nonempty, single-line author in the snapshot.")?;
        }
        for reference in &self.refs {
            reference.validate().map_err(|e| {
                e.with_hint("Correct system, key or url in the Issue's refs array in the snapshot.")
            })?;
        }
        if self.number.is_some_and(|n| n <= 0) {
            return Err(invalid("Issue numbers must be positive."));
        }
        if self.position.is_some() && self.parent.is_none() {
            return Err(invalid("Only a child Issue can have a position."));
        }
        match (self.state.as_str(), self.reason, &self.closed_at) {
            ("open", None, None) | ("closed", Some(_), Some(_)) => Ok(()),
            _ => Err(invalid(
                "Use state open without closure fields or closed with both reason and closed_at.",
            )),
        }
    }
}
