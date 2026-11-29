//! Tests replay these queries from `tests/fixtures/github`: see the GitHub import section
//! of `docs/agents/testing.md` before changing a selection.

use std::{collections::BTreeMap, path::Path};

use birka_core::{CloseReason, Error, ErrorCode, ExternalRef, Label, Result};
use serde::Deserialize;
use serde_json::{Value, json};

mod duplicate;
mod graphql;

use duplicate::Duplicate;
use graphql::{Connection, Page, query, unavailable};

const REPO_LABELS: Connection =
    Connection::new("Repository", "labels", 100, "name color description");
const LABELS: Connection = Connection::new("Issue", "labels", 100, "name");
const COMMENTS: Connection =
    Connection::new("Issue", "comments", 100, "author { login } createdAt body");
const RELATED_FIELDS: &str = "number url repository { nameWithOwner }";
const CHILDREN: Connection = Connection::new("Issue", "subIssues", 100, RELATED_FIELDS);
const BLOCKERS: Connection = Connection::new("Issue", "blockedBy", 100, RELATED_FIELDS);

#[derive(Deserialize)]
struct RepositoryData {
    repository: Repository,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Repository {
    id: String,
    name_with_owner: String,
    labels: Page<Label>,
    issues: Page<Issue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Issue {
    id: String,
    number: i64,
    url: String,
    title: String,
    body: String,
    state: State,
    state_reason: Option<StateReason>,
    created_at: String,
    closed_at: Option<String>,
    author: Option<Author>,
    labels: Page<LabelName>,
    comments: Page<Comment>,
    sub_issues: Page<RelatedIssue>,
    blocked_by: Page<RelatedIssue>,
    #[serde(flatten)]
    duplicate: Duplicate,
}

#[derive(Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum State {
    Open,
    Closed,
}

#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum StateReason {
    Completed,
    NotPlanned,
    Duplicate,
    Reopened,
}

#[derive(Deserialize)]
struct Author {
    login: String,
}

