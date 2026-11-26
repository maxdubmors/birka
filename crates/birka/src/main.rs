use std::{
    env,
    fmt::Write as _,
    fs,
    io::{self, IsTerminal, Write},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::ExitCode,
};

use birka_core::{
    Binding, CurrentProject, Error, ErrorCode, Issue, Project, ProjectOverride, ProjectSource,
    ProjectWithBindings, Result, Store, StoreInfo,
};
use clap::{Parser, Subcommand, builder::NonEmptyStringValueParser};
use serde::Serialize;

#[derive(Parser)]
#[command(version, about = "Local Issue tracker", color = clap::ColorChoice::Never)]
struct Cli {
    /// Write machine-readable JSON.
    #[arg(long, global = true)]
    json: bool,
    /// Select a Project by name.
    #[arg(long, global = true)]
    project: Option<String>,
    /// Record changes as this Actor.
    #[arg(long, global = true, value_parser = NonEmptyStringValueParser::new())]
    actor: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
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
        #[arg(long, conflicts_with = "body_file")]
        body: Option<String>,
        /// Read Markdown from a file or from standard input (-).
        #[arg(long)]
        body_file: Option<PathBuf>,
    },
    /// Read an Issue by number, Project-qualified number or full UUID.
    View { reference: String },
    /// Inspect and maintain the Store.
    #[command(subcommand)]
    Store(StoreCommand),
}

#[derive(Subcommand)]
enum StoreCommand {
    /// Show the database path, schema version and size.
    Info,
    /// Rebuild the projection from the event log.
    Rebuild,
}

