use std::{collections::BTreeSet, ops::Range};

use birka_core::CloseReason;
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag};

use super::Tickets;

#[derive(Default)]
pub(super) struct Document {
    pub title: String,
    pub body: String,
    pub reason: Option<CloseReason>,
    pub labels: BTreeSet<String>,
    pub blocked_by: Vec<String>,
    pub comments: Vec<String>,
}

// Offset ranges let us keep the original Markdown, including CRLF and code samples.
fn events_at(markdown: &str, level: usize) -> impl Iterator<Item = (Event<'_>, Range<usize>)> {
    let mut depth = 0;
    Parser::new(markdown)
        .into_offset_iter()
        .filter(move |(event, _)| {
            let at_level = depth == level;
            match event {
                Event::Start(_) => depth += 1,
                Event::End(_) => {
                    depth -= 1;
                    return false;
                }
                _ => {}
            }
            at_level
        })
}

fn tags_at(markdown: &str, level: usize) -> impl Iterator<Item = (Tag<'_>, Range<usize>)> {
    events_at(markdown, level).filter_map(|(event, span)| match event {
        Event::Start(tag) => Some((tag, span)),
        _ => None,
    })
}

// A newline inside inline code, emphasis or a link is part of that example.
fn header_lines(paragraph: &str) -> impl Iterator<Item = &str> {
    let mut start = 0;
    events_at(paragraph, 1)
        .filter_map(|(event, span)| {
            matches!(event, Event::SoftBreak | Event::HardBreak).then_some(span.end)
        })
        .chain(std::iter::once(paragraph.len()))
        .map(move |end| {
            let text = &paragraph[start..end];
            start = end;
            text
        })
}

fn title(heading: &str) -> Option<&str> {
    let title = heading.trim().strip_prefix("# ")?.trim();
    let rest = title.trim_start_matches(|c: char| c.is_ascii_digit());
    let title = if rest.len() < title.len() {
        rest.trim_start()
            .strip_prefix(['—', ':'])
            .map_or(title, str::trim_start)
    } else {
        title
    };
    (!title.is_empty()).then_some(title)
}

fn field(line: &str) -> Option<(&str, &str)> {
    let (name, rest) = line.trim().split_once(':')?;
    let (name, value) = if let Some(name) = name.strip_prefix("**") {
        (name, rest.strip_prefix("**")?)
    } else {
        (name, rest)
    };
    Some((name, value.trim()))
}

fn blocker<'a, 's>(item: &'s str, tickets: &'a Tickets) -> Option<(&'a str, &'s str)> {
    if item.starts_with('[') {
        let (Tag::Link { dest_url, .. }, span) = tags_at(item, 1).next()? else {
            return None;
        };
        if span.start != 0 {
            return None;
        }
        let target = dest_url.strip_prefix("./").unwrap_or(&dest_url);
        let name = target.strip_prefix("issues/").unwrap_or(target);
        return Some((tickets.named(name)?, &item[span.end..]));
    }
    let item = item.strip_prefix('#').unwrap_or(item);
    let (digits, rest) = item.split_at(
        item.find(|c: char| !c.is_ascii_digit())
            .unwrap_or(item.len()),
    );
    let key = tickets.numbered(digits.parse().ok()?)?;
    let rest = rest.trim_start();
    if rest.is_empty() || rest.starts_with(',') {
        return Some((key, rest));
    }
    let caption = rest
        .strip_prefix(':')
        .or_else(|| rest.strip_prefix("— "))
        .or_else(|| rest.strip_prefix("- "))?;
    // Commas in a ticket title are ordinary text until another reference starts.
    let separator = caption.match_indices(',').find(|(i, _)| {
        let next = caption[i + 1..].trim_start();
        next.is_empty()
            || next.starts_with(['[', '#', ','])
            || next.starts_with(|c: char| c.is_ascii_digit())
    });
    Some((key, separator.map_or("", |(i, _)| &caption[i..])))
}

fn blockers(value: &str, tickets: &Tickets) -> Option<Vec<String>> {
    match value.trim_end_matches('.').to_ascii_lowercase().as_str() {
        "none" | "none (can start immediately)" | "none — can start immediately" => {
            Some(Vec::new())
        }
        _ => {
            let mut result = Vec::new();
            let mut remaining = value;
            loop {
                let (key, rest) = blocker(remaining.trim_start(), tickets)?;
                result.push(key.to_owned());
                let rest = rest.trim_start();
                if rest.is_empty() {
                    return Some(result);
                }
                remaining = rest.strip_prefix(',')?;
            }
        }
    }
}

enum Metadata {
    Absent,
    Applied,
    Unrecognized,
}

