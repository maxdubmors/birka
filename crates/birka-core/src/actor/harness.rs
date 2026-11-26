use std::ffi::OsString;

use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use super::ActorCandidate;

const HARNESSES: [(&str, &str); 4] = [
    ("claude", "CLAUDE_CODE_SESSION_ID"),
    ("codex", "CODEX_THREAD_ID"),
    ("antigravity", "ANTIGRAVITY_CONVERSATION_ID"),
    ("opencode", "OPENCODE_SESSION_ID"),
];

pub(super) struct Ancestor {
    pub(super) pid: u32,
    pub(super) name: OsString,
}

pub(super) fn ancestors() -> Vec<Ancestor> {
    // CLI transcripts can model an unavailable process tree even when cargo
    // itself is running under one of the candidate harnesses.
    #[cfg(feature = "testing")]
    if std::env::var_os("BIRKA_TEST_NO_ANCESTORS").is_some() {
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

pub(super) fn append_candidates(
    candidates: &mut Vec<ActorCandidate>,
    variable: &impl Fn(&str) -> Option<OsString>,
    ancestors: impl FnOnce() -> Vec<Ancestor>,
) -> bool {
    let sessions: Vec<_> = HARNESSES
        .into_iter()
        .filter_map(|(name, key)| Some((name, variable(key)?.into_string().ok()?)))
        .collect();
    let claude_pid = sessions
        .iter()
        .find(|(name, _)| *name == "claude")
        .and_then(|_| variable("CLAUDE_PID"));
    let choosing_builtin = candidates.is_empty();
    let parents = if claude_pid.is_some() || choosing_builtin && sessions.len() > 1 {
        ancestors()
    } else {
        Vec::new()
    };
    let mut ranked = Vec::new();
    for (name, id) in sessions {
        let position = if name == "claude"
            && let Some(raw) = &claude_pid
        {
            let pid = raw.to_str().and_then(|s| s.parse::<u32>().ok());
            let Some(depth) = parents.iter().position(|p| Some(p.pid) == pid) else {
                continue;
            };
            Some(depth)
        } else {
            parents.iter().position(|p| {
                p.name.eq_ignore_ascii_case(name)
                    || name == "antigravity" && p.name.eq_ignore_ascii_case("agy")
            })
        };
        ranked.push((
            position,
            ActorCandidate::session(&format!("{name}:"), &id, format!("builtin:{name}")),
        ));
    }
    // Stable sort retains the documented harness order for unmatched sessions.
    ranked.sort_by_key(|(position, _)| position.unwrap_or(usize::MAX));
    let ambiguous = choosing_builtin
        && matches!(ranked.as_slice(), [(first, _), (second, _), ..] if first == second);
    candidates.extend(ranked.into_iter().map(|(_, candidate)| candidate));
    ambiguous
}
