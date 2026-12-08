use std::{
    fmt::Write as _,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

use birka_core::{
    ActorResolution, AssigneeFilter, Binding, CloseReason, CurrentProject, Error, ErrorCode,
    ExternalRef, HistoryEvent, HistoryQuery, ImportPlan, Issue, IssueSelector, Label, LabelFilter,
    ListFilters, ListQuery, ListState, ListedIssue, Project, ProjectWithBindings, StoreInfo,
};
use clap::{
    Args, Parser, Subcommand,
    builder::{NonEmptyStringValueParser, PossibleValuesParser, TypedValueParser},
};
use serde::Serialize;

#[derive(Parser)]
#[command(version, about = "Local Issue tracker", color = clap::ColorChoice::Never)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,
    #[command(subcommand)]
    pub command: Invocation,
}

#[derive(Args)]
pub struct GlobalArgs {
    /// Write machine-readable JSON.
    #[arg(long, global = true)]
    pub json: bool,
    /// Select a Project by name.
    #[arg(long, global = true)]
    pub project: Option<String>,
    /// Record changes as this Actor.
    #[arg(long, global = true, value_parser = NonEmptyStringValueParser::new())]
    pub actor: Option<String>,
}

#[derive(Subcommand)]
pub enum Invocation {
    /// Show configuration files, effective values and diagnostics.
    Config,
    /// Print issue tracker instructions for agents.
    Adapter {
        /// Print the conditional instruction for a global CLAUDE.md or AGENTS.md.
        #[arg(long)]
        pointer: bool,
    },
    #[command(flatten)]
    Command(Box<Command>),
}

#[derive(Args)]
pub struct WhoamiArgs {
    /// Pin the current Actor's Display name. An empty name clears it.
    #[arg(long, conflicts_with = "clear_display_name")]
    pub display_name: Option<String>,
    /// Clear the Display name and allow future harness snapshots.
    #[arg(long)]
    pub clear_display_name: bool,
}

#[derive(Subcommand)]
pub enum Command {
    // Only installed Plugins are commands. The dispatcher supplies the executable.
    #[command(skip)]
    Plugin(std::process::Command),
    /// Serve the read-only web UI on loopback.
    Serve {
        /// Override [serve] port. Zero selects a free port.
        #[arg(long)]
        port: Option<u16>,
    },
    /// Show the current Actor, its source and other candidates.
    Whoami(WhoamiArgs),
    /// Show birka and SQLite versions and how to update.
    Version,
    /// Create a Project and bind it to this directory.
    Init { name: Option<String> },
    /// Manage Projects and their directory bindings.
    #[command(subcommand)]
    Project(ProjectCommand),
    /// Manage the selected Project's Labels.
    #[command(subcommand)]
    Label(LabelCommand),
    /// Create an Issue in the selected Project.
    Create(CreateArgs),
    #[command(flatten)]
    Change(ChangeCommand),
    /// Read an Issue by number, Project-qualified number or full UUID.
    View { reference: String },
    /// List matching Issues in the selected Project.
    List(ListArgs),
    /// List the map's open, unassigned children without open blockers, in position order.
    Frontier { map: IssueSelector },
    /// Show an Issue's history or read the event feed after a cursor.
    History(HistoryArgs),
    /// Import a JSON snapshot, a local .scratch directory or GitHub Issues into the selected Project.
    Import(ImportArgs),
    /// Inspect and maintain the Store.
    #[command(subcommand)]
    Store(StoreCommand),
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum ImportSource {
    Github,
    Scratch,
}

#[derive(Args)]
pub struct ImportArgs {
    /// Convert this source to a version 1 snapshot before importing.
    #[arg(long, value_enum)]
    pub from: Option<ImportSource>,
    /// Show what would be imported.
    #[arg(long)]
    pub dry_run: bool,
    /// Snapshot path, - for standard input, the directory for --from scratch, or OWNER/REPO for --from github.
    pub input: PathBuf,
}

#[derive(Args)]
pub struct CreateArgs {
    #[arg(long)]
    pub title: String,
    /// Attach a Project Label (repeatable).
    #[arg(long = "label", value_name = "NAME")]
    pub labels: Vec<String>,
    /// Attach an external reference (repeatable).
    #[arg(
        long = "ref",
        value_name = "SYSTEM:KEY[=URL]",
        allow_hyphen_values = true
    )]
    pub refs: Vec<ExternalRef>,
    #[command(flatten)]
    pub body: BodyArgs,
    /// Append the new Issue to this parent's children.
    #[arg(long)]
    pub parent: Option<String>,
    /// An Issue that blocks the new Issue (repeat for multiple blockers).
    #[arg(long)]
    pub blocked_by: Vec<String>,
}

