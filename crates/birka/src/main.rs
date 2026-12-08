mod body;
mod config_output;
mod history;
mod import;
mod plugin;
mod serve;

use std::{
    env,
    error::Error as _,
    io::{self, IsTerminal, Write},
    os::unix::ffi::OsStrExt,
    path::Path,
    process::ExitCode,
};

use birka::{
    ChangeCommand, Cli, Command, CreateArgs, Invocation, LabelCommand, ProjectCommand, Response,
    StoreCommand, WhoamiArgs, report, terminal_text,
};
use birka_core::{
    ActorCandidate, ActorName, ActorResolution, AssigneeChange, Binding, ClaimTarget, Comment,
    Error, ErrorCode, ExternalRef, Issue, IssueChange, IssueEdit, IssueFields, Label, LabelChanges,
    LabelEdit, ListQuery, ParentChange, Project, ProjectOverride, ProjectSource, RelationEdit,
    Result, Store, config::Config,
};
use clap::Parser;

const ADAPTER: &str = include_str!("adapter.md");
const ADAPTER_POINTER: &str = "If this repository has no `docs/agents/issue-tracker.md` and \
    `birka project current --json` finds a Project, run `birka adapter` and follow its instructions.\n";

fn create_issue(
    store: &mut Store,
    cwd: &Path,
    project: Option<&str>,
    actor: ActorName<'_>,
    args: CreateArgs,
) -> Result<Issue> {
    let project = store.project(cwd, project)?;
    let body = body::read_new(args.body)?;
    let relations = RelationEdit {
        parent: args.parent.map_or(ParentChange::Keep, ParentChange::Set),
        add_blocked_by: args.blocked_by,
        add_refs: args.refs,
        ..RelationEdit::default()
    };
    store.create_with(project, actor, args.title, body, &args.labels, &relations)
}

