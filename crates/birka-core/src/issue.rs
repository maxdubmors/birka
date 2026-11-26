use rusqlite::{Connection, OptionalExtension, Row, ToSql, params};
use serde::Serialize;
use uuid::Uuid;

use crate::{Error, ErrorCode, Result};

pub(crate) const PROJECT_ISSUES: &str =
    "SELECT id, number, title, body, author, created_at FROM issues WHERE project_id = ?1";

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct IssueRef {
    pub id: Uuid,
    pub number: i64,
}

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct Blocker {
    #[serde(flatten)]
    pub issue: IssueRef,
    pub state: String,
}

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct ChildIssue {
    #[serde(flatten)]
    pub issue: IssueRef,
    pub title: String,
    pub state: String,
    pub assignee: Option<String>,
    pub open_blockers: u64,
}

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct Comment {
    pub author: String,
    pub at: String,
    pub body: String,
}

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct ExternalRef {
    pub system: String,
    pub key: String,
    pub url: Option<String>,
}

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct Issue {
    pub id: Uuid,
    pub number: i64,
    pub title: String,
    pub body: String,
    pub author: String,
    pub created_at: String,
    pub updated_at: String,
    pub state: &'static str,
    pub revision: u64,
    pub close_reason: Option<String>,
    pub closed_at: Option<String>,
    pub assignee: Option<String>,
    pub claimed_at: Option<String>,
    pub labels: Vec<String>,
    pub parent: Option<IssueRef>,
    pub position: Option<i64>,
    pub blocked_by: Vec<Blocker>,
    pub open_blockers: u64,
    pub external_refs: Vec<ExternalRef>,
    pub comments: Vec<Comment>,
    pub children: Vec<ChildIssue>,
}

impl Issue {
    pub(crate) fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let created_at: String = row.get("created_at")?;
        Ok(Self {
            id: row.get("id")?,
            number: row.get("number")?,
            title: row.get("title")?,
            body: row.get("body")?,
            author: row.get("author")?,
            updated_at: created_at.clone(),
            created_at,
            state: "open",
            revision: 1,
            close_reason: None,
            closed_at: None,
            assignee: None,
            claimed_at: None,
            labels: vec![],
            parent: None,
            position: None,
            blocked_by: vec![],
            open_blockers: 0,
            external_refs: vec![],
            comments: vec![],
            children: vec![],
        })
    }
}

pub(crate) enum IssueKey {
    Id(Uuid),
    Number(i64),
}

impl IssueKey {
    pub(crate) fn parse(reference: &str) -> Result<(Option<&str>, Self)> {
        if reference.len() == 36
            && let Ok(id) = Uuid::parse_str(reference)
        {
            return Ok((None, Self::Id(id)));
        }
        let (project, digits) = match reference.split_once('#') {
            None => (None, reference),
            Some(("", number)) => (None, number),
            Some((name, number)) => (Some(name), number),
        };
        if digits.bytes().all(|b| b.is_ascii_digit())
            && let Ok(number @ 1..) = digits.parse::<i64>()
        {
            return Ok((project, Self::Number(number)));
        }
        Err(Error::new(
            ErrorCode::Usage,
            "Use an Issue number, #number, Project#number or full UUID.",
        ))
    }

    pub(crate) fn lookup(&self, conn: &Connection, project: Uuid) -> Result<Issue> {
        let (column, value): (_, &dyn ToSql) = match self {
            Self::Id(id) => ("id", id),
            Self::Number(number) => ("number", number),
        };
        let sql = format!("{PROJECT_ISSUES} AND {column} = ?2");
        conn.query_row(&sql, params![project, value], Issue::from_row)
            .optional()?
            .ok_or_else(|| Error::new(ErrorCode::NotFound, "Issue not found."))
    }
}
