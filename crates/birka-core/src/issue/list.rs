use std::{collections::BTreeSet, path::Path, str::FromStr};

use rusqlite::{Connection, TransactionBehavior, params_from_iter, types::Value};
use serde::Serialize;
use unicase::UniCase;
use uuid::Uuid;

use super::{
    Comment, ExternalRef, IssueFields, IssueSelector, PROJECT_ISSUES, comments,
    relations::related_id,
};
use crate::{
    ProjectOverride, Result, Store,
    label::{name_key, resolve_names},
    project::resolve_project,
};

#[cfg(test)]
mod tests;

/// Which Issues `list` includes by their open or closed state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListState {
    #[default]
    Open,
    Closed,
    All,
}

impl ListState {
    pub const VALUES: [Self; 3] = [Self::Open, Self::Closed, Self::All];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
            Self::All => "all",
        }
    }

    const fn condition(self) -> &'static str {
        match self {
            Self::Open => " AND i.close_reason IS NULL",
            Self::Closed => " AND i.close_reason IS NOT NULL",
            Self::All => "",
        }
    }
}

impl FromStr for ListState {
    type Err = &'static str;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        Self::VALUES
            .into_iter()
            .find(|state| state.name() == value)
            .ok_or("Unknown Issue state filter")
    }
}

#[derive(Debug)]
pub enum LabelFilter {
    AllOf(Vec<String>),
    Unlabeled,
}

impl Default for LabelFilter {
    fn default() -> Self {
        Self::AllOf(Vec::new())
    }
}

#[derive(Debug, Default)]
pub enum AssigneeFilter {
    #[default]
    Any,
    Unassigned,
    Actor(String),
}

/// The same Issue predicates drive CLI lists and the grouped web views.
#[derive(Debug, Default)]
pub struct ListFilters {
    pub state: ListState,
    pub labels: LabelFilter,
    pub assignee: AssigneeFilter,
    pub search: Option<String>,
}

#[derive(Debug, Default)]
pub struct ListQuery {
    pub filters: ListFilters,
    pub parent: Option<IssueSelector>,
    /// Whether at least one blocker is open. None includes both cases.
    pub blocked: Option<bool>,
    /// Match (system, key) regardless of the stored URL.
    pub external_ref: Option<ExternalRef>,
    pub limit: Option<usize>,
    pub comments: bool,
}

#[derive(Debug, PartialEq, Serialize, schemars::JsonSchema)]
pub struct ListedIssue {
    #[serde(flatten)]
    pub fields: IssueFields,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<Comment>")]
    pub comments: Option<Vec<Comment>>,
}

impl Store {
    /// Lists matching Issues in the selected Project.
    ///
    /// # Errors
    /// Returns an error for an unknown Project or Label, an invalid parent reference or a Store failure.
    pub fn list(
        &self,
        cwd: &Path,
        project: Option<&str>,
        query: &ListQuery,
    ) -> Result<Vec<ListedIssue>> {
        let tx = self.transaction(TransactionBehavior::Deferred)?;
        let project = self.selected_project(&tx, cwd, project)?;
        query.select(&tx, project)
    }

    pub(super) fn selected_project(
        &self,
        conn: &Connection,
        cwd: &Path,
        project: Option<&str>,
    ) -> Result<Uuid> {
        let selected = ProjectOverride::select(project, None);
        Ok(resolve_project(conn, cwd, selected, &self.root_rules)?
            .project
            .id)
    }
}

impl ListFilters {
    /// Appends ` AND …` predicates on the Issue aliased as `i`, binding their values after `values`.
    pub(crate) fn conditions(&self, values: &mut Vec<Value>) -> String {
        let mut bind = |value| super::bind(values, value);
        let mut filters = vec![self.state.condition().to_owned()];
        match &self.labels {
            LabelFilter::Unlabeled => filters
                .push(" AND NOT EXISTS (SELECT 1 FROM issue_labels WHERE issue_id = i.id)".into()),
            // An empty intersection keeps every Issue. The guard only skips the subquery.
            LabelFilter::AllOf(names) if !names.is_empty() => {
                let keys: BTreeSet<_> = names.iter().map(|name| name_key(name)).collect();
                let slots: Vec<_> = keys.into_iter().map(|key| bind(key.into())).collect();
                // Counting per Issue uses the primary key and needs no Project slot from the caller.
                filters.push(format!(
                    " AND (SELECT count(*) FROM issue_labels
                     WHERE issue_id = i.id AND name_key IN ({})) = {}",
                    slots.join(", "),
                    slots.len(),
                ));
            }
            LabelFilter::AllOf(_) => {}
        }
        match &self.assignee {
            AssigneeFilter::Any => {}
            AssigneeFilter::Unassigned => filters.push(" AND i.assignee IS NULL".into()),
            AssigneeFilter::Actor(actor) => {
                filters.push(format!(" AND i.assignee = {}", bind(actor.clone().into())));
            }
        }
        if let Some(search) = &self.search {
            let needle = bind(UniCase::new(search).to_folded_case().into());
            filters.push(format!(
                " AND (instr(birka_casefold(i.title), {needle}) > 0
                 OR instr(birka_casefold(i.body), {needle}) > 0)"
            ));
        }
        filters.concat()
    }
}

impl ListQuery {
    /// Selects the Frontier of `map`: its open, unassigned children without
    /// open blockers, in position order.
    #[must_use]
    pub fn frontier(map: IssueSelector) -> Self {
        Self {
            filters: ListFilters {
                assignee: AssigneeFilter::Unassigned,
                ..ListFilters::default()
            },
            parent: Some(map),
            blocked: Some(false),
            ..Self::default()
        }
    }

    /// Runs the query inside the caller's transaction, so a writer can act on the snapshot it read.
    pub(super) fn select(&self, tx: &Connection, project: Uuid) -> Result<Vec<ListedIssue>> {
        if let LabelFilter::AllOf(names) = &self.filters.labels {
            // CLI typos get suggestions. A bookmarked web filter can outlive its Label.
            resolve_names(tx, project, names)?;
        }
        let mut values = vec![Value::from(project)];
        let mut filters = vec![self.filters.conditions(&mut values)];
        let mut bind = |value| super::bind(&mut values, value);
        if let Some(blocked) = self.blocked {
            filters.push(format!(
                " AND {}EXISTS (SELECT 1 FROM blocker_states b WHERE b.issue_id = i.id AND b.is_open)",
                if blocked { "" } else { "NOT " },
            ));
        }
        if let Some(reference) = &self.external_ref {
            let (system, key) = reference.identity();
            let system = bind(system.to_owned().into());
            let key = bind(key.to_owned().into());
            filters.push(format!(" AND i.id IN (SELECT issue_id FROM external_refs WHERE system = {system} AND key = {key})"));
        }
        let order = match &self.parent {
            Some(parent) => {
                let parent = bind(related_id(tx, project, parent)?.into());
                filters.push(format!(" AND i.parent_id = {parent}"));
                "i.position"
            }
            None => "i.number",
        };
        let sql = format!("{PROJECT_ISSUES}{} ORDER BY {order}", filters.concat());
        let mut select = tx.prepare(&sql)?;
        Ok(select
            .query_map(params_from_iter(values), |row| {
                let fields = IssueFields::from_row(row)?.with_blockers(tx)?;
                Ok(ListedIssue {
                    comments: self.comments.then(|| comments(tx, fields.id)).transpose()?,
                    fields,
                })
            })?
            .take(self.limit.unwrap_or(usize::MAX))
            .collect::<rusqlite::Result<_>>()?)
    }
}
