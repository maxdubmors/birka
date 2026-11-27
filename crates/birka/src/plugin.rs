use std::{
    convert::Infallible,
    env,
    ffi::OsString,
    io::{self, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::Command,
};

use birka::{Cli, GlobalArgs, Invocation};
use birka_core::{Error, ErrorCode, config::Config};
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
    // even then so `exec` does not search PATH a second time.
    let mut command = Command::new(Path::new(".").join(path));
    command.args(args);
    Some(Cli {
        global: GlobalArgs::from_arg_matches_mut(&mut matches).ok()?,
        command: Invocation::Command(Box::new(birka::Command::Plugin(command))),
    })
}

/// Replaces birka with the Plugin, which thereby gets the PID, the terminal
/// signals and the streams, and its exit status reaches the caller unchanged.
pub(super) fn exec(
    mut command: Command,
    project: &str,
    config: &Config,
    explicit_actor: Option<&str>,
) -> birka_core::Result<Infallible> {
    let actor = config.actor.resolve(explicit_actor)?;
    // `main` prints warnings after the command, but the Plugin replaces birka.
    if let Some(warning) = actor.warning() {
        let _ = writeln!(io::stderr().lock(), "{warning}");
    }
    command
        .env("BIRKA_PROJECT", project)
        .env("BIRKA_ACTOR", &actor.selected.actor)
        .env("BIRKA_DATA_DIR", birka_core::data_dir()?)
        .env(
            "BIRKA_CONFIG_DIR",
            std::path::absolute(&config.directory.0)?,
        )
        .env("BIRKA_BIN", env::current_exe()?);
    let error = command.exec();
    Err(start_error(error, Path::new(command.get_program())))
}

fn start_error(error: io::Error, program: &Path) -> Error {
    match Errno::from_io_error(&error) {
        Some(
            Errno::ACCESS
            | Errno::PERM
            | Errno::NOENT
            | Errno::NOTDIR
            | Errno::NOEXEC
            | Errno::LOOP
            | Errno::TXTBSY,
        ) => Error::library(ErrorCode::Invalid, "Cannot execute the Plugin.", error).with_hint(
            format!(
                "Check the Plugin found in PATH at {} and its interpreter.",
                program.display()
            ),
        ),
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
            let error = start_error(cause.into(), Path::new("birka-probe"));
            assert_eq!(error.code, ErrorCode::Internal);
        }
    }
}
