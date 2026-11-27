use std::{
    env,
    ffi::OsString,
    io,
    os::unix::process::ExitStatusExt,
    path::Path,
    process::{Command, ExitCode},
};

use birka::{Cli, GlobalArgs, Invocation};
use birka_core::{ActorName, Error, ErrorCode};
use clap::{CommandFactory, FromArgMatches, error::ErrorKind};
use rustix::{
    fs::{Access, AtFlags, CWD, accessat},
    io::Errno,
};

pub(super) fn parse(error: clap::Error) -> Result<Cli, clap::Error> {
    if error.kind() == ErrorKind::InvalidSubcommand
        && let Some(cli) = installed_plugin()
    {
        return Ok(cli);
    }
    Err(error)
}

fn installed_plugin() -> Option<Cli> {
    // Only the top level accepts an external command. Everything after its
    // name belongs to the Plugin, including flags that birka also recognizes.
    let mut matches = Cli::command()
        .allow_external_subcommands(true)
        .try_get_matches()
        .ok()?;
    let (name, mut tail) = matches.remove_subcommand()?;
    let args = tail.try_remove_many::<OsString>("").ok()??;
    if name.is_empty() || name.contains('/') {
        return None;
    }
    let binary = format!("birka-{name}");
    let path = env::split_paths(&env::var_os("PATH")?)
        .map(|dir| dir.join(&binary))
        .find(|p| p.is_file() && accessat(CWD, p, Access::EXEC_OK, AtFlags::EACCESS).is_ok())?;
    // An empty PATH entry means the working directory. Use an explicit path
    // even then so spawning does not search PATH a second time.
    let mut command = Command::new(Path::new(".").join(path));
    command.args(args);
    Some(Cli {
        global: GlobalArgs::from_arg_matches_mut(&mut matches).ok()?,
        command: Invocation::Command(Box::new(birka::Command::Plugin(command))),
    })
}

pub(super) fn run(
    mut command: Command,
    project: &str,
    actor: ActorName<'_>,
    config_dir: &Path,
) -> birka_core::Result<ExitCode> {
    actor.set_plugin_env(&mut command);
    command
        .env("BIRKA_PROJECT", project)
        .env("BIRKA_DATA_DIR", birka_core::data_dir()?)
        .env("BIRKA_CONFIG_DIR", std::path::absolute(config_dir)?)
        .env("BIRKA_BIN", env::current_exe()?);
    let mut child = command.spawn().map_err(start_error)?;
    let status = child.wait()?;
    let code = status.code().or_else(|| status.signal().map(|s| 128 + s));
    Ok(ExitCode::from(
        code.and_then(|n| u8::try_from(n).ok()).unwrap_or(1),
    ))
}

fn start_error(error: io::Error) -> Error {
    match Errno::from_io_error(&error) {
        Some(
            Errno::ACCESS
            | Errno::PERM
            | Errno::NOENT
            | Errno::NOTDIR
            | Errno::NOEXEC
            | Errno::LOOP
            | Errno::TXTBSY,
        ) => Error::library(ErrorCode::Invalid, "Cannot execute the Plugin.", error)
            .with_hint("Check the birka-<name> executable in PATH and its interpreter."),
        _ => Error::library(
            ErrorCode::Internal,
            "Cannot start the Plugin process.",
            error,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_resource_limits_are_internal_errors() {
        for cause in [Errno::AGAIN, Errno::NOMEM] {
            assert_eq!(start_error(cause.into()).code, ErrorCode::Internal);
        }
    }
}
