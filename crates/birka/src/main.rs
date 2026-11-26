mod body;
mod config_output;
mod history;

use std::{
    env,
    io::{self, IsTerminal, Write},
    os::unix::ffi::OsStrExt,
    path::Path,
    process::ExitCode,
};

use birka::{
    ChangeCommand, Cli, Command, Invocation, LabelCommand, ProjectCommand, Response, StoreCommand,
    report, terminal_text,
};
use birka_core::{
    Binding, Error, ErrorCode, Issue, IssueChange, Label, LabelChanges, LabelEdit, ParentChange,
    ProjectOverride, ProjectSource, RelationEdit, Result, Store, config::Config,
};
use clap::Parser;

fn change_issue(
    store: &mut Store,
    cwd: &Path,
    project: Option<&str>,
    actor: &str,
    command: ChangeCommand,
) -> Result<Issue> {
    let resolve = |reference: &str| store.issue_target(cwd, project, reference);
    let (target, change) = match command {
        ChangeCommand::Edit {
            reference,
            title,
            body,
            if_revision,
            add_label,
            remove_label,
            parent,
            no_parent,
            add_blocked_by,
            remove_blocked_by,
        } => {
            let target = resolve(&reference)?;
            let body = body::read(body, || Ok(target.read(store)?.body))?;
            (
                target,
                IssueChange::Edit {
                    title,
                    body,
                    if_revision,
                    labels: LabelChanges {
                        add: add_label,
                        remove: remove_label,
                    },
                    relations: RelationEdit {
                        parent: if no_parent {
                            ParentChange::Clear
                        } else {
                            parent.map_or(ParentChange::Keep, ParentChange::Set)
                        },
                        add_blocked_by,
                        remove_blocked_by,
                    },
                },
            )
        }
        ChangeCommand::Move { reference, to } => {
            (resolve(&reference)?, IssueChange::Move(to.into()))
        }
        ChangeCommand::Close {
            reference,
            reason,
            comment,
        } => (resolve(&reference)?, IssueChange::Close { reason, comment }),
        ChangeCommand::Reopen { reference, comment } => {
            (resolve(&reference)?, IssueChange::Reopen { comment })
        }
        ChangeCommand::Comment { reference, body } => (
            resolve(&reference)?,
            IssueChange::Comment {
                body: body::read_new(body)?,
            },
        ),
    };
    store.change_issue(&target, actor, change)
}

fn label_command(
    store: &mut Store,
    cwd: &Path,
    project: Option<&str>,
    actor: Option<&str>,
    command: LabelCommand,
) -> Result<Response> {
    let project = store.project(cwd, project)?;
    let actor = || birka_core::actor(actor);
    match command {
        LabelCommand::List => Ok(Response::Labels(store.labels(project)?)),
        LabelCommand::Create {
            name,
            color,
            description,
        } => Ok(Response::Label(store.create_label(
            project,
            &actor()?,
            Label {
                name,
                color,
                description,
            },
        )?)),
        LabelCommand::Edit {
            label,
            name,
            color,
            description,
        } => Ok(Response::Label(store.edit_label(
            project,
            &actor()?,
            &label,
            LabelEdit {
                name,
                color,
                description,
            },
        )?)),
        LabelCommand::Delete { name, yes: _ } => {
            store.delete_label(project, &actor()?, &name)?;
            Ok(Response::DeletedLabel { deleted: name })
        }
    }
}

