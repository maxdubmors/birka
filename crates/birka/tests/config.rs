mod common;

use birka_testkit::Sandbox;
use common::{BIRKA, TestResult, failure, success};
use serde_json::json;

#[cfg(target_os = "linux")] // APFS requires UTF-8 names.
#[test]
fn config_preserves_non_utf8_filenames_and_identifies_them_in_human_output() -> TestResult {
    use std::{ffi::OsStr, fs, os::unix::ffi::OsStrExt};
    let sandbox = Sandbox::new()?;
    let dir = sandbox.root().join("config/config.d");
    fs::create_dir(&dir)?;
    let file = dir.join(OsStr::from_bytes(b"plug-\xff.toml"));
    fs::write(&file, "serve.port = 4000\n")?;
    let report = success(&sandbox.run(sandbox.command(&*BIRKA).args(["config", "--json"]))?)?;
    assert_eq!(
        report.pointer("/files/0"),
        Some(&json!(file.as_os_str().as_bytes()))
    );
    let human = sandbox.run(sandbox.command(&*BIRKA).arg("config"))?;
    assert!(human.status.success());
    assert!(String::from_utf8(human.stdout)?.contains(r"plug-\xff.toml:1"));
    Ok(())
}

#[test]
fn invalid_config_blocks_commands_before_opening_the_store_and_config_explains_every_error()
-> TestResult {
    let sandbox = Sandbox::new()?;
    let file = sandbox.root().join("config/config.toml");
    std::fs::write(
        &file,
        "[serve]\nport=4040\nporrt=4041\n[actor]\nsessions=true\n",
    )?;
    let run = |args: &[&str]| sandbox.run(sandbox.command(&*BIRKA).args(args));
    for args in [
        &["init", "Demo", "--json"][..],
        &["version", "--json"],
        &["whoami", "--json"],
        &["--json", "--version"],
        &["config", "--json"],
    ] {
        let error = failure(&run(args)?, 10, "config_invalid")?;
        let data = error.get("data").ok_or("missing error data")?;
        assert_eq!(data.get("file"), Some(&json!(file)));
        assert_eq!(data.get("line"), Some(&json!(3)));
        assert_eq!(data.get("key"), Some(&json!("serve.porrt")));
        if args.first() == Some(&"config") {
            let report = data.get("config").ok_or("missing configuration report")?;
            assert_eq!(report.get("files"), Some(&json!([file])));
            assert_eq!(report.get("directory_source"), Some(&json!("env")));
            assert_eq!(report.pointer("/serve/port/value"), Some(&json!(4040)));
            assert_eq!(
                report.pointer("/errors/1/key"),
                Some(&json!("actor.sessions"))
            );
        }
    }
    let human = run(&["config"])?;
    assert_eq!(human.status.code(), Some(10));
    assert_eq!(String::from_utf8(human.stdout)?, "");
    let report = String::from_utf8(human.stderr)?;
    for expected in [
        "serve.port",
        "4040",
        "config.toml:2",
        "serve.porrt",
        "actor.sessions",
    ] {
        assert!(report.contains(expected), "{report}");
    }
    for (args, expected) in [
        (&["--help"][..], "Usage: birka"),
        (&["project", "--help"], "Usage: birka project"),
        (&["adapter"], "config_invalid"),
    ] {
        let output = run(args)?;
        assert!(output.status.success());
        assert!(String::from_utf8(output.stdout)?.contains(expected));
        assert_eq!(String::from_utf8(output.stderr)?, "");
    }
    assert!(!sandbox.root().join("data/birka.db").exists());
    Ok(())
}

#[test]
fn an_empty_config_reports_defaults_and_the_selected_directory_without_opening_a_store()
-> TestResult {
    let sandbox = Sandbox::new()?;
    let xdg = sandbox.root().join("xdg");
    let home = sandbox.root().join("home");
    for (explicit, xdg_home, directory, source) in [
        (true, true, sandbox.root().join("config"), "env"),
        (false, true, xdg.join("birka"), "xdg"),
        (false, false, home.join(".config/birka"), "default"),
    ] {
        let mut cmd = sandbox.command(&*BIRKA);
        if !explicit {
            cmd.env_remove("BIRKA_CONFIG_DIR");
        }
        if xdg_home {
            cmd.env("XDG_CONFIG_HOME", &xdg);
        }
        let report = success(&sandbox.run(cmd.args(["config", "--json"]))?)?;
        assert_eq!(
            report,
            json!({
                "directory": directory, "directory_source": source, "files": [],
                "serve": {"port": {"value": 8080, "source": "default"}},
                "actor": {"fallback": {"value": null, "source": "default"}, "session": []},
                "root": [], "errors": []
            })
        );
    }
    assert!(!sandbox.root().join("data/birka.db").exists());
    Ok(())
}
