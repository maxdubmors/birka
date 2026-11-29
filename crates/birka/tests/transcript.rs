use std::{collections::BTreeSet, env, fs, os::unix::fs::symlink, path::Path, process::ExitCode};

use birka::Cli;
use birka_core::ErrorCode;
use birka_testkit::Sandbox;
use clap::CommandFactory;
use libtest_mimic::{Arguments, Trial};

#[path = "transcript/adapter.rs"]
mod adapter;
#[path = "transcript/probe.rs"]
mod probe;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const CASE: &str = "BIRKA_TRYCMD_CASE";
const TRACE: &str = "BIRKA_TRYCMD_TRACE";

fn cli_tree() -> clap::Command {
    let mut cli = Cli::command();
    cli.build();
    cli
}

fn commands(cmd: &clap::Command, prefix: &str, expected: &mut BTreeSet<String>) {
    for child in cmd.get_subcommands() {
        // clap generates a help command for every group. It is not birka's to cover.
        if child.get_name() == "help" && !cmd.is_disable_help_subcommand_set() {
            continue;
        }
        let path = format!("{prefix} {}", child.get_name());
        expected.insert(path.clone());
        commands(child, &path, expected);
    }
}

fn cli_transcripts() -> Result<()> {
    let mut expected = BTreeSet::new();
    commands(&cli_tree(), "birka", &mut expected);
    let mut cases = Vec::new();
    for entry in fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cmd"))? {
        let case = entry?.path();
        if case.extension().is_some_and(|ext| ext == "md") {
            cases.push(case);
        }
    }
    // Each case has its own Sandbox, so they can wait on SQLite in parallel.
    let mut observed = BTreeSet::new();
    std::thread::scope(|scope| -> Result<()> {
        let runs: Vec<_> = cases
            .iter()
            .map(|case| scope.spawn(|| run_case(case)))
            .collect();
        for run in runs {
            observed.extend(run.join().map_err(|_| "trycmd case panicked")??);
        }
        Ok(())
    })?;

    for &code in ErrorCode::ALL {
        let name: String = serde_json::from_value(serde_json::to_value(code)?)?;
        let live = format!("exit {} {name}", code as u8);
        if probe::reporter_fixture_allowed(code) && !observed.contains(&live) {
            expected.insert(format!("reserved {} {name}", code as u8));
        } else {
            expected.insert(live);
        }
    }
    let missing: Vec<_> = expected.difference(&observed).collect();
    assert!(
        missing.is_empty(),
        "No executed trycmd scenario for {missing:?}"
    );
    Ok(())
}

/// Some cases need files in the Sandbox before trycmd runs them. `serve` needs
/// the configured port occupied while the case runs, so the caller keeps the
/// returned listener.
fn prepare(case: &Path, sandbox: &Sandbox) -> Result<Option<std::net::TcpListener>> {
    match case.file_stem().and_then(|stem| stem.to_str()) {
        Some("adapter") => adapter::prepare(sandbox)?,
        Some("serve") => {
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
            fs::write(
                sandbox.root().join("config/config.toml"),
                format!("[serve]\nport = {}\n", listener.local_addr()?.port()),
            )?;
            return Ok(Some(listener));
        }
        Some("worktrees") => worktrees(sandbox)?,
        _ => {}
    }
    Ok(None)
}

/// A repository with two linked worktrees beside it.
fn worktrees(sandbox: &Sandbox) -> Result<()> {
    for args in [
        &["init", "-q"][..],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "-qm",
            "Initial",
            "--allow-empty",
        ],
        &["worktree", "add", "-q", "--detach", "../left"],
        &["worktree", "add", "-q", "--detach", "../right"],
    ] {
        sandbox.git(&sandbox.root().join("project"), args)?;
    }
    for dir in ["project", "left", "right"] {
        fs::create_dir(sandbox.root().join(dir).join("service"))?;
    }
    Ok(())
}

fn run_case(case: &Path) -> Result<Vec<String>> {
    let sandbox = Sandbox::new()?;
    let _occupied = prepare(case, &sandbox)?;
    let driver = env::current_exe()?;
    for name in ["birka", "contract-error"] {
        symlink(&driver, sandbox.root().join(name))?;
    }
    let trace = sandbox.root().join("trace");
    fs::File::create(&trace)?;
    // The sandbox clears the environment, so the chosen binary is passed on explicitly.
    let birka = birka_testkit::binary(env!("CARGO_BIN_EXE_birka"));
    let output = sandbox.run(
        sandbox
            .command(driver)
            .env(CASE, case)
            .env(TRACE, &trace)
            .env("BIRKA_TEST_BIN", birka),
    )?;
    assert!(
        output.status.success(),
        "{}\n{}{}",
        case.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(fs::read_to_string(trace)?
        .lines()
        .map(str::to_owned)
        .collect())
}

// trycmd runs the Markdown steps in this sandboxed process. The two registered names
// point back to this test executable so it can observe the actual invocations.
fn child(case: &Path) -> Result<ExitCode> {
    let bin = env::args_os().next().ok_or("missing executable name")?;
    match Path::new(&bin).file_name().and_then(|s| s.to_str()) {
        Some("birka") => probe::run_birka(),
        Some("contract-error") => probe::run_error_fixture(),
        _ if env::args_os().nth(1).as_deref() == Some("--emit-error".as_ref()) => {
            probe::emit_error()
        }
        _ => {
            let trace = env::var_os(TRACE).ok_or("missing trace file")?;
            let dir = Path::new(&trace).parent().ok_or("missing sandbox")?;
            // `sh -c` steps find the same observed birka through PATH.
            let path = dir.to_str().ok_or("non-UTF-8 sandbox path")?;
            trycmd::TestCases::new()
                .register_bin("birka", dir.join("birka"))
                .register_bin("contract-error", dir.join("contract-error"))
                .register_bin("sh", Path::new("/bin/sh"))
                .env("PATH", path)
                .case(case)
                .run();
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn main() -> ExitCode {
    if let Some(case) = env::var_os(CASE) {
        return child(Path::new(&case)).unwrap_or_else(|error| {
            eprintln!("trycmd driver: {error}");
            ExitCode::from(125)
        });
    }
    let trials = vec![
        Trial::test("cli_transcripts", || cli_transcripts().map_err(Into::into)),
        Trial::test("wayfinder", || {
            let case = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cmd/wayfinder.md");
            run_case(&case)?;
            Ok(())
        }),
        Trial::test("adapter_example_coverage", || {
            adapter::check_coverage().map_err(Into::into)
        }),
    ];
    libtest_mimic::run(&Arguments::from_args(), trials).exit_code()
}
