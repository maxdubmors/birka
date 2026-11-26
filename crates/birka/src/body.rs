use std::{
    env,
    ffi::OsStr,
    fs,
    io::{self, IsTerminal, Write},
    os::fd::AsFd,
    os::unix::ffi::OsStrExt,
    path::Path,
    process::{Command, Stdio},
};

use birka::BodyArgs;
use birka_core::{Error, ErrorCode, Result};

pub(super) fn read(
    args: BodyArgs,
    initial: impl FnOnce() -> Result<String>,
) -> Result<Option<String>> {
    if args.editor {
        return edit(&initial()?).map(Some);
    }
    let Some(file) = args.body_file else {
        return Ok(args.body);
    };
    let result = if file == Path::new("-") {
        if io::stdin().is_terminal() {
            return Err(
                Error::new(ErrorCode::Usage, "Standard input is a terminal.").with_hint(
                    "Pipe Markdown to --body-file -, pass a file path, or use --editor.",
                ),
            );
        }
        io::read_to_string(io::stdin().lock())
    } else {
        fs::read_to_string(&file)
    };
    result.map(Some).map_err(|e| {
        Error::library(
            ErrorCode::Invalid,
            "Cannot read the Markdown body.",
            format!("{}: {e}", file.display()),
        )
        .with_hint("Pass UTF-8 text with --body or a readable UTF-8 file with --body-file.")
    })
}

/// Reads the body of a new Issue or comment, which opens empty in the editor.
pub(super) fn read_new(args: BodyArgs) -> Result<String> {
    Ok(read(args, || Ok(String::new()))?.unwrap_or_default())
}

fn editor_command() -> Result<Command> {
    let editor = env::var_os("EDITOR").unwrap_or_default();
    if Path::new(&editor).is_file() {
        return Ok(Command::new(editor));
    }
    let words = shlex::bytes::split(editor.as_bytes()).unwrap_or_default();
    let (program, args) = words
        .split_first()
        .filter(|(name, _)| !name.is_empty())
        .ok_or_else(|| {
            Error::new(
                ErrorCode::Invalid,
                "The editor command is missing or invalid.",
            )
            .with_hint("Set EDITOR to an executable and its arguments, or pass --body-file.")
        })?;
    let mut command = Command::new(OsStr::from_bytes(program));
    command.args(args.iter().map(|arg| OsStr::from_bytes(arg)));
    Ok(command)
}

fn editor_terminal() -> io::Result<Option<fs::File>> {
    let mut open = fs::OpenOptions::new();
    open.read(true).write(true);
    // The controlling terminal remains available when all CLI streams are redirected.
    if let Ok(tty) = open.open("/dev/tty") {
        return Ok(Some(tty));
    }
    // A detached session can still provide a terminal on stdin.
    let input = io::stdin();
    if !input.is_terminal() {
        return Ok(None);
    }
    if rustix::fs::fcntl_getfl(&input)?.contains(rustix::fs::OFlags::RDWR) {
        return Ok(Some(input.as_fd().try_clone_to_owned()?.into()));
    }
    let name = rustix::termios::ttyname(&input, Vec::new())?;
    open.open(OsStr::from_bytes(name.as_bytes())).map(Some)
}

fn edit(initial: &str) -> Result<String> {
    let mut command = editor_command()?;
    let mut file = tempfile::Builder::new()
        .prefix("birka-")
        .suffix(".md")
        .tempfile()?;
    file.write_all(initial.as_bytes())?;
    // Editors may save by renaming a new file over this path.
    let path = file.into_temp_path();
    command.arg(&path);
    if let Some(tty) = editor_terminal().map_err(|e| {
        Error::library(
            ErrorCode::Invalid,
            "Cannot attach the editor to the terminal.",
            e,
        )
        .with_hint("Run --editor from a writable terminal or pass --body-file.")
    })? {
        command
            .stdin(tty.try_clone()?)
            .stdout(tty.try_clone()?)
            .stderr(tty);
    } else {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
    }
    let status = command.status().map_err(|e| {
        Error::library(ErrorCode::Invalid, "Cannot start the editor.", e)
            .with_hint("Check EDITOR or pass --body-file.")
    })?;
    if !status.success() {
        return Err(Error::library(
            ErrorCode::Invalid,
            "The editor did not finish successfully.",
            status,
        )
        .with_hint("Check EDITOR and retry, or pass --body-file."));
    }
    let edited = fs::read_to_string(path).map_err(|e| {
        Error::library(ErrorCode::Invalid, "Cannot read the edited Markdown.", e)
            .with_hint("Save the editor buffer as UTF-8 before exiting.")
    })?;
    // Editors terminate the last line on save. Keeping the initial ending makes
    // an unchanged buffer a no-op instead of a new revision.
    Ok(match edited.strip_suffix('\n') {
        Some(text) if !initial.ends_with('\n') => text.to_owned(),
        _ => edited,
    })
}
