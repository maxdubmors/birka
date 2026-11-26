use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
    process::{Command, ExitCode, Stdio},
};

use birka_core::{Error, ErrorCode, Store};
use rusqlite::Connection;
use serde_json::Value;

use super::{Result, TRACE, cli_tree};

pub(super) fn run_birka() -> Result<ExitCode> {
    let args: Vec<_> = env::args_os().collect();
    let mut cmd = Command::new(birka_testkit::binary(env!("CARGO_BIN_EXE_birka")));
    cmd.args(args.iter().skip(1));
    let _lock = if env::var_os("BIRKA_TEST_WRITE_LOCK").is_some() {
        let dir = PathBuf::from(env::var_os("BIRKA_DATA_DIR").ok_or("missing sandbox Store")?);
        drop(Store::open(&dir)?);
        let conn = Connection::open(dir.join("birka.db"))?;
        conn.execute_batch("BEGIN IMMEDIATE")?;
        Some(conn)
    } else {
        None
    };

    let json = args
        .iter()
        .skip(1)
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--json");
    let status = observe(&mut cmd, json, "exit")?;
    if let Ok(matches) = cli_tree().try_get_matches_from(args) {
        let mut path = String::from("birka");
        let mut matches = &matches;
        while let Some((name, child)) = matches.subcommand() {
            path.push(' ');
            path.push_str(name);
            record(&path)?;
            matches = child;
        }
    }
    Ok(status)
}

pub(super) fn run_error_fixture() -> Result<ExitCode> {
    observe(
        Command::new(env::current_exe()?.canonicalize()?)
            .arg("--emit-error")
            .args(env::args_os().skip(1)),
        true,
        "reserved",
    )
}

fn observe(cmd: &mut Command, json: bool, origin: &str) -> Result<ExitCode> {
    let out = cmd.stdin(Stdio::inherit()).output()?;
    io::stdout().write_all(&out.stdout)?;
    io::stderr().write_all(&out.stderr)?;
    let status = u8::try_from(out.status.code().ok_or("CLI terminated by signal")?)?;
    if json && status != 0 {
        if !out.stdout.is_empty() {
            return Err("a failed --json call wrote to stdout".into());
        }
        let envelope: Value = serde_json::from_slice(&out.stderr)?;
        let name = envelope
            .pointer("/error/code")
            .and_then(Value::as_str)
            .ok_or("missing JSON error code")?;
        let code: ErrorCode = serde_json::from_value(Value::from(name))?;
        if code as u8 != status {
            return Err(format!("{name} returned exit {status}, expected {}", code as u8).into());
        }
        record(&format!("{origin} {status} {name}"))?;
    }
    Ok(ExitCode::from(status))
}

fn record(entry: &str) -> Result<()> {
    let path = env::var_os(TRACE).ok_or("missing trace file")?;
    writeln!(fs::OpenOptions::new().append(true).open(path)?, "{entry}")?;
    Ok(())
}

// Each argv identifies the public CLI feature that introduces this reserved code.
// Once clap accepts it, only an error from the real birka binary can cover the code.
pub(super) fn reporter_fixture_allowed(code: ErrorCode) -> bool {
    let args: &[&str] = match code {
        ErrorCode::ClaimConflict => &["birka", "claim", "1"],
        ErrorCode::RevisionConflict => {
            &["birka", "edit", "1", "--if-revision", "1", "--body", "edit"]
        }
        ErrorCode::FrontierEmpty => &["birka", "claim", "--next", "1"],
        ErrorCode::ConfigInvalid => &["birka", "config"],
        // The bundled SQLite is never older than 3.51.3, so no birka invocation can
        // return this code. ADR 0014 covers the refusal with a unit test that
        // substitutes the version; this fixture keeps the reporter covered.
        ErrorCode::SqliteUnsupported => return true,
        ErrorCode::SourceUnavailable => &["birka", "import", "--from", "github", "owner/repo"],
        ErrorCode::ImportConflict => &["birka", "import", "-"],
        _ => return false,
    };
    cli_tree().try_get_matches_from(args).is_err()
}

pub(super) fn emit_error() -> Result<ExitCode> {
    let name = env::args().nth(2).ok_or("missing reserved error code")?;
    let code: ErrorCode = serde_json::from_value(Value::String(name))?;
    if !reporter_fixture_allowed(code) {
        return Err(
            "replace this reporter fixture with a scenario that triggers the error in birka".into(),
        );
    }
    Ok(birka::report(
        &Error::new(code, "Reserved error fixture."),
        true,
    ))
}
