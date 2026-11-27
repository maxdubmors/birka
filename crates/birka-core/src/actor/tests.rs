use std::fs;

use crate::config::{Config, DirectorySource};
use serde_json::{json, to_value};

type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

#[test]
fn first_configured_session_with_a_value_wins_and_explains_the_other_sources() -> TestResult {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("config.toml");
    let drops = dir.path().join("config.d");
    fs::create_dir(&drops)?;
    let plugin = drops.join("sessions.toml");
    fs::write(
        &file,
        "[actor]\nfallback='Human'\n[[actor.session]]\nenv='EMPTY'\nprefix='skip:'\n",
    )?;
    fs::write(
        &plugin,
        "[[actor.session]]\nenv='THREAD'\nprefix='t3:'\n[[actor.session]]\nenv='THREAD'\nprefix='other:'\n",
    )?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    config.validate()?;
    let variable = |key: &str| match key {
        "BIRKA_ACTOR" | "EMPTY" => Some("".into()),
        "THREAD" => Some("0123456789abcdef".into()),
        "CODEX_THREAD_ID" => Some("inner".into()),
        "USER" => Some("login".into()),
        _ => None,
    };
    let result = config.actor.resolve_with(None, variable, Vec::new)?;
    assert_eq!(
        to_value(&result)?,
        json!({
            "actor": "t3:0123456789abcdef", "source": format!("config:{}", plugin.display()),
            "candidates": [
                {"actor": "other:0123456789abcdef", "source": format!("config:{}", plugin.display())},
                {"actor": "codex:inner", "source": "builtin:codex"},
                {"actor": "Human", "source": format!("fallback:{}", file.display())},
                {"actor": "login", "source": "user"}
            ]
        })
    );
    let with_override = |key: &str| match key {
        "BIRKA_ACTOR" => Some("from-env".into()),
        _ => variable(key),
    };
    for (flag, expected, source) in [
        (None, "from-env", "env"),
        (Some("explicit"), "explicit", "flag"),
    ] {
        let result = config.actor.resolve_with(flag, with_override, Vec::new)?;
        assert_eq!(
            (
                result.selected.actor.as_str(),
                result.selected.source.as_str()
            ),
            (expected, source)
        );
    }
    Ok(())
}

#[test]
fn a_harness_session_supplies_its_full_id_ahead_of_the_human_fallback() -> TestResult {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("config.toml"), "actor.fallback='Human'")?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    for (key, expected, source) in [
        (
            "CLAUDE_CODE_SESSION_ID",
            "claude:session-01234567",
            "builtin:claude",
        ),
        ("CODEX_THREAD_ID", "codex:session-01234567", "builtin:codex"),
        (
            "ANTIGRAVITY_CONVERSATION_ID",
            "antigravity:session-01234567",
            "builtin:antigravity",
        ),
        (
            "OPENCODE_SESSION_ID",
            "opencode:session-01234567",
            "builtin:opencode",
        ),
    ] {
        let inspected = std::cell::Cell::new(false);
        let result = config.actor.resolve_with(
            None,
            |name| (name == key).then(|| "session-01234567".into()),
            || {
                inspected.set(true);
                Vec::new()
            },
        )?;
        assert_eq!(result.selected.actor, expected);
        assert_eq!(result.selected.source, source);
        assert!(!inspected.get());
    }
    Ok(())
}

#[test]
fn the_nearest_harness_signs_in_either_direction_of_nesting() -> TestResult {
    let dir = tempfile::tempdir()?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    let variable = |key: &str| match key {
        "CLAUDE_CODE_SESSION_ID" => Some("outer-or-inner".into()),
        "CLAUDE_PID" => Some("42".into()),
        "CODEX_THREAD_ID" => Some("thread".into()),
        _ => None,
    };
    for (parents, actor) in [
        ([(21, "codex"), (42, "node")], "codex:thread"),
        ([(42, "node"), (21, "codex")], "claude:outer-or-inner"),
    ] {
        let result = config
            .actor
            .resolve_with(None, variable, || ancestors(&parents))?;
        assert_eq!(result.selected.actor, actor);
        assert_eq!(result.candidates.len(), 1);
        assert!(!result.ambiguous);
    }
    Ok(())
}

fn ancestors(parents: &[(u32, &str)]) -> Vec<super::Ancestor> {
    parents
        .iter()
        .map(|&(pid, name)| super::Ancestor {
            pid,
            name: name.into(),
        })
        .collect()
}

