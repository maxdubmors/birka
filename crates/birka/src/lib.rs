use std::{
    fmt::Write as _,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

use birka_core::{
    Binding, CloseReason, CurrentProject, Error, ErrorCode, HistoryEvent, HistoryQuery, Issue,
    Project, ProjectWithBindings, StoreInfo,
};
use clap::{Args, Parser, Subcommand, builder::NonEmptyStringValueParser};
use serde::Serialize;

#[derive(Parser)]
#[command(version, about = "Local Issue tracker", color = clap::ColorChoice::Never)]
pub struct Cli {
    /// Write machine-readable JSON.
    #[arg(long, global = true)]
    pub json: bool,
    /// Select a Project by name.
    #[arg(long, global = true)]
    pub project: Option<String>,
    /// Record changes as this Actor.
    #[arg(long, global = true, value_parser = NonEmptyStringValueParser::new())]
    pub actor: Option<String>,
    #[command(subcommand)]
    pub command: Invocation,
}

#[derive(Subcommand)]
pub enum Invocation {
    /// Show configuration files, effective values and diagnostics.
    Config,
    /// Print issue tracker instructions for agents.
    Adapter,
    #[command(flatten)]
    Command(Command),
}

#[derive(Subcommand)]
pub enum Command {
    /// Show birka and SQLite versions and how to update.
    Version,
    /// Create a Project and bind it to this directory.
    Init { name: Option<String> },
    /// Manage Projects and their directory bindings.
    #[command(subcommand)]
    Project(ProjectCommand),
    /// Create an Issue in the selected Project.
    Create {
        #[arg(long)]
        title: String,
        #[command(flatten)]
        body: BodyArgs,
    },
    #[command(flatten)]
    Change(ChangeCommand),
    /// Read an Issue by number, Project-qualified number or full UUID.
    View { reference: String },
    /// Show an Issue's history or read the event feed after a cursor.
    History(HistoryArgs),
    /// Inspect and maintain the Store.
    #[command(subcommand)]
    Store(StoreCommand),
}

#[derive(Args)]
pub struct HistoryArgs {
    #[arg(required_unless_present = "since", conflicts_with = "since")]
    reference: Option<String>,
    /// With --json, return events after this Store sequence number (0 reads from the start).
    #[arg(long, value_name = "SEQ", allow_negative_numbers = true)]
    since: Option<String>,
    /// Include every Project in the feed.
    #[arg(long, requires = "since", conflicts_with = "reference")]
    all_projects: bool,
}

impl HistoryArgs {
    /// # Errors
    /// Returns a usage error for an invalid cursor or a feed without JSON output.
    pub fn query(&self, json: bool) -> birka_core::Result<HistoryQuery<'_>> {
        if let Some(reference) = self.reference.as_deref() {
            return Ok(HistoryQuery::Issue(reference));
        }
        let seq = self
            .since
            .as_deref()
            .and_then(|text| text.parse::<i64>().ok())
            .filter(|&n| n >= 0)
            .ok_or_else(|| {
                Error::new(
                    ErrorCode::Usage,
                    "The event cursor must be an integer from 0 to 9223372036854775807.",
                )
                .with_hint("Pass --since 0 to start, or use the seq of the last processed event.")
            })?;
        // clap checks subcommand requirements before propagating global flags.
        if !json {
            return Err(
                Error::new(ErrorCode::Usage, "The event feed requires JSON output.")
                    .with_hint("Pass --json with birka history --since <seq>."),
            );
        }
        Ok(if self.all_projects {
            HistoryQuery::StoreSince(seq)
        } else {
            HistoryQuery::ProjectSince(seq)
        })
    }
}

#[derive(Subcommand)]
pub enum ChangeCommand {
    /// Change an Issue's title or body.
    Edit {
        reference: String,
        #[arg(long, required_unless_present = "BodyArgs")]
        title: Option<String>,
        #[command(flatten)]
        body: BodyArgs,
        /// Apply the edit only at this content revision.
        #[arg(long)]
        if_revision: Option<u64>,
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
pub enum ProjectCommand {
    /// List all Projects and their bindings.
    List,
    /// Bind a directory (default: current directory) to an existing Project.
    Bind { name: String, path: Option<PathBuf> },
    /// Remove the exact binding at a directory (default: current directory).
    /// For a moved checkout, pass its former path or its binding from project list.
    Unbind { path: Option<PathBuf> },
    /// Rename a Project, keeping its Issues and bindings.
    Rename { old: String, new: String },
    /// Explain which Project is selected here.
    Current,
}

#[derive(Serialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum Response {
    Config(Box<birka_core::config::Config>),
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
    Current(CurrentProject),
    Unbound(Binding),
    Issue(Box<Issue>),
    History(Vec<HistoryEvent>),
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
            let _ = writeln!(err, "{hint}");
        }
    }
    ExitCode::from(error.code as u8)
}