fn execute(cli: Cli) -> Result<Response> {
    let command = match cli.command {
        Invocation::Adapter => {
            return Ok(Response::Adapter {
                adapter: include_str!("adapter.md"),
            });
        }
        Invocation::Config => return config_output::inspect(cli.json),
        Invocation::Command(command) => *command,
    };
    let config = Config::load()?;
    config.validate()?;
    let cwd = Path::new(".");
    // `birka version` must work without a Store, so each command opens its own.
    let open_store = || Store::open_with_roots(&birka_core::data_dir()?, config.root);
    let env_project = env::var("BIRKA_PROJECT").ok();
    let selected = ProjectOverride::select(cli.project.as_deref(), env_project.as_deref());
    let project = selected.map(|p| p.name);
    match command {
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
        Command::Label(command) => label_command(
            &mut open_store()?,
            cwd,
            project,
            cli.actor.as_deref(),
            command,
        ),
        Command::Create {
            title,
            body,
            parent,
            blocked_by,
            labels,
        } => {
            let mut store = open_store()?;
            let project = store.project(cwd, project)?;
            let actor = birka_core::actor(cli.actor.as_deref())?;
            let body = body::read_new(body)?;
            let relations = RelationEdit {
                parent: parent.map_or(ParentChange::Keep, ParentChange::Set),
                add_blocked_by: blocked_by,
                ..RelationEdit::default()
            };
            Ok(Response::Issue(Box::new(store.create_with(
                project, &actor, title, body, &labels, &relations,
            )?)))
        }
        Command::Change(command) => {
            let actor = birka_core::actor(cli.actor.as_deref())?;
            Ok(Response::Issue(Box::new(change_issue(
                &mut open_store()?,
                cwd,
                project,
                &actor,
                command,
            )?)))
        }
        Command::View { reference } => Ok(Response::Issue(Box::new(
            open_store()?.view(cwd, project, &reference)?,
        ))),
        Command::History(args) => {
            let query = args.query(cli.json)?;
            Ok(Response::History(
                open_store()?.history(cwd, project, query)?,
            ))
        }
    }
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

fn write_label(out: &mut impl Write, label: &Label) -> io::Result<()> {
    write!(out, "{}", label.name)?;
    if let Some(color) = &label.color {
        write!(out, " ({color})")?;
    }
    if let Some(description) = &label.description {
        write!(out, " — {}", terminal_text(description.as_bytes(), false))?;
    }
    writeln!(out)
}

fn write_issue(out: &mut impl Write, i: &Issue, cyan: &str, reset: &str) -> io::Result<()> {
    write!(out, "{cyan}#{}{reset} {} [{}", i.number, i.title, i.state)?;
    if let Some(reason) = &i.close_reason {
        write!(out, ": {reason}")?;
    }
    writeln!(out, "]")?;
    if !i.labels.is_empty() {
        writeln!(out, "Labels: {}", i.labels.join(", "))?;
    }
    if let (Some(parent), Some(position)) = (&i.parent, i.position) {
        writeln!(out, "Parent: #{} (position {position})", parent.number)?;
    }
    if !i.blocked_by.is_empty() {
        write!(out, "Blocked by: ")?;
        for (index, blocker) in i.blocked_by.iter().enumerate() {
            if index > 0 {
                write!(out, ", ")?;
            }
            write!(out, "#{} [{}]", blocker.issue.number, blocker.state)?;
        }
        writeln!(out)?;
    }
    if !i.body.is_empty() {
        writeln!(out, "{}", terminal_text(i.body.as_bytes(), true))?;
    }
    if !i.children.is_empty() {
        writeln!(out, "Children:")?;
        for child in &i.children {
            writeln!(
                out,
                "  #{} {} [{}]",
                child.issue.number, child.title, child.state
            )?;
        }
    }
    for comment in &i.comments {
        writeln!(
            out,
            "\n{} ({})",
            terminal_text(comment.author.as_bytes(), false),
            comment.at
        )?;
        writeln!(out, "{}", terminal_text(comment.body.as_bytes(), true))?;
    }
    Ok(())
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
            Response::Config(config) => config_output::write_config(&mut out, config)?,
            Response::Adapter { adapter } => write!(out, "{adapter}")?,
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
            Response::Label(label) => write_label(&mut out, label)?,
            Response::DeletedLabel { deleted } => writeln!(out, "Deleted label {deleted}")?,
            Response::Labels(labels) => {
                for label in labels {
                    write_label(&mut out, label)?;
                }
            }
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
            Response::History(events) => history::write_issue_history(&mut out, events)?,
            Response::Issue(i) => write_issue(&mut out, i, cyan, reset)?,
        }
    }
    Ok(())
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
    // clap's early exits have no Cli, but errors still use the requested format.
    let requested_json = || {
        env::args_os()
            .skip(1)
            .take_while(|arg| arg != "--")
            .any(|arg| arg == "--json")
    };
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) if !error.use_stderr() => {
            if error.kind() == clap::error::ErrorKind::DisplayVersion
                && let Err(invalid) = Config::load().and_then(|config| config.validate())
            {
                return report(&invalid, requested_json());
            }
            let _ = error.print();
            return ExitCode::SUCCESS;
        }
        Err(error) => return report(&usage_error(&error), requested_json()),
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
