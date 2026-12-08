use std::{
    error::Error,
    io::{self, BufRead, BufReader},
    process::{Child, Stdio},
    sync::mpsc,
};

use birka_testkit::Sandbox;
use serde_json::{Value, json};
use wait_timeout::ChildExt;

use common::{BIRKA, TestResult, failure, success};
mod common;

struct Foreground(Child);

impl Drop for Foreground {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Server<'a> {
    process: Foreground,
    url: String,
    address: std::net::SocketAddr,
    http: ureq::Agent,
    sandbox: &'a Sandbox,
}

impl<'a> Server<'a> {
    fn start(sandbox: &'a Sandbox) -> Result<Self, Box<dyn Error>> {
        let mut process = Foreground(
            sandbox
                .command(&*BIRKA)
                .args(["serve", "--port", "0"])
                .stdout(Stdio::piped())
                .spawn()?,
        );
        let stdout = process.0.stdout.take().ok_or("missing serve stdout")?;
        let (send, ready) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let result = BufReader::new(stdout).read_line(&mut line).map(|_| line);
            let _ = send.send(result);
        });
        let url = ready.recv_timeout(sandbox.remaining())??.trim().to_owned();
        let uri: axum::http::Uri = url.parse()?;
        let address: std::net::SocketAddr = uri
            .authority()
            .ok_or("missing authority")?
            .as_str()
            .parse()?;
        assert!(address.ip().is_loopback(), "{url}");
        Ok(Self {
            process,
            url,
            address,
            http: ureq::Agent::config_builder()
                .proxy(None)
                .http_status_as_error(false)
                .max_redirects(0)
                .build()
                .into(),
            sandbox,
        })
    }

    fn get(&self, path: &str) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
        self.http
            .get(format!("http://{}{path}", self.address))
            .config()
            .timeout_global(Some(self.sandbox.remaining()))
            .build()
    }
}

fn cli(sandbox: &Sandbox, args: &[&str]) -> Result<Value, Box<dyn Error>> {
    success(&sandbox.run(sandbox.command(&*BIRKA).arg("--json").args(args))?)
}

fn event(reader: &mut impl BufRead) -> io::Result<String> {
    let mut event = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "missing SSE event",
            ));
        }
        if line.trim_end().is_empty() {
            if !event.is_empty() {
                return Ok(event);
            }
        } else if !line.starts_with(':') {
            event.push_str(&line);
        }
    }
}

#[test]
fn sidebar_lists_structural_trees_and_open_assignments_in_the_current_project() -> TestResult {
    let sandbox = Sandbox::new()?;
    cli(&sandbox, &["init", "Demo"])?;
    cli(&sandbox, &["create", "--title", "Roadmap"])?;
    cli(&sandbox, &["create", "--title", "Design", "--parent", "1"])?;
    cli(&sandbox, &["--actor", "designer", "claim", "2"])?;
    let server = Server::start(&sandbox)?;
    let response = server.get("/api/sidebar?project=Demo").call()?;
    assert_eq!(response.status(), 200);
    let view: Value = serde_json::from_reader(response.into_body().into_reader())?;
    assert_eq!(view.get("projects"), Some(&json!(["Demo"])));
    assert_eq!(
        view.get("trees"),
        Some(&json!([{"state": "open", "number": "1", "title": "Roadmap"}]))
    );
    assert_eq!(
        view.get("working"),
        Some(&json!([{"state": "open", "number": "2", "title": "Design",
        "assignee": {"short": "designer", "full": "designer"}}]))
    );
    cli(&sandbox, &["close", "2"])?;
    let response = server.get("/api/sidebar").call()?;
    let view: Value = serde_json::from_reader(response.into_body().into_reader())?;
    assert_eq!(view.get("working"), Some(&json!([])));
    assert_eq!(
        view.get("trees"),
        Some(&json!([{"state": "open", "number": "1", "title": "Roadmap"}]))
    );
    Ok(())
}

