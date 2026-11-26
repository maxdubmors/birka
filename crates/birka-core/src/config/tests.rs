use std::fs;

use super::{Config, DirectorySource};
use serde_json::{json, to_value};

type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

#[test]
fn machine_config_uses_the_first_configured_directory() -> TestResult {
    let dir = tempfile::tempdir()?;
    let base = dir.path().as_os_str();
    for (explicit, xdg, path, source) in [
        (Some(base), Some(base), dir.path().to_owned(), "env"),
        (
            Some("".as_ref()),
            Some(base),
            dir.path().join("birka"),
            "xdg",
        ),
        (
            None,
            Some("relative".as_ref()),
            dir.path().join(".config/birka"),
            "default",
        ),
    ] {
        let config = Config::from_env(|key| match key {
            "BIRKA_CONFIG_DIR" => explicit.map(ToOwned::to_owned),
            "XDG_CONFIG_HOME" => xdg.map(ToOwned::to_owned),
            "HOME" => Some(base.to_owned()),
            _ => None,
        })?;
        config.validate()?;
        assert_eq!(config.directory.0, path);
        assert_eq!(config.directory_source.to_string(), source);
    }
    let absent = Config::from_env(|_| None)
        .err()
        .ok_or("accepted missing HOME")?;
    assert_eq!(absent.code, crate::ErrorCode::Usage);
    Ok(())
}

#[test]
fn inaccessible_configuration_locations_are_reported_instead_of_using_defaults() -> TestResult {
    let dir = tempfile::tempdir()?;
    let bad_dir = dir.path().join("not-a-directory");
    fs::write(&bad_dir, "")?;
    let config = Config::read(&bad_dir, DirectorySource::Env);
    assert!(
        config
            .errors
            .iter()
            .any(|p| p.file.0 == bad_dir.join("config.toml"))
    );
    let drops = dir.path().join("config.d");
    std::os::unix::fs::symlink("absent", &drops)?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    let error = config.validate().err().ok_or("skipped broken config.d")?;
    assert_eq!(error.data.get("file"), Some(&json!(drops)));
    let detail = error
        .data
        .get("detail")
        .and_then(serde_json::Value::as_str)
        .ok_or("missing detail")?;
    assert!(detail.contains(&format!("{}:1 [<file>]", drops.display())));
    Ok(())
}

#[test]
fn a_missing_equals_does_not_hide_later_sections_and_duplicate_keys_retain_their_paths()
-> TestResult {
    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path().join("config.toml"),
        "[serve]\nport 80\n[actor]\nfallback = true\n\"fallback\" = 'again'\n[serve] # repeated header\n",
    )?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    let problems: Vec<_> = config
        .errors
        .iter()
        .map(|e| (e.line, e.key.as_str()))
        .collect();
    assert_eq!(
        problems,
        [
            (2, "serve.port"),
            (4, "actor.fallback"),
            (5, "actor.fallback"),
            (6, "serve")
        ]
    );
    Ok(())
}

#[test]
fn recovering_a_bad_assignment_preserves_multiline_values_and_top_level_keys() -> TestResult {
    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path().join("config.toml"),
        "\
root = [
  { marker = 'first', repo = 'one' },
  { marker = 'second', repo = 'two' },
]
oops 1
[actor]
fallback = 'Ada'
",
    )?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    let rules: Vec<_> = config
        .root
        .iter()
        .map(|r| (r.marker.value.as_str(), r.repo.value.as_str()))
        .collect();
    assert_eq!(rules, [("first", "one"), ("second", "two")]);
    assert_eq!(config.actor.fallback.value.as_deref(), Some("Ada"));
    let [error] = config.errors.as_slice() else {
        return Err(format!("unexpected diagnostics: {:?}", config.errors).into());
    };
    assert_eq!((error.key.as_str(), error.line), ("oops", 5));
    Ok(())
}

#[test]
fn recovery_reports_each_syntax_error_once_on_its_original_line() -> TestResult {
    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path().join("config.toml"),
        "\n[actor]\nfallback = \"bad\\q\"\n[serve]\nport =\nunknown 1\n",
    )?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    let problems: Vec<_> = config
        .errors
        .iter()
        .map(|e| (e.line, e.key.as_str()))
        .collect();
    assert_eq!(
        problems,
        [
            (3, "actor.fallback"),
            (5, "serve.port"),
            (6, "serve.unknown")
        ]
    );
    Ok(())
}

#[test]
fn the_port_accepts_equivalent_toml_integer_spellings() -> TestResult {
    let dir = tempfile::tempdir()?;
    for (port, value) in [("-0", 0), ("+0", 0), ("0xFFFF", 65535), ("8_080", 8080)] {
        fs::write(
            dir.path().join("config.toml"),
            format!("[serve]\nport = {port}"),
        )?;
        let config = Config::read(dir.path(), DirectorySource::Env);
        config.validate()?;
        assert_eq!(config.serve.port.value, value);
    }
    Ok(())
}

