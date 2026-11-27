use std::{
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};

use comrak::{Arena, Options, format_html, nodes::NodeValue, parse_document};
use dom_query::{Document, NodeRef};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::IssueLink;
use crate::{Error, ErrorCode, Result, project::named_project};

pub(super) struct Markdown<'a> {
    pub tx: &'a Connection,
    pub project: Uuid,
    scratch_file: Option<String>,
}

struct Target {
    issue: IssueLink,
    href: String,
}

impl Target {
    fn apply(&self, anchor: NodeRef<'_>) {
        anchor.set_attr("href", &self.href);
        anchor.set_attr("title", &self.issue.title);
        if self.issue.state == "closed" {
            let strike = anchor.tree.new_element("del");
            for child in anchor.children() {
                strike.append_child(&child);
            }
            anchor.append_child(&strike);
        }
    }
}

static MENTIONS: LazyLock<std::result::Result<Regex, regex::Error>> =
    LazyLock::new(|| Regex::new(r"[a-zA-Z0-9._-]*#[0-9]+\b"));

fn gfm_fragment(source: &str, mentions: &Regex) -> Result<Document> {
    let mut options = Options::default();
    options.extension.strikethrough = true;
    options.extension.table = true;
    options.extension.autolink = true;
    options.extension.tasklist = true;
    // Ammonia sanitizes the final fragment, including raw HTML.
    options.render.r#unsafe = true;
    let arena = Arena::new();
    let root = parse_document(&arena, source, &options);
    // GFM can recognize a Project name such as www.example.org#42 as a URL.
    // Only generated links occupy the same source span as their label.
    let autolinks = root
        .descendants()
        .filter_map(|node| {
            let child = node.first_child()?;
            let data = child.data();
            if let NodeValue::Link(_) = node.data().value
                && let NodeValue::Text(ref label) = data.value
                && data.sourcepos == node.data().sourcepos
                && mentions.find(label).is_some_and(|m| m.as_str() == label)
            {
                Some((node, child))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    for (link, label) in autolinks {
        link.insert_before(label);
        link.detach();
    }
    let mut html = String::new();
    format_html(root, &options, &mut html)
        .map_err(|e| Error::library(ErrorCode::Internal, "Cannot render Markdown.", e))?;
    Ok(Document::fragment(html))
}

// Resolve paths from the imported document without touching its checkout.
fn scratch_path(source: Option<&str>, url: &str) -> Option<String> {
    let relative = url.split(['?', '#']).next()?;
    if relative.is_empty() || ammonia::Url::parse(relative).is_ok() {
        return None;
    }
    let decoded = percent_encoding::percent_decode_str(relative)
        .decode_utf8()
        .ok()?;
    let path = Path::new(decoded.trim_start_matches("./"));
    let mut resolved = if path.starts_with(".scratch") {
        PathBuf::new()
    } else {
        source
            .and_then(|p| Path::new(p).parent())
            .unwrap_or(Path::new(""))
            .to_owned()
    };
    for component in path.components() {
        match component {
            Component::Normal(name) => resolved.push(name),
            Component::ParentDir if resolved.pop() => {}
            _ => return None,
        }
    }
    resolved.into_os_string().into_string().ok()
}

impl<'a> Markdown<'a> {
    pub(super) fn for_issue(tx: &'a Connection, project: Uuid, id: Uuid) -> Result<Self> {
        let scratch_file = tx
            .query_row(
                "SELECT key FROM external_refs WHERE issue_id = ?1 AND system = 'scratch'
                 AND NOT related_only ORDER BY key LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(Self {
            tx,
            project,
            scratch_file,
        })
    }

    fn external(&self, url: &str) -> Result<Option<Target>> {
        let mut lookup = self.tx.prepare_cached(
            "SELECT CAST(i.number AS TEXT) AS number, i.title, i.close_reason
             FROM external_refs r JOIN issues i ON i.id = r.issue_id
             WHERE i.project_id = ?1
             AND (r.url = ?2 OR (r.system = 'scratch' AND r.key IN (?2, ?3)))
             ORDER BY r.related_only, (r.key = ?3) DESC, i.number LIMIT 1",
        )?;
        let issue = lookup
            .query_row(
                params![
                    self.project,
                    url,
                    scratch_path(self.scratch_file.as_deref(), url)
                ],
                IssueLink::from_row,
            )
            .optional()?;
        Ok(issue.map(|issue| Target {
            href: format!("?issue={}", issue.number),
            issue,
        }))
    }

    fn mention(&self, reference: &str) -> Result<Option<Target>> {
        let Some((project_name, digits)) = reference.split_once('#') else {
            return Ok(None);
        };
        let Ok(number) = digits.parse::<i64>() else {
            return Ok(None);
        };
        let (project, other_path) = if project_name.is_empty() {
            (self.project, None)
        } else {
            let Some(p) = named_project(self.tx, project_name)? else {
                return Ok(None);
            };
            (p.id, (p.id != self.project).then(|| p.web_path()))
        };
        let mut lookup = self.tx.prepare_cached(
            "SELECT CAST(number AS TEXT) AS number, title, close_reason FROM issues
             WHERE project_id = ?1 AND number = ?2",
        )?;
        let issue = lookup
            .query_row(params![project, number], IssueLink::from_row)
            .optional()?;
        Ok(issue.map(|issue| Target {
            href: other_path.map_or_else(
                || format!("?issue={number}"),
                |path| format!("{path}/{number}"),
            ),
            issue,
        }))
    }

    fn link_mentions(&self, node: NodeRef<'_>, pattern: &Regex) -> Result<()> {
        let text = node.text();
        let mut tail = None;
        for m in pattern.find_iter(&text) {
            if let Some(target) = self.mention(m.as_str())? {
                node.insert_before(&node.tree.new_text(&text[tail.unwrap_or(0)..m.start()]));
                let anchor = node.tree.new_element("a");
                anchor.set_text(m.as_str());
                target.apply(anchor);
                node.insert_before(&anchor);
                tail = Some(m.end());
            }
        }
        if let Some(start) = tail {
            node.set_text(&text[start..]);
        }
        Ok(())
    }

    fn link_destination(&self, anchor: NodeRef<'_>) -> Result<()> {
        if let Some(href) = anchor.attr("href")
            && let Some(target) = self.external(&href)?
        {
            target.apply(anchor);
        }
        Ok(())
    }

    pub(super) fn render(&self, source: &str) -> Result<String> {
        let pattern = MENTIONS
            .as_ref()
            .map_err(|e| Error::library(ErrorCode::Internal, "Cannot parse Issue mentions.", e))?;
        let doc = gfm_fragment(source, pattern)?;
        let mut pending = vec![doc.root()];
        while let Some(node) = pending.pop() {
            match node.node_name().as_deref() {
                Some("a") => self.link_destination(node)?,
                Some("code" | "pre") => {}
                None if node.is_text() => self.link_mentions(node, pattern)?,
                _ => pending.extend(node.children()),
            }
        }
        Ok(ammonia::Builder::default()
            .add_tags(&["input"])
            .add_tag_attributes("input", &["checked"])
            .set_tag_attribute_value("input", "type", "checkbox")
            .set_tag_attribute_value("input", "disabled", "")
            .clean(&doc.html_root().inner_html())
            .to_string())
    }
}