#[test]
fn a_single_claude_session_requires_its_supplied_pid_to_be_an_ancestor() -> TestResult {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let dir = tempfile::tempdir()?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    let fallback = json!({"actor":"human","source":"user","candidates":[]});
    let claude = json!({"actor":"claude:session","source":"builtin:claude",
        "candidates":[{"actor":"human","source":"user"}]});
    for (raw, expected) in [
        (OsStr::new("72"), &claude),
        (OsStr::new("73"), &fallback),
        (OsStr::new("invalid"), &fallback),
        (OsStr::new("0"), &fallback),
        (OsStr::from_bytes(b"\xff"), &fallback),
    ] {
        let variable = |key: &str| match key {
            "CLAUDE_CODE_SESSION_ID" => Some("session".into()),
            "CLAUDE_PID" => Some(raw.into()),
            "USER" => Some("human".into()),
            _ => None,
        };
        let result = config
            .actor
            .resolve_with(None, variable, || ancestors(&[(72, "claude")]))?;
        assert_eq!(&to_value(result)?, expected);
    }
    Ok(())
}

#[test]
fn unresolved_builtin_ties_warn_only_when_they_decide_the_signature() -> TestResult {
    let dir = tempfile::tempdir()?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    let keys = [
        "CLAUDE_CODE_SESSION_ID",
        "CODEX_THREAD_ID",
        "ANTIGRAVITY_CONVERSATION_ID",
        "OPENCODE_SESSION_ID",
    ];
    for (active, expected, ambiguous) in [
        (keys.as_slice(), "claude:id", true),
        (&keys[1..], "codex:id", true),
        (&keys[2..], "antigravity:id", true),
        (&keys[3..], "opencode:id", false),
    ] {
        let env = |key: &str| active.contains(&key).then(|| "id".into());
        let parents = || ancestors(&[(12, "my-codex-wrapper")]);
        let result = config.actor.resolve_with(None, env, parents)?;
        assert_eq!(result.selected.actor, expected);
        assert_eq!(result.ambiguous, ambiguous);
        assert_eq!(
            result.warning().is_some_and(
                |w| w.contains(&format!("Using {} by priority", result.selected.source))
            ),
            ambiguous
        );
        let explicit = config.actor.resolve_with(Some("human"), env, parents)?;
        assert_eq!(explicit.selected.actor, "human");
        assert!(!explicit.ambiguous);
    }
    Ok(())
}

#[test]
fn conflicting_pid_and_executable_evidence_at_the_same_depth_warns() -> TestResult {
    let dir = tempfile::tempdir()?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    let variable = |key: &str| match key {
        "CLAUDE_PID" => Some("42".into()),
        "CLAUDE_CODE_SESSION_ID" | "CODEX_THREAD_ID" => Some("id".into()),
        _ => None,
    };
    let result = config
        .actor
        .resolve_with(None, variable, || ancestors(&[(42, "codex")]))?;
    assert_eq!(result.selected.actor, "claude:id");
    assert!(result.ambiguous);
    Ok(())
}

#[test]
fn empty_variables_fall_through_and_an_explicit_empty_actor_is_a_usage_error() -> TestResult {
    let dir = tempfile::tempdir()?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    for (explicit, user) in [(None, ""), (Some(""), "valid-user")] {
        let result = config.actor.resolve_with(
            explicit,
            |key| Some(if key == "USER" { user } else { "" }.into()),
            Vec::new,
        );
        assert_eq!(
            result.err().ok_or("accepted an empty Actor")?.code,
            crate::ErrorCode::Usage
        );
    }
    Ok(())
}

#[test]
fn a_matching_executable_breaks_the_tie_only_for_an_active_harness() -> TestResult {
    let dir = tempfile::tempdir()?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    let env = |key: &str| match key {
        "CLAUDE_CODE_SESSION_ID" | "ANTIGRAVITY_CONVERSATION_ID" | "OPENCODE_SESSION_ID" => {
            Some("id".into())
        }
        "CLAUDE_PID" => Some("".into()),
        _ => None,
    };
    for (name, expected) in [
        ("agy", "antigravity:id"),
        ("Antigravity", "antigravity:id"),
        ("opencode", "opencode:id"),
        ("claude", "claude:id"),
    ] {
        let result = config.actor.resolve_with(None, env, || {
            ancestors(&[(4, "codex"), (3, name), (2, "claude")])
        })?;
        assert_eq!(result.selected.actor, expected);
        assert!(!result.ambiguous);
    }
    Ok(())
}