#[test]
fn different_spellings_of_the_same_marker_must_agree_on_the_repository() -> TestResult {
    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path().join("config.toml"),
        "[[root]]\nmarker='a/b'\nrepo='one'\n[[root]]\nmarker='./a//./b'\nrepo='two'\n",
    )?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    let error = config.validate().err().ok_or("accepted ambiguous marker")?;
    assert_eq!(error.data.get("key"), Some(&json!("root.repo")));
    assert_eq!(error.data.get("line"), Some(&json!(6)));
    Ok(())
}

#[test]
fn a_scalar_still_has_two_declarations_when_the_first_value_is_invalid() -> TestResult {
    let dir = tempfile::tempdir()?;
    let drops = dir.path().join("config.d");
    fs::create_dir(&drops)?;
    let main = dir.path().join("config.toml");
    fs::write(&main, "[serve]\nport='bad'\n")?;
    fs::write(drops.join("plugin.toml"), "serve.port=4321\n")?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    let [bad_type, duplicate] = config.errors.as_slice() else {
        return Err(format!("expected both diagnostics: {:?}", config.errors).into());
    };
    assert_eq!((bad_type.key.as_str(), bad_type.line), ("serve.port", 2));
    assert_eq!((duplicate.key.as_str(), duplicate.line), ("serve.port", 1));
    assert!(duplicate.message.contains(&format!("{}:2", main.display())));
    Ok(())
}

#[test]
fn unreadable_files_report_the_real_path_and_invalid_utf8_reports_its_line() -> TestResult {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir()?;
    let drops = dir.path().join("config.d");
    fs::create_dir(&drops)?;
    let bad_text = drops.join("00-bad.toml");
    fs::write(&bad_text, b"# first line\n[actor]\nfallback='\xff'\n")?;
    let missing = drops.join("broken.toml");
    symlink("absent", &missing)?;
    // A subdirectory isn't a drop-in, even if its name has the suffix.
    fs::create_dir(drops.join("subdir.toml"))?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    let [utf8, dangling] = config.errors.as_slice() else {
        return Err(format!("unexpected diagnostics: {:?}", config.errors).into());
    };
    assert_eq!(utf8.file.0, bad_text);
    assert_eq!(utf8.line, 3);
    assert_eq!(dangling.file.0, missing);
    Ok(())
}

#[test]
fn unusable_rules_and_wrong_section_types_point_to_the_offending_key() -> TestResult {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("config.toml");
    for (input, expected_key, expected_line) in [
        ("serve = 42", "serve", 1),
        ("[root]\nmarker='m'\nrepo='r'", "root", 1),
        ("[actor.session]\nenv='A'", "actor.session", 1),
        ("actor.session = [42]", "actor.session", 1),
        ("[serve]\nport=-1", "serve.port", 2),
        ("[serve]\nport=65536", "serve.port", 2),
        ("[actor]\nfallback=''", "actor.fallback", 2),
        ("[[root]]\nmarker=''\nrepo='r'", "root.marker", 2),
        ("[[root]]\nmarker='.'\nrepo='r'", "root.marker", 2),
        ("[[root]]\nmarker=\"m\\u0000\"\nrepo='r'", "root.marker", 2),
        ("[[root]]\nmarker='/tmp'\nrepo='r'", "root.marker", 2),
        ("[[root]]\nmarker='../m'\nrepo='r'", "root.marker", 2),
        ("[[root]]\nmarker='m'\nrepo=''", "root.repo", 3),
        (
            "[[actor.session]]\nenv=''\nprefix='x'",
            "actor.session.env",
            2,
        ),
        ("[actor]\nfallback=\"a\\nb\"", "actor.fallback", 2),
        (
            "[[actor.session]]\nenv='A=B'\nprefix=''",
            "actor.session.env",
            2,
        ),
        (
            "[[actor.session]]\nenv='A'\nprefix=\"a\\nb\"",
            "actor.session.prefix",
            3,
        ),
    ] {
        fs::write(&file, input)?;
        let config = Config::read(dir.path(), DirectorySource::Env);
        let error = config
            .validate()
            .err()
            .ok_or(format!("accepted {input:?}"))?;
        assert_eq!(error.code, crate::ErrorCode::ConfigInvalid);
        assert_eq!(
            error.data.get("key"),
            Some(&json!(expected_key)),
            "{input:?}"
        );
        assert_eq!(
            error.data.get("line"),
            Some(&json!(expected_line)),
            "{input:?}"
        );
        assert_eq!(error.data.get("file"), Some(&json!(file)));
        assert!(
            error
                .hint
                .as_deref()
                .is_some_and(|hint| hint.contains("birka config"))
        );
    }
    Ok(())
}

