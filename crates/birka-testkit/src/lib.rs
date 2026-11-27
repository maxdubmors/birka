use rustix::process::{Pid, Signal, kill_process_group};
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{self, Read, Seek},
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, Command, ExitStatus, Output, Stdio},
    time::{Duration, Instant},
};
use tempfile::{TempDir, tempfile_in};
use wait_timeout::ChildExt;

/// A working directory, private Store and deadline shared by one test's processes.
pub struct Sandbox {
    root: TempDir,
    deadline: Instant,
}

impl Sandbox {
    /// # Errors
    /// Returns the filesystem error if the temporary directories cannot be created.
    pub fn new() -> io::Result<Self> {
        Self::with_timeout(Duration::from_secs(10))
    }

    /// Creates an isolated Store with a single deadline including fixture setup.
    ///
    /// # Errors
    /// Returns the filesystem error if the temporary directories cannot be created.
    pub fn with_timeout(timeout: Duration) -> io::Result<Self> {
        let root = TempDir::new()?;
        for name in ["project", "home", "tmp", "data", "config"] {
            fs::create_dir(root.path().join(name))?;
        }
        Ok(Self {
            root,
            deadline: Instant::now() + timeout,
        })
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        self.root.path()
    }

    /// Time left for a foreground server, its clients and other child processes.
    #[must_use]
    pub fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    /// Sets up a real Git fixture under the same isolation and process deadline.
    ///
    /// # Errors
    /// Returns an error if Git fails or the command exceeds the deadline.
    pub fn git(&self, dir: &Path, args: &[&str]) -> io::Result<()> {
        let output = self.run(self.command("git").current_dir(dir).args(args))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(io::Error::other(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ))
        }
    }

    /// Builds a command without inheriting the developer's environment.
    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut cmd = Command::new(program);
        cmd.env_clear()
            .current_dir(self.root().join("project"))
            .stdin(Stdio::null())
            .env("HOME", self.root().join("home"))
            .env("TMPDIR", self.root().join("tmp"))
            .env("BIRKA_DATA_DIR", self.root().join("data"))
            .env("BIRKA_CONFIG_DIR", self.root().join("config"))
            .env("USER", "test-user")
            .env("BIRKA_ACTOR", "test-actor");
        cmd
    }

    /// Waits for process exit within this sandbox's original deadline. Files keep
    /// a child with large output from blocking on a full stdout or stderr pipe.
    ///
    /// # Errors
    /// Returns an I/O error on process failure to start, timeout or failed capture.
    pub fn run(&self, cmd: &mut Command) -> io::Result<Output> {
        let mut stdout = tempfile_in(self.root())?;
        let mut stderr = tempfile_in(self.root())?;
        let mut child = cmd
            .process_group(0)
            .stdout(stdout.try_clone()?)
            .stderr(stderr.try_clone()?)
            .spawn()?;
        Ok(Output {
            status: self.wait(&mut child)?,
            stdout: read_output(&mut stdout)?,
            stderr: read_output(&mut stderr)?,
        })
    }

    /// Reaps a child started in its own process group, killing the group on timeout.
    ///
    /// # Errors
    /// Returns an I/O error if waiting fails or the sandbox deadline expires.
    pub fn wait(&self, child: &mut Child) -> io::Result<ExitStatus> {
        let remaining = self.remaining();
        match child.wait_timeout(remaining) {
            Ok(Some(status)) => Ok(status),
            other => {
                // A transcript driver can itself have a birka process blocked on I/O.
                if kill_process_group(Pid::from_child(child), Signal::KILL).is_err() {
                    let _ = child.kill();
                }
                child.wait()?;
                Err(other.err().unwrap_or_else(|| {
                    io::Error::new(io::ErrorKind::TimedOut, "test deadline exceeded")
                }))
            }
        }
    }
}

fn read_output(file: &mut File) -> io::Result<Vec<u8>> {
    file.rewind()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The `birka` executable a test runs: `default` from Cargo, or the build named
/// by `BIRKA_TEST_BIN`, such as the merge base from `cargo xtask base-bin`.
/// A missing file fails at spawn, so the override never falls back silently.
#[must_use]
pub fn binary(default: &str) -> std::ffi::OsString {
    std::env::var_os("BIRKA_TEST_BIN").unwrap_or_else(|| default.into())
}