#[derive(Args)]
pub struct ListArgs {
    /// Include Issues in this state.
    #[arg(
        long,
        value_name = "STATE",
        default_value = ListState::Open.name(),
        value_parser = PossibleValuesParser::new(ListState::VALUES.map(ListState::name))
            .try_map(|name| name.parse::<ListState>())
    )]
    state: ListState,
    /// Require this Label (repeat to require all named Labels).
    #[arg(long = "label", value_name = "NAME", conflicts_with = "no_label")]
    labels: Vec<String>,
    /// Include only Issues without Labels.
    #[arg(long)]
    no_label: bool,
    /// List this parent's direct children in position order.
    #[arg(long, value_name = "N")]
    parent: Option<IssueSelector>,
    /// Include only Issues assigned to this Actor.
    #[arg(long, value_name = "ACTOR", conflicts_with = "no_assignee")]
    assignee: Option<String>,
    /// Include only Issues without an assignee.
    #[arg(long)]
    no_assignee: bool,
    /// Include only Issues with an open blocker.
    #[arg(long, conflicts_with = "unblocked")]
    blocked: bool,
    /// Include only Issues with no open blockers.
    #[arg(long)]
    unblocked: bool,
    /// Match a literal substring in the title or body, ignoring case.
    #[arg(long, value_name = "TEXT")]
    search: Option<String>,
    /// Match an external reference by its exact system and key.
    #[arg(long = "ref", value_name = "SYSTEM:KEY", allow_hyphen_values = true, value_parser = parse_ref_filter)]
    external_ref: Option<ExternalRef>,
    /// Return at most N matching Issues (default: unlimited).
    #[arg(long, value_name = "N")]
    limit: Option<usize>,
    /// Include each Issue's comments.
    #[arg(long)]
    comments: bool,
}

fn parse_ref_filter(value: &str) -> birka_core::Result<ExternalRef> {
    let reference: ExternalRef = value.parse()?;
    if reference.url.is_some() {
        return Err(Error::new(
            ErrorCode::Usage,
            "The external reference filter takes a system and key.",
        )
        .with_hint("Pass SYSTEM:KEY without a URL to list --ref."));
    }
    Ok(reference)
}

impl From<ListArgs> for ListQuery {
    fn from(args: ListArgs) -> Self {
        Self {
            filters: ListFilters {
                state: args.state,
                labels: if args.no_label {
                    LabelFilter::Unlabeled
                } else {
                    LabelFilter::AllOf(args.labels)
                },
                assignee: if args.no_assignee {
                    AssigneeFilter::Unassigned
                } else {
                    args.assignee
                        .map_or(AssigneeFilter::Any, AssigneeFilter::Actor)
                },
                search: args.search,
            },
            parent: args.parent,
            blocked: (args.blocked || args.unblocked).then_some(args.blocked),
            external_ref: args.external_ref,
            limit: args.limit,
            comments: args.comments,
        }
    }
}

#[derive(Args)]
pub struct HistoryArgs {
    #[arg(required_unless_present = "since", conflicts_with = "since")]
    reference: Option<String>,
    /// With --json, return events after this Store sequence number (0 reads from the start).
    #[arg(long, value_name = "SEQ", value_parser = clap::value_parser!(i64).range(0..))]
    since: Option<i64>,
    /// Include every Project in the feed.
    // `requires` alone lets `history 1 --all-projects` through.
    #[arg(long, requires = "since", conflicts_with = "reference")]
    all_projects: bool,
}

impl HistoryArgs {
    /// # Errors
    /// Returns a usage error for a feed without JSON output.
    pub fn query(&self, json: bool) -> birka_core::Result<HistoryQuery<'_>> {
        if let Some(reference) = &self.reference {
            return Ok(HistoryQuery::Issue(reference));
        }
        // Without a reference clap requires the cursor, but it checks
        // subcommand requirements before propagating global flags like --json.
        let (Some(seq), true) = (self.since, json) else {
            return Err(
                Error::new(ErrorCode::Usage, "The event feed requires JSON output.")
                    .with_hint("Pass --json with birka history --since <seq>."),
            );
        };
        Ok(if self.all_projects {
            HistoryQuery::StoreSince(seq)
        } else {
            HistoryQuery::ProjectSince(seq)
        })
    }
}