fn change_issue(
    store: &mut Store,
    cwd: &Path,
    project: Option<&str>,
    actor: ActorName<'_>,
    command: ChangeCommand,
) -> Result<Issue> {
    let resolve = |reference: &str| store.issue_target(cwd, project, reference);
    let (target, change) = match command {
        ChangeCommand::Claim { reference, next } => {
            let target = reference
                .as_deref()
                .map(ClaimTarget::Issue)
                .or(next.map(ClaimTarget::Next))
                .ok_or_else(|| {
                    Error::new(ErrorCode::Usage, "A Claim target is required.")
                        .with_hint("Pass an Issue number or --next <map>.")
                })?;
            return store.claim(cwd, project, target, actor);
        }
        ChangeCommand::Edit {
            reference,
            title,
            assignee,
            no_assignee,
            body,
            if_revision,
            add_label,
            remove_label,
            add_ref,
            remove_ref,
            parent,
            no_parent,
            add_blocked_by,
            remove_blocked_by,
        } => {
            let target = resolve(&reference)?;
            let body = body::read(*body, || Ok(store.read_issue(&target)?.fields.body))?;
            (
                target,
                IssueChange::Edit(Box::new(IssueEdit {
                    title,
                    assignee: if no_assignee {
                        AssigneeChange::Clear
                    } else {
                        assignee.map_or(AssigneeChange::Keep, AssigneeChange::Set)
                    },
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
                        add_refs: add_ref,
                        remove_refs: remove_ref,
                        ..RelationEdit::default()
                    },
                })),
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
    mut actor: impl FnMut() -> Result<ActorCandidate>,
    command: LabelCommand,
) -> Result<Response> {
    let project = store.project(cwd, project)?;
    match command {
        LabelCommand::List => Ok(Response::Labels(store.labels(project)?)),
        LabelCommand::Create {
            name,
            color,
            description,
        } => Ok(Response::Label(store.create_label(
            project,
            actor()?.signature(),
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
            actor()?.signature(),
            &label,
            LabelEdit {
                name,
                color,
                description,
            },
        )?)),
        LabelCommand::Delete { name, yes: _ } => {
            store.delete_label(project, actor()?.signature(), &name)?;
            Ok(Response::DeletedLabel { deleted: name })
        }
    }
}

fn project_command(
    store: &mut Store,
    cwd: &Path,
    selected: Option<ProjectOverride<'_>>,
    mut actor: impl FnMut() -> Result<ActorCandidate>,
    command: ProjectCommand,
) -> Result<Response> {
    Ok(match command {
        ProjectCommand::Current => Response::Current(store.current_project(cwd, selected)?),
        ProjectCommand::List { all } => Response::Projects(store.projects_with_bindings(all)?),
        ProjectCommand::Bind { name, path } => {
            Response::Project(store.bind(&name, path.as_deref().unwrap_or(cwd))?)
        }
        ProjectCommand::Unbind { path } => {
            Response::Unbound(store.unbind(path.as_deref().unwrap_or(cwd))?)
        }
        ProjectCommand::Rename { old, new } => {
            Response::Project(store.rename_project(&old, &new, actor()?.signature())?)
        }
        ProjectCommand::Archive { name } => {
            Response::Project(store.set_project_archived(&name, true, actor()?.name())?)
        }
        ProjectCommand::Unarchive { name } => {
            Response::Project(store.set_project_archived(&name, false, actor()?.signature())?)
        }
    })
}

fn whoami_command(
    mut actor: ActorResolution,
    args: &WhoamiArgs,
    cwd: &Path,
    project: Option<&str>,
    open_store: impl FnOnce() -> Result<Store>,
) -> Result<Response> {
    if let Some(value) = args
        .display_name
        .as_deref()
        .or(args.clear_display_name.then_some(""))
    {
        let store = open_store()?;
        store.set_display_name(store.project(cwd, project)?, actor.selected.name(), value)?;
        store.describe_actors(&mut actor)?;
    } else {
        Store::describe_existing_actors(&mut actor)?;
    }
    Ok(Response::Whoami(actor))
}

fn execute(cli: Cli, warning: &mut Option<String>) -> Result<(Response, Option<serve::Server>)> {
    let global = cli.global;
    let command = match cli.command {
        Invocation::Adapter { pointer } => {
            let adapter = if pointer { ADAPTER_POINTER } else { ADAPTER };
            return Ok((Response::Adapter { adapter }, None));
        }
        Invocation::Config => return Ok((config_output::inspect(global.json)?, None)),
        Invocation::Command(command) => *command,
    };
    let config = Config::load()?;
    config.validate()?;
    let cwd = Path::new(".");
    // `birka version` must work without a Store, so each command opens its own.
    let open_store = || Store::open_with_roots(&birka_core::data_dir()?, config.root.clone());
    let env_project = env::var("BIRKA_PROJECT").ok();
    let selected = ProjectOverride::select(global.project.as_deref(), env_project.as_deref());
    let project = selected.map(|p| p.name);
    let mut resolve_actor = || -> Result<ActorResolution> {
        let actor = config.actor.resolve(global.actor.as_deref())?;
        *warning = actor.warning();
        Ok(actor)
    };
    let response = match command {
        Command::Plugin(command) => {
            let project = open_store()?.current_project(cwd, selected)?.project.name;
            match plugin::exec(command, &project, &config, global.actor.as_deref())? {}
        }
        Command::Serve { port } => {
            let port = port.unwrap_or(config.serve.port.value);
            let (url, server) = serve::bind(open_store()?, port, project)?;
            return Ok((Response::Serving { url }, server));
        }
        Command::Whoami(args) => whoami_command(resolve_actor()?, &args, cwd, project, open_store)?,
        Command::Version => Response::Version {
            birka_version: env!("CARGO_PKG_VERSION"),
            sqlite_version: birka_core::sqlite_version(),
            update_hint: "Update through the original installation channel. Run brew upgrade birka or cargo binstall birka, update the AUR package, or rerun the installer.",
        },
        Command::Store(StoreCommand::Info) => Response::StoreInfo(open_store()?.info()?),
        Command::Store(StoreCommand::Rebuild) => Response::Rebuilt {
            events_replayed: open_store()?.rebuild()?,
        },
        Command::Init { name } => {
            let mut actor = resolve_actor()?.selected;
            Response::Project(open_store()?.init(cwd, name.as_deref(), actor.signature())?)
        }
        Command::Project(command) => project_command(
            &mut open_store()?,
            cwd,
            selected,
            || Ok(resolve_actor()?.selected),
            command,
        )?,
        Command::Label(command) => label_command(
            &mut open_store()?,
            cwd,
            project,
            || Ok(resolve_actor()?.selected),
            command,
        )?,
        Command::Create(args) => {
            let mut actor = resolve_actor()?.selected;
            let issue = create_issue(&mut open_store()?, cwd, project, actor.signature(), args)?;
            Response::Issue(Box::new(issue))
        }
        Command::Change(command) => {
            let mut actor = resolve_actor()?.selected;
            let issue = change_issue(&mut open_store()?, cwd, project, actor.signature(), command)?;
            Response::Issue(Box::new(issue))
        }
        Command::View { reference } => {
            Response::Issue(Box::new(open_store()?.view(cwd, project, &reference)?))
        }
        Command::List(args) => Response::Issues(open_store()?.list(cwd, project, &args.into())?),
        Command::Frontier { map } => {
            let frontier = ListQuery::frontier(map);
            Response::Issues(open_store()?.list(cwd, project, &frontier)?)
        }
        Command::History(args) => {
            let query = args.query(global.json)?;
            Response::History(open_store()?.history(cwd, project, query)?)
        }
        Command::Import {
            from,
            input,
            dry_run,
        } => {
            let mut actor = resolve_actor()?.selected;
            let input = import::read(&input, from, &actor.actor)?;
            let signature = if dry_run {
                actor.name()
            } else {
                actor.signature()
            };
            let mut plan =
                open_store()?.import(cwd, project, signature, input.snapshot, dry_run)?;
            plan.warnings.extend(input.warnings);
            Response::Import(plan)
        }
    };
    Ok((response, None))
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

fn write_actor(out: &mut impl Write, candidate: &ActorCandidate) -> io::Result<()> {
    writeln!(
        out,
        "{}",
        terminal_text(candidate.to_string().as_bytes(), false)
    )
}

fn write_project(
    out: &mut impl Write,
    project: &Project,
    source: Option<ProjectSource>,
    cyan: &str,
    reset: &str,
) -> io::Result<()> {
    write!(out, "Project {cyan}{}{reset}", project.name)?;
    if let Some(source) = source {
        let label = match source {
            ProjectSource::Flag => "flag --project",
            ProjectSource::Env => "env BIRKA_PROJECT",
            ProjectSource::Binding => "binding",
        };
        write!(out, " ({label})")?;
    }
    if project.archived {
        write!(out, " (archived)")?;
    }
    writeln!(out)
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

fn write_issue_heading(
    out: &mut impl Write,
    i: &IssueFields,
    cyan: &str,
    reset: &str,
) -> io::Result<()> {
    write!(out, "{cyan}#{}{reset} {} [{}", i.number, i.title, i.state)?;
    if let Some(reason) = &i.close_reason {
        write!(out, ": {reason}")?;
    }
    writeln!(out, "]")
}

fn write_issue(out: &mut impl Write, i: &Issue, cyan: &str, reset: &str) -> io::Result<()> {
    write_issue_heading(out, i, cyan, reset)?;
    if let (Some(assignee), Some(at)) = (i.assignee_name(), &i.claimed_at) {
        writeln!(out, "Assignee: {} (since {at})", assignee.human())?;
    }
    if !i.labels.is_empty() {
        writeln!(out, "Labels: {}", i.labels.join(", "))?;
    }
    for reference in &i.external_refs {
        writeln!(out, "Ref: {}", external_ref_text(reference))?;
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
    write_comments(out, &i.comments)
}

fn external_ref_text(reference: &ExternalRef) -> String {
    terminal_text(reference.to_string().as_bytes(), false)
}

fn write_comments(out: &mut impl Write, comments: &[Comment]) -> io::Result<()> {
    for comment in comments {
        writeln!(
            out,
            "\n{} ({})",
            terminal_text(comment.author_name().human().as_bytes(), false),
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
            Response::Serving { url } => writeln!(out, "{url}")?,
            Response::Config(config) => config_output::write_config(&mut out, config)?,
            Response::Whoami(actor) => {
                write_actor(&mut out, &actor.selected)?;
                if !actor.candidates.is_empty() {
                    writeln!(out, "Other candidates:")?;
                    for candidate in &actor.candidates {
                        write!(out, "  ")?;
                        write_actor(&mut out, candidate)?;
                    }
                }
            }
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
            Response::Project(p) => write_project(&mut out, p, None, cyan, reset)?,
            Response::Label(label) => write_label(&mut out, label)?,
            Response::DeletedLabel { deleted } => writeln!(out, "Deleted label {deleted}")?,
            Response::Labels(labels) => {
                for label in labels {
                    write_label(&mut out, label)?;
                }
            }
            Response::Projects(projects) => {
                for entry in projects {
                    write_project(&mut out, &entry.project, None, cyan, reset)?;
                    for binding in &entry.bindings {
                        writeln!(out, "  {}", binding_text(binding))?;
                    }
                }
            }
            Response::Unbound(binding) => writeln!(out, "Unbound {}", binding_text(binding))?,
            Response::Current(current) => {
                write_project(
                    &mut out,
                    &current.project,
                    Some(current.source),
                    cyan,
                    reset,
                )?;
                if let Some(binding) = &current.binding {
                    writeln!(out, "  {}", binding_text(binding))?;
                }
            }
            Response::History(events) => history::write_issue_history(&mut out, events)?,
            Response::Import(plan) => import::write_plan(&mut out, plan)?,
            Response::Issue(i) => write_issue(&mut out, i, cyan, reset)?,
            Response::Issues(issues) => {
                for issue in issues {
                    write_issue_heading(&mut out, &issue.fields, cyan, reset)?;
                    if let Some(comments) = &issue.comments {
                        write_comments(&mut out, comments)?;
                    }
                }
            }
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
    let hint = error
        .source()
        .and_then(|source| source.downcast_ref::<Error>())
        .and_then(|source| source.hint.as_deref())
        .unwrap_or(hint);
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
    let cli = match Cli::try_parse().or_else(plugin::parse) {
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
    let json = cli.global.json;
    let mut warning = None;
    let mut result = execute(cli, &mut warning).and_then(|(response, server)| {
        match write_response(&response, json) {
            // A reader that stops early, as in `birka view 1 | head -1`, is not a failure.
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {
                warning = None;
                Ok(())
            }
            Ok(()) => server.map_or(Ok(()), serve::Server::run),
            Err(error) => Err(error.into()),
        }
    });
    if let Some(warning) = warning {
        if json && let Err(error) = &mut result {
            error.data.insert("warning".into(), warning.into());
        } else {
            let _ = writeln!(io::stderr().lock(), "{warning}");
        }
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => report(&error, json),
    }
}