#[derive(Subcommand)]
enum ProjectCommand {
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

#[derive(Serialize)]
#[serde(untagged)]
enum Response {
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
    StoreInfo(StoreInfo),
    Rebuilt {
        events_replayed: u64,
    },
}

fn read_body(body: Option<String>, file: Option<&Path>) -> Result<String> {
    match file {
        None => Ok(body.unwrap_or_default()),
        Some(path) if path == Path::new("-") => {
            io::read_to_string(io::stdin().lock()).map_err(|e| {
                Error::new(
                    ErrorCode::Invalid,
                    format!("Cannot read standard input: {e}"),
                )
            })
        }
        Some(path) => fs::read_to_string(path).map_err(|e| {
            Error::new(
                ErrorCode::Invalid,
                format!("Cannot read {}: {e}", path.display()),
            )
        }),
    }
}

fn execute(cli: Cli) -> Result<Response> {
    let cwd = Path::new(".");
    // `birka version` must work without a Store, so each command opens its own.
    let open_store = || Store::open(&birka_core::data_dir()?);
    let env_project = env::var("BIRKA_PROJECT").ok();
    let selected = ProjectOverride::select(cli.project.as_deref(), env_project.as_deref());
    let project = selected.map(|p| p.name);
    match cli.command {
        Command::Version => Ok(Response::Version {
            birka_version: env!("CARGO_PKG_VERSION"),
            sqlite_version: birka_core::sqlite_version(),
            update_hint: "Update through the original installation channel. Run brew upgrade birka or cargo binstall birka, update the AUR package, or rerun the installer.",
        }),
        Command::Store(StoreCommand::Info) => Ok(Response::StoreInfo(open_store()?.info()?)),
        Command::Store(StoreCommand::Rebuild) => Ok(Response::Rebuilt {
            events_replayed: open_store()?.rebuild()?,
        }),
        Command::Init { name } => {
            let mut store = open_store()?;
            let actor = birka_core::actor(cli.actor.as_deref())?;
            Ok(Response::Project(store.init(
                cwd,
                name.as_deref(),
                &actor,
            )?))
        }
        Command::Project(ProjectCommand::Current) => Ok(Response::Current(
            open_store()?.current_project(cwd, selected)?,
        )),
        Command::Project(ProjectCommand::List) => {
            Ok(Response::Projects(open_store()?.projects_with_bindings()?))
        }
        Command::Project(ProjectCommand::Bind { name, path }) => Ok(Response::Project(
            open_store()?.bind(&name, path.as_deref().unwrap_or(cwd))?,
        )),
        Command::Project(ProjectCommand::Unbind { path }) => Ok(Response::Unbound(
            open_store()?.unbind(path.as_deref().unwrap_or(cwd))?,
        )),
        Command::Project(ProjectCommand::Rename { old, new }) => {
            let actor = birka_core::actor(cli.actor.as_deref())?;
            Ok(Response::Project(
                open_store()?.rename_project(&old, &new, &actor)?,
            ))
        }
        Command::Create {
            title,
            body,
            body_file,
        } => {
            let mut store = open_store()?;
            let project = store.project(cwd, project)?;
            let actor = birka_core::actor(cli.actor.as_deref())?;
            let body = read_body(body, body_file.as_deref())?;
            Ok(Response::Issue(Box::new(
                store.create(project, &actor, title, body)?,
            )))
        }
        Command::View { reference } => Ok(Response::Issue(Box::new(
            open_store()?.view(cwd, project, &reference)?,
        ))),
    }
}

/// Prepares stored text for a human reader. Printable text stays as is, and
/// other control characters and bytes outside UTF-8 are escaped, so the text
/// cannot drive the terminal. Multiline text also keeps tabs and line breaks,
/// including CRLF. JSON output keeps the exact text instead.
fn terminal_text(bytes: &[u8], multiline: bool) -> String {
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

/// A binding as `project list` shows it and `project unbind` accepts it:
/// `<repo>:<subtree>` inside a repository, the directory otherwise.
fn binding_text(binding: &Binding) -> String {
    let path = terminal_text(binding.display_path().as_os_str().as_bytes(), false);
    match binding.repo_key() {
        Some(repo) => format!(
            "{}:{path}",
            terminal_text(repo.as_os_str().as_bytes(), false)
        ),
        None => path,
    }
}

fn write_response(response: &Response, json: bool) -> io::Result<()> {
    let mut out = io::stdout().lock();
    if json {
        serde_json::to_writer(&mut out, response)?;
        writeln!(out)?;
    } else {
        let color =
            out.is_terminal() && env::var_os("NO_COLOR").is_none_or(|value| value.is_empty());
        let (cyan, reset) = if color {
            ("\x1b[36m", "\x1b[0m")
        } else {
            ("", "")
        };
        match response {
            Response::Version {
                birka_version,
                sqlite_version,
                update_hint,
            } => {
                writeln!(
                    out,
                    "birka {birka_version}\nSQLite {sqlite_version}\n{update_hint}"
                )?;
            }
            Response::StoreInfo(info) => {
                writeln!(
                    out,
                    "Path: {}",
                    terminal_text(info.path.as_os_str().as_bytes(), false)
                )?;
                writeln!(out, "Schema version: {}", info.user_version)?;
                writeln!(out, "Size: {} bytes", info.size_bytes)?;
            }
            Response::Rebuilt { events_replayed } => {
                writeln!(out, "Events replayed: {events_replayed}")?;
            }
            Response::Project(p) => writeln!(out, "Project {cyan}{}{reset}", p.name)?,
            Response::Projects(projects) => {
                for entry in projects {
                    writeln!(out, "Project {cyan}{}{reset}", entry.project.name)?;
                    for binding in &entry.bindings {
                        writeln!(out, "  {}", binding_text(binding))?;
                    }
                }
            }
            Response::Unbound(binding) => writeln!(out, "Unbound {}", binding_text(binding))?,
            Response::Current(current) => {
                let source = match current.source {
                    ProjectSource::Flag => "flag --project",
                    ProjectSource::Env => "env BIRKA_PROJECT",
                    ProjectSource::Binding => "binding",
                };
                writeln!(
                    out,
                    "Project {cyan}{}{reset} ({source})",
                    current.project.name
                )?;
                if let Some(binding) = &current.binding {
                    writeln!(out, "  {}", binding_text(binding))?;
                }
            }
            Response::Issue(i) => {
                writeln!(out, "{cyan}#{}{reset} {} [{}]", i.number, i.title, i.state)?;
                if !i.body.is_empty() {
                    writeln!(out, "{}", terminal_text(i.body.as_bytes(), true))?;
                }
            }
        }
    }
    Ok(())
}

fn report(error: &Error, json: bool) -> ExitCode {
    let mut err = io::stderr().lock();
    if json {
        let _ = writeln!(err, "{}", serde_json::json!({ "error": error }));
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

/// Splits clap's rendering into the contract's message and hint: clap writes
/// `error: <message>` first and usage and help pointers in later paragraphs.
fn usage_error(error: &clap::Error) -> Error {
    let rendered = error.to_string();
    let (message, hint) = rendered
        .split_once("\n\n")
        .unwrap_or((rendered.as_str(), ""));
    // Some messages list arguments on indented lines; the contract keeps one line.
    let message = message.strip_prefix("error: ").unwrap_or(message);
    let message = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let error = Error::new(ErrorCode::Usage, message);
    match hint.trim() {
        "" => error,
        hint => error.with_hint(hint),
    }
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) if !error.use_stderr() => {
            let _ = error.print();
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            // A parse error has no Cli, but the caller still gets the requested error format.
            let json = env::args_os()
                .skip(1)
                .take_while(|arg| arg != "--")
                .any(|arg| arg == "--json");
            return report(&usage_error(&error), json);
        }
    };
    let json = cli.json;
    let result = execute(cli).and_then(|response| {
        match write_response(&response, json) {
            // A reader that stops early, as in `birka view 1 | head -1`, is not a failure.
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
            written => Ok(written?),
        }
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => report(&error, json),
    }
}