#[derive(Subcommand)]
pub enum ChangeCommand {
    /// Claim an open, unassigned Issue for the current Actor.
    Claim {
        #[arg(
            required_unless_present = "next",
            conflicts_with = "next",
            value_name = "ISSUE"
        )]
        reference: Option<String>,
        /// Take the first Issue in this map's Frontier.
        #[arg(long, value_name = "MAP")]
        next: Option<IssueSelector>,
    },
    /// Change an Issue's content, assignee, Labels or relations.
    #[command(group(clap::ArgGroup::new("changes").required(true).multiple(true).args([
        "title", "body", "body_file", "editor", "assignee", "no_assignee", "add_label",
        "remove_label", "add_ref", "remove_ref", "parent", "no_parent", "add_blocked_by",
        "remove_blocked_by",
    ])))]
    Edit {
        reference: String,
        #[arg(long)]
        title: Option<String>,
        /// Assign this Issue to the named Actor.
        #[arg(long, value_name = "ACTOR", conflicts_with = "no_assignee", value_parser = NonEmptyStringValueParser::new())]
        assignee: Option<String>,
        /// Release the current assignment.
        #[arg(long)]
        no_assignee: bool,
        // Keep Edit's optional body inputs off the enum's stack frame (clippy::large_enum_variant).
        #[command(flatten)]
        body: Box<BodyArgs>,
        /// Attach a Project Label (repeatable).
        #[arg(long, value_name = "NAME")]
        add_label: Vec<String>,
        /// Detach a Project Label (repeatable).
        #[arg(long, value_name = "NAME")]
        remove_label: Vec<String>,
        /// Attach an external reference (repeatable).
        #[arg(long, value_name = "SYSTEM:KEY[=URL]", allow_hyphen_values = true)]
        add_ref: Vec<ExternalRef>,
        /// Detach an external reference by system and key (repeatable).
        #[arg(long, value_name = "SYSTEM:KEY[=URL]", allow_hyphen_values = true)]
        remove_ref: Vec<ExternalRef>,
        /// Apply the edit only at this content revision.
        #[arg(long)]
        if_revision: Option<u64>,
        /// Append this Issue to another parent's children.
        #[arg(long, conflicts_with = "no_parent")]
        parent: Option<String>,
        /// Detach this Issue from its parent.
        #[arg(long)]
        no_parent: bool,
        /// Add a blocker (repeat for multiple blockers).
        #[arg(long)]
        add_blocked_by: Vec<String>,
        /// Remove a blocker (repeat for multiple blockers).
        #[arg(long)]
        remove_blocked_by: Vec<String>,
    },
    /// Reorder a child among its siblings.
    Move {
        reference: String,
        #[command(flatten)]
        to: MoveArgs,
    },
    /// Close an Issue, optionally recording an explanation.
    Close {
        reference: String,
        #[arg(
            long,
            default_value = "completed",
            value_name = "completed|not_planned"
        )]
        reason: CloseReason,
        #[arg(long)]
        comment: Option<String>,
    },
    /// Reopen a closed Issue, optionally recording an explanation.
    Reopen {
        reference: String,
        #[arg(long)]
        comment: Option<String>,
    },
    /// Add a Markdown comment to an Issue.
    Comment {
        #[arg(requires = "BodyArgs")]
        reference: String,
        #[command(flatten)]
        body: BodyArgs,
    },
}

#[derive(Args)]
#[group(required = true, multiple = false)]
pub struct MoveArgs {
    #[arg(long, value_name = "SIBLING")]
    before: Option<String>,
    #[arg(long, value_name = "SIBLING")]
    after: Option<String>,
    #[arg(long)]
    first: bool,
    #[arg(long)]
    last: bool,
}

impl From<MoveArgs> for birka_core::MoveTo {
    fn from(args: MoveArgs) -> Self {
        if let Some(reference) = args.before {
            Self::Before(reference)
        } else if let Some(reference) = args.after {
            Self::After(reference)
        } else if args.first {
            Self::First
        } else {
            Self::Last
        }
    }
}

#[derive(Args)]
#[group(multiple = false)]
pub struct BodyArgs {
    /// Use this Markdown text.
    #[arg(long)]
    pub body: Option<String>,
    /// Read Markdown from a file or from piped standard input (-).
    #[arg(long)]
    pub body_file: Option<PathBuf>,
    /// Open $EDITOR to compose the Markdown body.
    #[arg(short = 'e', long)]
    pub editor: bool,
}

