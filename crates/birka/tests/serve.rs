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
    assert_eq!(view, json!({"seq": 1, "project": "Demo", "issues": []}));
    let cached = server
        .get("/api/list")
        .header("If-None-Match", &tag)
        .call()?;
    assert_eq!(cached.status(), 304);
    assert_eq!(cached.into_body().read_to_string()?, "");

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
    assert_eq!(
        view,
        json!({"seq": 2, "project": "Demo", "issues": [{"number": 1, "title": "Written from the CLI", "state": "open"}]})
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
        json!({"url": format!("http://{}/?project=..", server.address)})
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