// Local Status, close reason, and whether the Status is itself a triage Label.
const STATUSES: &[(&str, Option<CloseReason>, bool)] = &[
    ("open", None, false),
    ("claimed", None, false),
    ("resolved", Some(CloseReason::Completed), false),
    ("completed", Some(CloseReason::Completed), false),
    ("done", Some(CloseReason::Completed), false),
    ("needs-triage", None, true),
    ("needs-info", None, true),
    ("ready-for-agent", None, true),
    ("ready-for-human", None, true),
    ("wontfix", Some(CloseReason::NotPlanned), true),
];

impl Document {
    fn metadata(&mut self, line: &str, tickets: &Tickets) -> Metadata {
        let Some((name, value)) = field(line) else {
            return Metadata::Absent;
        };
        match (name, value) {
            ("Status", _)
                if let Some(&(_, reason, triage)) =
                    STATUSES.iter().find(|(s, _, _)| *s == value) =>
            {
                self.reason = reason;
                if triage {
                    self.labels.insert(value.into());
                }
            }
            ("Type", "research" | "prototype" | "grilling" | "task") => {
                self.labels.insert(format!("wayfinder:{value}"));
            }
            ("Blocked by", _) if let Some(blockers) = blockers(value, tickets) => {
                self.blocked_by.extend(blockers);
            }
            ("Status" | "Type" | "Blocked by", _) => return Metadata::Unrecognized,
            _ => return Metadata::Absent,
        }
        Metadata::Applied
    }

    fn comment_list(
        &mut self,
        heading: &str,
        section: &str,
        key: &str,
        warnings: &mut Vec<String>,
    ) {
        let mut remaining = String::new();
        let mut cursor = 0;
        for (tag, span) in tags_at(section, 1) {
            if !matches!(tag, Tag::Item) {
                continue;
            }
            let raw = &section[span.clone()];
            let Some((_, text)) = raw.trim_start().split_once(char::is_whitespace) else {
                continue;
            };
            let text = text.trim_matches(['\r', '\n']);
            if !text.trim().is_empty() {
                self.comments.push(text.into());
                remaining.push_str(&section[cursor..span.start]);
                cursor = span.end;
            }
        }
        remaining.push_str(&section[cursor..]);
        if !remaining.trim().is_empty() {
            self.body.push_str(heading);
            self.body.push_str(&remaining);
            warnings.push(format!(
                "{key}: kept text outside comment items under ## Comments."
            ));
        }
    }
}

pub(super) fn parse(
    source: &str,
    fallback: &str,
    key: &str,
    tickets: &Tickets,
    warnings: &mut Vec<String>,
) -> Document {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut doc = Document::default();
    let mut header = true;
    let mut unknown_metadata = false;
    let mut cursor = 0;
    let mut blocks = tags_at(source, 0).peekable();
    while let Some((tag, span)) = blocks.next() {
        doc.body.push_str(&source[cursor..span.start]);
        let raw = &source[span.clone()];
        match tag {
            Tag::Heading {
                level: HeadingLevel::H1,
                ..
            } if header
                && doc.title.is_empty()
                && let Some(title) = title(raw) =>
            {
                doc.title = title.into();
            }
            Tag::Heading {
                level: HeadingLevel::H2,
                ..
            } if matches!(raw.trim(), "## Answer" | "## Comments") => {
                header = false;
                while blocks
                    .next_if(|(tag, _)| {
                        !matches!(
                            tag,
                            Tag::Heading {
                                level: HeadingLevel::H1 | HeadingLevel::H2,
                                ..
                            }
                        )
                    })
                    .is_some()
                {}
                cursor = blocks.peek().map_or(source.len(), |(_, next)| next.start);
                let section = &source[span.end..cursor];
                if raw.trim() == "## Answer" {
                    let answer = section.trim_matches(['\r', '\n']);
                    if !answer.trim().is_empty() {
                        doc.comments.push(answer.into());
                    }
                } else {
                    doc.comment_list(raw, section, key, warnings);
                }
                continue;
            }
            Tag::Heading { .. } => {
                header = false;
                doc.body.push_str(raw);
            }
            Tag::Paragraph if header => {
                for line in header_lines(raw) {
                    match doc.metadata(line, tickets) {
                        Metadata::Applied => {}
                        Metadata::Absent => doc.body.push_str(line),
                        Metadata::Unrecognized => {
                            unknown_metadata = true;
                            doc.body.push_str(line);
                            warnings.push(format!("{key}: unrecognized {}", line.trim()));
                        }
                    }
                }
            }
            _ => doc.body.push_str(raw),
        }
        cursor = span.end;
    }
    doc.body.push_str(&source[cursor..]);
    if doc.title.is_empty() {
        doc.title = fallback.into();
    }
    if unknown_metadata {
        doc.reason = None;
    }
    doc
}