#[test]
fn syntax_errors_in_multiple_files_keep_their_lines_and_keys() -> TestResult {
    let dir = tempfile::tempdir()?;
    let main = dir.path().join("config.toml");
    let drops = dir.path().join("config.d");
    let plugin = drops.join("plugin.toml");
    fs::create_dir(&drops)?;
    fs::write(
        &main,
        "# machine\n[actor]\nfallback = \"bad\\q\"\n[serve]\nport = 80oops\n",
    )?;
    fs::write(&plugin, "[[root]]\nmarker = \"bad\\q\"\nrepo = 'one'\n")?;
    let config = Config::read(dir.path(), DirectorySource::Env);
    for (file, line, key) in [
        (&main, 3, "actor.fallback"),
        (&main, 5, "serve.port"),
        (&plugin, 2, "root.marker"),
    ] {
        assert!(
            config
                .errors
                .iter()
                .any(|e| &e.file.0 == file && e.line == line && e.key == key),
            "{:?}",
            config.errors
        );
    }
    assert_eq!(config.actor.fallback.value, None);
    assert!(config.root.is_empty());
    Ok(())
}

#[test]
fn reports_unknown_keys_wrong_types_incomplete_rules_and_conflicts_together() -> TestResult {
    let dir = tempfile::tempdir()?;
    let main = dir.path().join("config.toml");
    let drops = dir.path().join("config.d");
    fs::create_dir(&drops)?;
    let plugin = drops.join("plugin.toml");
    fs::write(
        &main,
        "[serve]\nport=4444\n[actor]\nfallback='Ann'\n[[root]]\nmarker='ROOT'\nrepo='one'\n",
    )?;
    fs::write(
        &plugin,
        "\
log=true
[actor]
fallback='Ann'
typo=true
[[actor.session]]
prefix=42
extra=0
[serve]
port=1234
[[root]]
marker='ROOT'
repo='two'
",
    )?;

    let config = Config::read(dir.path(), DirectorySource::Env);
    let mut problems = Vec::new();
    for error in &config.errors {
        assert_eq!(error.file.0, plugin);
        problems.push((error.line, error.key.as_str()));
        if matches!(
            error.key.as_str(),
            "serve.port" | "actor.fallback" | "root.repo"
        ) {
            assert!(
                error
                    .message
                    .contains(main.to_str().ok_or("non-UTF-8 fixture")?),
                "{error:?}"
            );
        }
    }
    problems.sort_unstable();
    assert_eq!(
        problems,
        [
            (1, "log"),
            (3, "actor.fallback"),
            (4, "actor.typo"),
            (5, "actor.session.env"),
            (6, "actor.session.prefix"),
            (7, "actor.session.extra"),
            (9, "serve.port"),
            (12, "root.repo"),
        ]
    );
    assert_eq!(config.serve.port.value, 4444);
    Ok(())
}

#[test]
fn drop_ins_append_rules_in_filename_order_and_keep_each_fields_origin() -> TestResult {
    let dir = tempfile::tempdir()?;
    let main = dir.path().join("config.toml");
    let drops = dir.path().join("config.d");
    fs::create_dir(&drops)?;
    let early = drops.join("10-local.toml");
    let late = drops.join("20-plugin.toml");
    fs::write(
        &late,
        "[[root]]\nmarker='ROOT'\nrepo='mono'\n[[actor.session]]\nenv='SESSION'\nprefix='last:'\n",
    )?;
    fs::write(
        &early,
        "[[actor.session]]\nprefix='middle:'\nenv='OTHER'\n[actor]\nfallback='Human'\n",
    )?;
    fs::write(
        &main,
        "# machine\n[serve]\nport=9060\n[[root]]\nrepo='mono'\nmarker='ROOT'\n[[actor.session]]\nenv='SESSION'\nprefix='first:'\n",
    )?;
    fs::write(dir.path().join("unrelated.toml"), "broken!")?;
    fs::write(drops.join("env.sh"), "broken!")?;
    fs::create_dir(drops.join("subdir"))?;
    fs::write(drops.join("subdir/ignored.toml"), "broken!")?;

    let config = Config::read(dir.path(), DirectorySource::Env);
    assert!(config.errors.is_empty(), "{:?}", config.errors);
    assert_eq!(to_value(&config.files)?, json!([main, early, late]));
    let expected = |file: &std::path::Path, line| format!("{}:{line}", file.display());
    assert_eq!(
        to_value(&config.serve.port)?,
        json!({"value": 9060, "source": expected(&main, 3)})
    );
    assert_eq!(
        to_value(&config.actor.fallback)?,
        json!({"value": "Human", "source": expected(&early, 5)})
    );
    assert_eq!(
        to_value(&config.root)?,
        json!([
            {"marker":{"value":"ROOT","source":expected(&main, 6)}, "repo":{"value":"mono","source":expected(&main, 5)}},
            {"marker":{"value":"ROOT","source":expected(&late, 2)}, "repo":{"value":"mono","source":expected(&late, 3)}}
        ])
    );
    assert_eq!(
        to_value(&config.actor.session)?,
        json!([
            {"env":{"value":"SESSION","source":expected(&main, 8)}, "prefix":{"value":"first:","source":expected(&main, 9)}},
            {"env":{"value":"OTHER","source":expected(&early, 3)}, "prefix":{"value":"middle:","source":expected(&early, 2)}},
            {"env":{"value":"SESSION","source":expected(&late, 5)}, "prefix":{"value":"last:","source":expected(&late, 6)}}
        ])
    );
    Ok(())
}