fn actor(author: Option<&Author>) -> String {
    format!("github:{}", author.map_or("ghost", |a| a.login.as_str()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Comment {
    author: Option<Author>,
    created_at: String,
    body: String,
}

#[derive(Deserialize)]
struct LabelName {
    name: String,
}

#[derive(Deserialize)]
struct RelatedIssue {
    number: i64,
    url: String,
    repository: RepositoryName,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RepositoryName {
    name_with_owner: String,
}

fn issue_key(repo: &str, number: i64) -> String {
    format!("{repo}#{number}")
}

fn external_ref(repo: &str, number: i64, url: String) -> ExternalRef {
    ExternalRef {
        system: "github".into(),
        key: issue_key(repo, number),
        url: Some(url),
    }
}

impl RelatedIssue {
    fn local_to(&self, repo: &str) -> bool {
        self.repository.name_with_owner.eq_ignore_ascii_case(repo)
    }

    fn external_ref(self) -> ExternalRef {
        external_ref(&self.repository.name_with_owner, self.number, self.url)
    }
}

impl Issue {
    fn fetch_details(&mut self) -> Result<()> {
        LABELS.complete(&self.id, &mut self.labels)?;
        COMMENTS.complete(&self.id, &mut self.comments)?;
        CHILDREN.complete(&self.id, &mut self.sub_issues)?;
        BLOCKERS.complete(&self.id, &mut self.blocked_by)
    }

    fn close_reason(&self) -> Option<CloseReason> {
        match (&self.state, &self.state_reason) {
            (State::Open, _) => None,
            (State::Closed, Some(StateReason::NotPlanned | StateReason::Duplicate)) => {
                Some(CloseReason::NotPlanned)
            }
            // The snapshot requires a reason for every closure.
            (State::Closed, _) => Some(CloseReason::Completed),
        }
    }

    fn into_snapshot(mut self, repo: &str, parent: Option<(String, usize)>) -> Result<Value> {
        let reason = self.close_reason();
        if matches!(
            (&self.state, &self.state_reason),
            (State::Closed, Some(StateReason::Duplicate))
        ) {
            let note = self
                .duplicate
                .into_comment(self.number, self.closed_at.as_deref())?;
            self.comments.nodes.push(note);
        }
        let (parent, position) = parent.unzip();
        let source = external_ref(repo, self.number, self.url);
        let key = source.key.clone();
        let (local_blockers, external_blockers): (Vec<_>, Vec<_>) = self
            .blocked_by
            .nodes
            .into_iter()
            .partition(|blocker| blocker.local_to(repo));
        let external_children = self
            .sub_issues
            .nodes
            .into_iter()
            .filter(|child| !child.local_to(repo));
        let refs: Vec<_> = std::iter::once(source)
            .chain(
                external_children
                    .chain(external_blockers)
                    .map(RelatedIssue::external_ref),
            )
            .collect();
        let blocked_by: Vec<_> = local_blockers
            .iter()
            .map(|blocker| issue_key(repo, blocker.number))
            .collect();
        let comments: Vec<_> = self
            .comments
            .nodes
            .into_iter()
            .map(
                |c| json!({"author": actor(c.author.as_ref()), "at": c.created_at, "body": c.body}),
            )
            .collect();
        let labels: Vec<_> = self.labels.nodes.into_iter().map(|l| l.name).collect();
        Ok(json!({
            "ref": key, "number": self.number, "title": self.title, "body": self.body,
            "author": actor(self.author.as_ref()), "created_at": self.created_at,
            "closed_at": self.closed_at, "state": if reason.is_some() { "closed" } else { "open" },
            "reason": reason, "comments": comments, "labels": labels,
            "parent": parent, "position": position, "blocked_by": blocked_by, "refs": refs,
        }))
    }
}

impl Repository {
    fn fetch(owner: &str, repo: &str) -> Result<Self> {
        let fields = format!(
            "id number url title body state stateReason createdAt closedAt author {{ login }}
            {LABELS} {COMMENTS} {CHILDREN} {BLOCKERS} {}",
            duplicate::FIELDS
        );
        let issues = Connection::new("Repository", "issues", 25, &fields);
        let document = format!(
            "query ImportRepository($owner: String!, $repo: String!) {{
            repository(owner: $owner, name: $repo) {{ id nameWithOwner {REPO_LABELS} {issues} }}
        }}"
        );
        let RepositoryData { mut repository } =
            query(&document, &[("owner", owner), ("repo", repo)])?;
        REPO_LABELS.complete(&repository.id, &mut repository.labels)?;
        issues.complete(&repository.id, &mut repository.issues)?;
        for issue in &mut repository.issues.nodes {
            issue.fetch_details()?;
        }
        Ok(repository)
    }

    fn snapshot(self) -> Result<Vec<u8>> {
        let repo = &self.name_with_owner;
        let mut parents = BTreeMap::new();
        for issue in &self.issues.nodes {
            // Only local children occupy positions in the imported tree.
            for (i, child) in issue
                .sub_issues
                .nodes
                .iter()
                .filter(|c| c.local_to(repo))
                .enumerate()
            {
                if parents
                    .insert(child.number, (issue_key(repo, issue.number), i + 1))
                    .is_some()
                {
                    return Err(unavailable(format!(
                        "GitHub listed child #{} more than once.",
                        child.number
                    )));
                }
            }
        }
        let issues = self
            .issues
            .nodes
            .into_iter()
            .map(|issue| {
                let parent = parents.remove(&issue.number);
                issue.into_snapshot(repo, parent)
            })
            .collect::<Result<Vec<_>>>()?;
        if let Some(number) = parents.keys().next() {
            return Err(unavailable(format!(
                "GitHub did not return local child #{number}."
            )));
        }
        Ok(serde_json::to_vec(&json!({
            "version": 1, "source": "github", "labels": self.labels.nodes, "issues": issues,
        }))?)
    }
}

pub(super) fn snapshot(path: &Path) -> Result<Vec<u8>> {
    let (owner, repo) = path
        .to_str()
        .and_then(|s| s.split_once('/'))
        .filter(|(owner, repo)| !owner.is_empty() && !repo.is_empty() && !repo.contains('/'))
        .ok_or_else(|| {
            Error::new(ErrorCode::Usage, "Expected a GitHub repository name.")
                .with_hint("Use birka import --from github OWNER/REPO.")
        })?;
    Repository::fetch(owner, repo)?.snapshot()
}