#[test]
fn tree_lists_group_direct_children_and_keep_their_sibling_order() -> TestResult {
    let sandbox = Sandbox::new()?;
    cli(&sandbox, &["init", "Demo"])?;
    cli(&sandbox, &["create", "--title", "Map"])?;
    cli(
        &sandbox,
        &["create", "--parent", "1", "--title", "Implement"],
    )?;
    cli(&sandbox, &["create", "--parent", "1", "--title", "Review"])?;
    cli(
        &sandbox,
        &[
            "create",
            "--parent",
            "1",
            "--title",
            "Deploy",
            "--blocked-by",
            "2",
        ],
    )?;
    cli(
        &sandbox,
        &[
            "create",
            "--parent",
            "1",
            "--title",
            "Build",
            "--blocked-by",
            "2",
        ],
    )?;
    cli(&sandbox, &["claim", "5"])?;
    cli(&sandbox, &["create", "--parent", "1", "--title", "Spec"])?;
    cli(&sandbox, &["close", "6"])?;
    cli(&sandbox, &["create", "--parent", "2", "--title", "Nested"])?;
    cli(&sandbox, &["move", "3", "--first"])?;
    let server = Server::start(&sandbox)?;
    let response = server.get("/api/list?project=Demo&tree=1").call()?;
    let view: Value = serde_json::from_reader(response.into_body().into_reader())?;
    assert_eq!(
        view.get("breadcrumbs"),
        Some(&json!([{"state": "open", "number": "1", "title": "Map"}]))
    );
    let mut groups = Vec::new();
    for group in view
        .get("groups")
        .and_then(Value::as_array)
        .ok_or("missing groups")?
    {
        let rows = group
            .get("issues")
            .and_then(Value::as_array)
            .ok_or("missing rows")?;
        groups.push((
            group.get("kind"),
            rows.iter().map(|r| r.get("number")).collect::<Vec<_>>(),
        ));
    }
    assert_eq!(
        serde_json::to_value(groups)?,
        json!([
            ["frontier", ["3", "2"]],
            ["in_progress", ["5"]],
            ["blocked", ["4"]],
            ["closed", ["6"]]
        ])
    );
    assert_eq!(
        view.pointer("/groups/2/issues/0/open_blockers"),
        Some(&json!(["2"]))
    );
    assert_eq!(
        view.pointer("/groups/0/issues/1/children"),
        Some(&json!({"closed": 0, "total": 1}))
    );
    Ok(())
}

#[test]
fn search_filters_the_list_snapshot_before_it_reaches_the_browser() -> TestResult {
    let sandbox = Sandbox::new()?;
    cli(&sandbox, &["init", "Demo"])?;
    cli(&sandbox, &["create", "--title", "Ship Straße"])?;
    cli(
        &sandbox,
        &["create", "--title", "Manual", "--body", "Auf der Straße"],
    )?;
    cli(&sandbox, &["create", "--title", "Discussion"])?;
    cli(&sandbox, &["comment", "3", "--body", "Straße"])?;
    let server = Server::start(&sandbox)?;
    let response = server.get("/api/list?q=STRASSE").call()?;
    let view: Value = serde_json::from_reader(response.into_body().into_reader())?;
    let issues = view
        .pointer("/groups/0/issues")
        .and_then(Value::as_array)
        .ok_or("missing rows")?;
    let titles: Vec<_> = issues
        .iter()
        .filter_map(|row| row.get("title")?.as_str())
        .collect();
    assert_eq!(titles, ["Manual", "Ship Straße"]);
    Ok(())
}

#[test]
fn label_and_assignee_filters_combine_in_the_requested_context() -> TestResult {
    let sandbox = Sandbox::new()?;
    cli(&sandbox, &["init", "Demo"])?;
    for name in ["A", "B & C"] {
        cli(&sandbox, &["label", "create", name])?;
    }
    cli(&sandbox, &["create", "--title", "Map"])?;
    for (title, labels) in [
        ("Implementation", &["A", "B & C"][..]),
        ("Partial", &["B & C"][..]),
        ("Available", &["A", "B & C"][..]),
    ] {
        let mut args = vec!["create", "--title", title, "--parent", "1"];
        for label in labels {
            args.extend(["--label", label]);
        }
        cli(&sandbox, &args)?;
    }
    cli(&sandbox, &["--actor", "none", "claim", "2"])?;
    cli(&sandbox, &["close", "4"])?;
    let server = Server::start(&sandbox)?;
    for (filter, expected) in [
        ("&assignee=none", &["2"][..]),
        ("&assignee=", &["4"][..]),
        ("&assignee=&open=true", &[][..]),
        ("&label=stale", &[][..]),
    ] {
        let response = server
            .get(&format!("/api/list?tree=1&label=b+%26+c&label=A{filter}"))
            .call()?;
        assert_eq!(response.status(), 200);
        let view: Value = serde_json::from_reader(response.into_body().into_reader())?;
        let groups = view
            .get("groups")
            .and_then(Value::as_array)
            .ok_or("missing groups")?;
        let mut numbers = Vec::new();
        for group in groups {
            let rows = group
                .get("issues")
                .and_then(Value::as_array)
                .ok_or("missing rows")?;
            for row in rows {
                numbers.push(
                    row.get("number")
                        .and_then(Value::as_str)
                        .ok_or("missing number")?,
                );
            }
        }
        assert_eq!(numbers, expected, "{filter}");
    }
    Ok(())
}

