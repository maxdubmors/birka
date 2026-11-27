use std::{collections::HashSet, fmt, process::Command};

use birka_core::{Error, ErrorCode, Result};
use serde::{Deserialize, de::DeserializeOwned};

pub(super) fn unavailable(detail: impl fmt::Display) -> Error {
    Error::new(
        ErrorCode::SourceUnavailable,
        "Cannot read Issues from GitHub.",
    )
    .with_hint(format!(
        "Check that gh is installed, run gh auth status and verify repository access.\n{detail}"
    ))
}

#[derive(Deserialize)]
struct Response<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<GraphqlError>,
}

#[derive(Deserialize)]
struct GraphqlError {
    message: String,
}

pub(super) fn query<T: DeserializeOwned>(document: &str, variables: &[(&str, &str)]) -> Result<T> {
    let mut gh = Command::new("gh");
    gh.args(["api", "graphql", "-f"])
        .arg(format!("query={document}"));
    for (name, value) in variables {
        gh.arg("-f").arg(format!("{name}={value}"));
    }
    let output = gh.output().map_err(unavailable)?;
    if !output.status.success() {
        return Err(unavailable(
            String::from_utf8_lossy(&output.stderr).trim_end(),
        ));
    }
    let response: Response<T> = serde_json::from_slice(&output.stdout).map_err(unavailable)?;
    if !response.errors.is_empty() {
        let messages: Vec<_> = response.errors.into_iter().map(|e| e.message).collect();
        return Err(unavailable(messages.join("\n")));
    }
    response
        .data
        .ok_or_else(|| unavailable("GitHub returned no data."))
}

#[derive(Deserialize)]
pub(super) struct Page<T> {
    pub nodes: Vec<T>,
    #[serde(rename = "pageInfo")]
    page_info: PageInfo,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize)]
struct NodeData<T> {
    node: T,
}

#[derive(Deserialize)]
struct Continuation<T> {
    page: Page<T>,
}

/// The initial repository query and its continuations select the same node fields.
pub(super) struct Connection<'a> {
    parent_type: &'static str,
    name: &'static str,
    first: u8,
    fields: &'a str,
}

impl<'a> Connection<'a> {
    pub const fn new(
        parent_type: &'static str,
        name: &'static str,
        first: u8,
        fields: &'a str,
    ) -> Self {
        Self {
            parent_type,
            name,
            first,
            fields,
        }
    }

    fn selection(&self, after: &str) -> String {
        let Self {
            name,
            first,
            fields,
            ..
        } = self;
        format!(
            "{name}(first: {first}{after}) {{ nodes {{ {fields} }} pageInfo {{ hasNextPage endCursor }} }}"
        )
    }

    pub fn complete<T: DeserializeOwned>(&self, id: &str, page: &mut Page<T>) -> Result<()> {
        let mut seen = HashSet::new();
        while page.page_info.has_next_page {
            let cursor = page
                .page_info
                .end_cursor
                .take()
                .filter(|c| !c.is_empty() && !seen.contains(c))
                .ok_or_else(|| {
                    unavailable(format!(
                        "Missing or repeated cursor for {} on {id}.",
                        self.name
                    ))
                })?;
            let document = format!(
                "query ImportPage($id: ID!, $cursor: String!) {{
                node(id: $id) {{ ... on {} {{ page: {} }} }}
            }}",
                self.parent_type,
                self.selection(", after: $cursor")
            );
            let next: NodeData<Continuation<T>> =
                query(&document, &[("id", id), ("cursor", &cursor)])?;
            seen.insert(cursor);
            page.nodes.extend(next.node.page.nodes);
            page.page_info = next.node.page.page_info;
        }
        Ok(())
    }
}

/// The first page of the connection, as selected inside its parent.
impl fmt::Display for Connection<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.selection(""))
    }
}
