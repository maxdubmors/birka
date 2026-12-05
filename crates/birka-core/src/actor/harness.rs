use std::ffi::OsString;

use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use super::ActorCandidate;

struct Harness {
    name: &'static str,
    session: &'static str,
    /// A variable with the harness's own PID: the session counts only if it is an ancestor.
    pid: Option<&'static str>,
    /// Executable names that identify the harness among the ancestors.
    executables: &'static [&'static str],
    title: Option<fn(&str) -> Option<String>>,
}

/// In priority order for sessions that ancestry cannot rank.
const HARNESSES: [Harness; 4] = [
    Harness {
        name: "claude",
        session: "CLAUDE_CODE_SESSION_ID",
        pid: Some("CLAUDE_PID"),
        executables: &["claude"],
        title: Some(super::title::claude),
    },
    Harness {
        name: "codex",
        session: "CODEX_THREAD_ID",
        pid: None,
        executables: &["codex"],
        title: Some(super::title::codex),
    },
    Harness {
        name: "antigravity",
        session: "ANTIGRAVITY_CONVERSATION_ID",
        pid: None,
        executables: &["antigravity", "agy"],
        title: None,
    },
    Harness {
        name: "opencode",
        session: "OPENCODE_SESSION_ID",
        pid: None,
        executables: &["opencode"],
        title: None,
    },
];

pub(super) fn snapshot(harness: &str, id: &str) -> Option<super::DisplayName> {
    let read = HARNESSES.iter().find(|h| h.name == harness)?.title?;
    let source = format!("harness:{harness}");
    let value = super::normalized(&read(id)?, &source).ok()?;
    Some(super::DisplayName { value, source })
}

pub(super) struct Ancestor {
    pub(super) pid: u32,
    pub(super) name: OsString,
}

pub(super) fn ancestors() -> Vec<Ancestor> {
    // CLI transcripts can model an unavailable process tree even when cargo
    // itself is running under one of the candidate harnesses.
    if test_knob!("BIRKA_TEST_NO_ANCESTORS").is_some() {
        return Vec::new();
    }
    let mut system = System::new();
    let refresh = ProcessRefreshKind::nothing()
        .without_tasks()
        .with_exe(UpdateKind::OnlyIfNotSet);
    let mut next =
        rustix::process::getppid().map(|p| Pid::from_u32(p.as_raw_pid().cast_unsigned()));
    let mut parents = Vec::new();
    while let Some(pid) = next {
        // A process can disappear and its PID be reused during the walk.
        if system.process(pid).is_some() {
            break;
        }
        system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, refresh);
        let process = system.process(pid);
        // The child's ppid is known even if this process cannot be inspected.
        parents.push(Ancestor {
            pid: pid.as_u32(),
            name: process.map_or_else(OsString::new, |p| {
                p.exe()
                    .and_then(std::path::Path::file_name)
                    .unwrap_or_else(|| p.name())
                    .to_owned()
            }),
        });
        next = process.and_then(Process::parent);
    }
    parents
}

/// Built-in sessions, nearest ancestor first, and whether ancestry left the
/// first place tied. Ties matter only when `deciding`, that is, when no
/// higher-priority source has already chosen the Actor.
pub(super) fn candidates(
    variable: impl Fn(&str) -> Option<OsString>,
    ancestors: impl FnOnce() -> Vec<Ancestor>,
    deciding: bool,
) -> (Vec<ActorCandidate>, bool) {
    let sessions: Vec<_> = HARNESSES
        .iter()
        .filter_map(|harness| {
            let id = variable(harness.session)?.into_string().ok()?;
            Some((harness, id, harness.pid.and_then(&variable)))
        })
        .collect();
    let walk = sessions.iter().any(|(_, _, pid)| pid.is_some()) || deciding && sessions.len() > 1;
    let parents = if walk { ancestors() } else { Vec::new() };
    let mut ranked: Vec<_> = sessions
        .into_iter()
        .filter_map(|(harness, id, pid)| {
            let depth = match pid {
                // A PID that is not an ancestor was inherited from another
                // session, so `?` drops this one.
                Some(raw) => {
                    let pid: u32 = raw.to_str()?.parse().ok()?;
                    Some(parents.iter().position(|p| p.pid == pid)?)
                }
                None => parents.iter().position(|p| {
                    harness
                        .executables
                        .iter()
                        .any(|name| p.name.eq_ignore_ascii_case(name))
                }),
            };
            let candidate = ActorCandidate::session(
                &format!("{}:", harness.name),
                &id,
                format!("builtin:{}", harness.name),
            );
            Some((depth, candidate))
        })
        .collect();
    // Stable sort retains the documented harness order for unmatched sessions.
    ranked.sort_by_key(|(depth, _)| depth.unwrap_or(usize::MAX));
    let ambiguous =
        deciding && matches!(ranked.as_slice(), [(first, _), (second, _), ..] if first == second);
    (ranked.into_iter().map(|(_, c)| c).collect(), ambiguous)
}