#[test]
fn list_revalidates_after_a_separate_cli_writer_advances_the_sse_cursor() -> TestResult {
    let sandbox = Sandbox::new()?;
    cli(&sandbox, &["init", "Demo"])?;
    let server = Server::start(&sandbox)?;
    let list = server.get("/api/list").call()?;
    assert_eq!(list.status(), 200);
    assert_eq!(
        list.headers()
            .get("Cache-Control")
            .ok_or("missing cache policy")?,
        "no-cache"
    );
    let tag = list.headers().get("ETag").ok_or("missing ETag")?.clone();
    let view: Value = serde_json::from_reader(list.into_body().into_reader())?;
    assert_eq!(
        view,
        json!({"seq": 1, "project": "Demo", "archived": false, "groups": [], "breadcrumbs": [], "kind": "groups", "filter_options": {"labels": [], "assignees": []}})
    );
    let cached = server
        .get("/api/list")
        .header("If-None-Match", &tag)
        .call()?;
    assert_eq!(cached.status(), 304);
    assert_eq!(cached.into_body().read_to_string()?, "");
    for path in [
        "/api/sidebar",
        "/api/list?loose=true",
        "/api/list?tree=1",
        "/api/list?q=50%25%2C%22",
        "/api/list?assignee=",
        "/api/list?label=Feature&label=UI",
        "/api/list?open=true",
    ] {
        let other = server.get(path).header("If-None-Match", &tag).call()?;
        assert_eq!(
            other.status(),
            200,
            "{path} reused the all-Issues validator"
        );
    }

    let events = server.get("/api/events").call()?;
    assert_eq!(
        events
            .headers()
            .get("Content-Type")
            .ok_or("missing SSE type")?,
        "text/event-stream"
    );
    let mut stream = BufReader::new(events.into_body().into_reader());
    assert!(event(&mut stream)?.lines().any(|line| line == "id: 1"));
    cli(&sandbox, &["create", "--title", "Written from the CLI"])?;
    let change = event(&mut stream)?;
    assert!(change.lines().any(|line| line == "id: 2"), "{change}");
    assert!(change.lines().any(|line| line == "data: 2"), "{change}");
    let updated = server
        .get("/api/list")
        .header("If-None-Match", tag)
        .call()?;
    assert_eq!(updated.status(), 200);
    let view: Value = serde_json::from_reader(updated.into_body().into_reader())?;
    assert_eq!(view.get("seq"), Some(&json!(2)));
    assert_eq!(
        view.pointer("/groups/0/issues/0/title"),
        Some(&json!("Written from the CLI"))
    );
    Ok(())
}

#[test]
fn panel_validators_belong_to_one_issue_and_comments_invalidate_its_html() -> TestResult {
    let sandbox = Sandbox::new()?;
    cli(&sandbox, &["init", "Demo"])?;
    cli(
        &sandbox,
        &["create", "--title", "First", "--body", "**Map**"],
    )?;
    let server = Server::start(&sandbox)?;
    for invalid in ["0", "-1", "9223372036854775808", "abc"] {
        assert_eq!(
            server
                .get(&format!("/api/panel?issue={invalid}"))
                .call()?
                .status(),
            400
        );
    }
    let path = "/api/panel?project=Demo&issue=1";
    let response = server.get(path).call()?;
    assert_eq!(response.status(), 200);
    let tag = response
        .headers()
        .get("ETag")
        .ok_or("missing panel ETag")?
        .clone();
    let view: Value = serde_json::from_reader(response.into_body().into_reader())?;
    assert_eq!(
        view.pointer("/issue/body_html"),
        Some(&json!("<p><strong>Map</strong></p>\n"))
    );
    assert_eq!(
        server
            .get(path)
            .header("If-None-Match", &tag)
            .call()?
            .status(),
        304
    );
    let other = server
        .get("/api/panel?issue=2")
        .header("If-None-Match", &tag)
        .call()?;
    assert_eq!(other.status(), 200);
    assert_eq!(
        serde_json::from_reader::<_, Value>(other.into_body().into_reader())?.get("issue"),
        Some(&Value::Null)
    );
    cli(&sandbox, &["comment", "1", "--body", "*Updated*"])?;
    let updated = server.get(path).header("If-None-Match", tag).call()?;
    assert_eq!(updated.status(), 200);
    let view: Value = serde_json::from_reader(updated.into_body().into_reader())?;
    assert_eq!(
        view.pointer("/issue/activity/1/html"),
        Some(&json!("<p><em>Updated</em></p>\n"))
    );
    Ok(())
}