#[test]
fn plugin_callbacks_keep_the_session_prefix_only_for_the_forwarded_actor() -> TestResult {
    use std::process::Command;

    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path().join("config.toml"),
        "[[actor.session]]\nenv='THREAD'\nprefix='сессия/'",
    )?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    let session = config.actor.resolve_with(
        None,
        |key| (key == "THREAD").then(|| "1234567890".into()),
        Vec::new,
    )?;
    let mut callback = Command::new("birka");
    session.selected.name().set_plugin_env(&mut callback);
    let resolve = |command: &Command, flag: Option<&str>| {
        config.actor.resolve_with(
            flag,
            |key| {
                command
                    .get_envs()
                    .find(|(k, _)| *k == key)
                    .and_then(|(_, v)| v.map(ToOwned::to_owned))
            },
            Vec::new,
        )
    };
    let actor = resolve(&callback, None)?.selected;
    assert_eq!(actor.source, "env");
    assert_eq!(actor.actor, "сессия/1234567890");
    assert_eq!(actor.name().short(), "сессия/34567890");

    callback.env("BIRKA_ACTOR", "сессия/a-different-actor");
    let mirror = resolve(&callback, None)?.selected;
    assert_eq!(mirror.name().short(), "сессия/a-different-actor");

    // An explicit literal passed through a nested Plugin can have the exact
    // spelling of the outer session. Its name must still be displayed in full.
    let explicit = resolve(&callback, Some("сессия/1234567890"))?.selected;
    explicit.name().set_plugin_env(&mut callback);
    assert_eq!(
        resolve(&callback, None)?.selected.name().short(),
        "сессия/1234567890"
    );
    Ok(())
}

#[test]
fn session_prefixes_and_the_last_eight_unicode_characters_survive_comment_replay() -> TestResult {
    use crate::{IssueChange, Store};
    let dir = tempfile::tempdir()?;
    let settings = dir.path().join("config.toml");
    let mut store = Store::open(dir.path())?;
    let project = store.init(dir.path(), Some("Demo"), "Human")?;
    store.create(project.id, "Human", "Test".into(), String::new())?;
    let target = store.issue_target(dir.path(), None, "1")?;
    for (prefix, id, short) in [
        ("сессия/", "123:абвгдеёж", "сессия/абвгдеёж"),
        ("", "123:абвгдеёж", "абвгдеёж"),
        ("t3:", "短", "t3:短"),
    ] {
        fs::write(
            &settings,
            format!("[[actor.session]]\nenv='THREAD'\nprefix='{prefix}'"),
        )?;
        let config = Config::read(dir.path(), DirectorySource::Env);
        let actor = config
            .actor
            .resolve_with(None, |key| (key == "THREAD").then(|| id.into()), Vec::new)?
            .selected;
        assert_eq!(actor.name().short(), short);
        store.change_issue(
            &target,
            actor.name(),
            IssueChange::Comment {
                body: "Ready".into(),
            },
        )?;
        store.rebuild()?;
        let issue = store.view(dir.path(), None, "1")?;
        let comment = issue.comments.last().ok_or("missing comment")?;
        assert_eq!(comment.author, format!("{prefix}{id}"));
        assert_eq!(comment.author_name().short(), short);
    }
    Ok(())
}

#[test]
fn a_real_harness_parent_is_nearer_than_the_outer_claude_pid() -> TestResult {
    use birka_testkit::Sandbox;
    use std::env;
    const PROBE: &str = "BIRKA_TEST_NESTED_ACTOR";
    let args = [
        "--exact",
        "actor::tests::a_real_harness_parent_is_nearer_than_the_outer_claude_pid",
    ];
    let phase = env::var(PROBE).ok();
    if phase.as_deref() == Some("probe") {
        let config = Config::load()?;
        let result = config.actor.resolve(None)?;
        assert_eq!(result.selected.actor, "opencode:inner");
        assert_eq!(
            to_value(result.candidates)?,
            json!([
                {"actor":"claude:outer","source":"builtin:claude"},
                {"actor":"test-user","source":"user"}
            ])
        );
        assert!(!result.ambiguous);
        return Ok(());
    }
    if phase.as_deref() == Some("harness") {
        // Inherit the sandbox's process group, deadline and isolated environment.
        let status = std::process::Command::new(env::current_exe()?)
            .env(PROBE, "probe")
            .args(args)
            .status()?;
        assert!(status.success(), "{status}");
        return Ok(());
    }
    let sandbox = Sandbox::new()?;
    let harness = sandbox.root().join("opencode");
    fs::copy(env::current_exe()?, &harness)?;
    let output = sandbox.run(
        sandbox
            .command(harness)
            .env(PROBE, "harness")
            .env_remove("BIRKA_ACTOR")
            .env("CLAUDE_PID", std::process::id().to_string())
            .env("CLAUDE_CODE_SESSION_ID", "outer")
            .env("OPENCODE_SESSION_ID", "inner")
            .args(args),
    )?;
    let stdout = String::from_utf8(output.stdout)?;
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{}: {stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}
