/// Reads a test knob, an environment variable named `BIRKA_TEST_*`. Only a
/// test build of the CLI arms `fail` through its dev-dependency, so in any
/// other build, even a release with `--all-features`, the read and the name
/// compile out. `cargo xtask release-knobs` checks that no name survives.
#[cfg(feature = "testing")]
macro_rules! test_knob {
    ($name:literal) => {
        if const { ::fail::has_failpoints() } {
            ::std::env::var_os($name)
        } else {
            None
        }
    };
}

#[cfg(not(feature = "testing"))]
macro_rules! test_knob {
    ($name:literal) => {
        None::<::std::ffi::OsString>
    };
}

mod actor;
mod binding;
mod commands;
pub mod config;
mod context;
mod error;
mod event;
mod filesystem;
mod history;
mod import;
mod issue;
mod label;
mod project;
mod sql;
#[cfg(test)]
mod state_machine;
mod store;
pub mod web;

pub use actor::{ActorCandidate, ActorName, ActorResolution};
pub use binding::Binding;
pub use commands::LabelEdit;
pub use context::data_dir;
pub use error::{Error, ErrorCode, Result};
pub use event::{CloseReason, ExternalRef, Label, LabelChanges};
pub use history::{HistoryEvent, HistoryKind, HistoryQuery};
pub use import::{ImportInput, ImportPlan};
pub use issue::{
    AssigneeChange, AssigneeFilter, Blocker, ChildIssue, ClaimTarget, Comment, Issue, IssueChange,
    IssueEdit, IssueFields, IssueRef, IssueSelector, IssueTarget, LabelFilter, ListFilters,
    ListQuery, ListState, ListedIssue, MoveTo, ParentChange, RelationEdit,
};
pub use project::{CurrentProject, Project, ProjectOverride, ProjectSource, ProjectWithBindings};
pub use rusqlite::version as sqlite_version;
pub use store::{Store, StoreInfo};