#[test]
fn only_the_same_store_reuses_the_configured_port() -> TestResult {
    let sandbox = Sandbox::new()?;
    let server = Server::start(&sandbox)?;
    let port = server.address.port();
    std::fs::write(
        sandbox.root().join("config/config.toml"),
        format!("[serve]\nport = {port}"),
    )?;
    assert_eq!(cli(&sandbox, &["serve"])?, json!({"url":server.url}));
    cli(&sandbox, &["init", "New"])?;
    assert_eq!(
        cli(&sandbox, &["serve"])?,
        json!({"url": format!("http://{}/p/New", server.address)})
    );
    cli(&sandbox, &["project", "rename", "New", ".."])?;
    assert_eq!(
        cli(&sandbox, &["serve"])?,
        json!({"url": format!("http://{}/p/~..", server.address)})
    );
    failure(
        &sandbox.run(
            sandbox
                .command(&*BIRKA)
                .env("BIRKA_DATA_DIR", sandbox.root().join("other-store"))
                .args(["serve", "--json"]),
        )?,
        14,
        "port_in_use",
    )?;
    Ok(())
}

#[test]
fn schema_upgrade_notifies_subscribers_and_exits_even_without_a_new_event() -> TestResult {
    let sandbox = Sandbox::new()?;
    let mut server = Server::start(&sandbox)?;
    let mut stream = BufReader::new(server.get("/api/events").call()?.into_body().into_reader());
    assert!(event(&mut stream)?.lines().any(|line| line == "id: 0"));
    let writer = rusqlite::Connection::open(sandbox.root().join("data/birka.db"))?;
    // ADR 0007: an open SSE stream must not prevent WAL truncation across commits.
    cli(&sandbox, &["init", "Live"])?;
    assert!(event(&mut stream)?.lines().any(|line| line == "id: 1"));
    let busy: i64 = writer.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
    assert_eq!(busy, 0);
    writer.pragma_update(None, "user_version", 999)?;
    assert!(
        event(&mut stream)?
            .lines()
            .any(|line| line == "event: schema_changed")
    );
    assert!(
        server
            .process
            .0
            .wait_timeout(sandbox.remaining())?
            .ok_or("serve did not exit")?
            .success()
    );
    Ok(())
}

#[test]
fn loopback_hosts_serve_the_spa_without_caching_api_or_html() -> TestResult {
    let sandbox = Sandbox::new()?;
    let server = Server::start(&sandbox)?;
    let port = server.address.port();
    if std::net::TcpListener::bind((std::net::Ipv6Addr::LOCALHOST, 0)).is_ok() {
        assert_eq!(
            server
                .http
                .get(format!("http://[::1]:{port}/"))
                .config()
                .timeout_global(Some(sandbox.remaining()))
                .build()
                .call()?
                .status(),
            200
        );
    }
    for host in [format!("localhost:{port}"), format!("[::1]:{port}")] {
        let page = server.get("/p/Demo").header("Host", host).call()?;
        assert_eq!(page.status(), 200);
        assert_eq!(
            page.headers()
                .get("Cache-Control")
                .ok_or("missing cache policy")?,
            "no-cache"
        );
        assert_eq!(
            page.headers()
                .get("Content-Security-Policy")
                .ok_or("missing CSP")?,
            "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'"
        );
        let html = page.into_body().read_to_string()?;
        if cfg!(web_bundle) {
            assert!(html.contains("/assets/"), "{html}");
        } else {
            assert!(html.contains("web UI не собран"), "{html}");
        }
    }
    for host in [
        format!("example.org:{port}"),
        "localhost:0".into(),
        "127.0.0.1".into(),
    ] {
        assert_eq!(
            server
                .get("/api/list")
                .header("Host", host)
                .call()?
                .status(),
            403
        );
    }
    for path in ["/api/missing", "/assets/missing.js"] {
        assert_eq!(server.get(path).call()?.status(), 404);
    }
    Ok(())
}