#[derive(Subcommand)]
pub enum StoreCommand {
    /// Show the database path, schema version and size.
    Info,
    /// Rebuild the projection from the event log.
    Rebuild,
}

#[derive(Subcommand)]
pub enum LabelCommand {
    /// List the Project's Labels.
    List,
    /// Add a Label to the Project's vocabulary.
    Create {
        name: String,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        description: Option<String>,
    },
    /// Rename a Label or change its metadata.
    Edit {
        label: String,
        #[arg(long, required_unless_present_any = ["color", "description"])]
        name: Option<String>,
        /// Set the color; an empty value clears it.
        #[arg(long)]
        color: Option<String>,
        /// Set the description; an empty value clears it.
        #[arg(long)]
        description: Option<String>,
    },
    /// Remove a Label from the Project and all its Issues.
    Delete {
        name: String,
        /// Confirm deletion.
        #[arg(long, required = true)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum ProjectCommand {
    /// List Projects and their bindings.
    List {
        /// Include archived Projects.
        #[arg(long)]
        all: bool,
    },
    /// Bind a directory (default: current directory) to an existing Project.
    Bind { name: String, path: Option<PathBuf> },
    /// Remove the exact binding at a directory (default: current directory).
    /// For a moved checkout, pass its former path or its binding from project list.
    Unbind { path: Option<PathBuf> },
    /// Rename a Project, keeping its Issues and bindings.
    Rename { old: String, new: String },
    /// Make a Project read-only and hide it from Project lists.
    Archive { name: String },
    /// Restore a Project from the archive and allow writes again.
    Unarchive { name: String },
    /// Explain which Project is selected here.
    Current,
}

#[derive(Serialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum Response {
    Serving {
        url: String,
    },
    Config(Box<birka_core::config::Config>),
    Whoami(ActorResolution),
    Adapter {
        adapter: &'static str,
    },
    Version {
        birka_version: &'static str,
        sqlite_version: &'static str,
        update_hint: &'static str,
    },
    Project(Project),
    Projects(Vec<ProjectWithBindings>),
    Label(Label),
    Labels(Vec<Label>),
    DeletedLabel {
        deleted: String,
    },
    Current(CurrentProject),
    Unbound(Binding),
    Issue(Box<Issue>),
    Issues(Vec<ListedIssue>),
    History(Vec<HistoryEvent>),
    Import(ImportPlan),
    StoreInfo(StoreInfo),
    Rebuilt {
        events_replayed: u64,
    },
}
#[derive(Serialize, schemars::JsonSchema)]
pub struct ErrorResponse<'a> {
    pub error: &'a Error,
}

/// Prepares stored text for a human reader. Printable text stays as is, and
/// other control characters and bytes outside UTF-8 are escaped, so the text
/// cannot drive the terminal. Multiline text also keeps tabs and line breaks,
/// including CRLF. JSON output keeps the exact text instead.
#[must_use]
pub fn terminal_text(bytes: &[u8], multiline: bool) -> String {
    let mut text = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        let mut chars = chunk.valid().chars().peekable();
        while let Some(c) = chars.next() {
            let layout = matches!(c, '\n' | '\t') || c == '\r' && chars.peek() == Some(&'\n');
            if !c.is_control() || multiline && layout {
                text.push(c);
            } else {
                text.extend(c.escape_default());
            }
        }
        for byte in chunk.invalid() {
            let _ = write!(text, "\\x{byte:02x}");
        }
    }
    text
}

pub fn report(error: &Error, json: bool) -> ExitCode {
    let mut err = io::stderr().lock();
    if json {
        let _ = writeln!(err, "{}", serde_json::json!(ErrorResponse { error }));
    } else {
        // A message may quote a name from the command line or BIRKA_PROJECT.
        let _ = writeln!(err, "{}", terminal_text(error.message.as_bytes(), false));
        // The library's own words still help a human to find the cause.
        if let Some(detail) = error.data.get("detail").and_then(|d| d.as_str()) {
            let _ = writeln!(err, "{}", terminal_text(detail.as_bytes(), false));
        }
        if let Some(hint) = &error.hint {
            let _ = writeln!(err, "{}", terminal_text(hint.as_bytes(), true));
        }
    }
    ExitCode::from(error.code as u8)
}
