mod assets;
mod live;

use std::{
    fs, io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener},
    os::unix::fs::MetadataExt,
    time::Duration,
};

use axum::{
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use birka_core::{Error, ErrorCode, Result, Store};

const STORE_HEADER: &str = "birka-store";
const CSP: HeaderValue = HeaderValue::from_static(
    "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'",
);

pub(super) struct Server {
    listeners: Vec<TcpListener>,
    port: u16,
    identity: String,
    store: Store,
    project: Option<String>,
}

pub(super) fn bind(
    store: Store,
    port: u16,
    project: Option<&str>,
) -> Result<(String, Option<Server>)> {
    let file = fs::metadata(store.info()?.path)?;
    let identity = format!("{}-{}", file.dev(), file.ino());
    let launch_project = store
        .web_launch_project(std::path::Path::new("."), project)?
        .map(|p| p.name);
    // Browsers normalize dot segments even if percent-encoded, so the web UI
    // escapes them with a tilde (`projectPath` in web/src/routes.ts). Project
    // names are otherwise already restricted to URL-safe ASCII.
    let launch_url = |origin: String| match launch_project.as_deref() {
        Some(name @ ("." | "..")) => format!("{origin}/p/~{name}"),
        Some(name) => format!("{origin}/p/{name}"),
        None => origin,
    };
    let mut listeners = Vec::new();
    let requested = port;
    let mut port = port;
    for ip in [Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()] {
        let address = SocketAddr::new(ip, port);
        match TcpListener::bind(address) {
            Ok(listener) => {
                port = listener.local_addr()?.port();
                listener.set_nonblocking(true)?;
                listeners.push(listener);
            }
            // With --port 0 the kernel chose the port for IPv4 only. The other
            // family may hold it, and the printed URL names the first address.
            Err(e) if e.kind() == io::ErrorKind::AddrInUse && requested == 0 => {}
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
                let url = format!("http://{address}");
                if same_store(&url, &identity) {
                    return Ok((launch_url(url), None));
                }
                return Err(
                    Error::new(ErrorCode::PortInUse, format!("Port {port} is in use."))
                        .with_hint("Choose another port with birka serve --port <port>."),
                );
            }
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                return Err(Error::library(
                    ErrorCode::Invalid,
                    "Permission to bind the web UI port was denied.",
                    e,
                )
                .with_hint("Choose an unprivileged port with birka serve --port 0."));
            }
            Err(e)
                if e.kind() == io::ErrorKind::AddrNotAvailable
                    || e.raw_os_error() == Some(rustix::io::Errno::AFNOSUPPORT.raw_os_error()) => {}
            Err(e) => return Err(socket_error(e)),
        }
    }
    let first = listeners
        .first()
        .ok_or_else(|| socket_error("no loopback address available"))?;
    let url = launch_url(format!("http://{}", first.local_addr()?));
    Ok((
        url,
        Some(Server {
            listeners,
            port,
            identity,
            store,
            project: project.map(str::to_owned),
        }),
    ))
}

fn socket_error(error: impl std::fmt::Display) -> Error {
    Error::library(
        ErrorCode::Internal,
        "Cannot serve the web UI on loopback.",
        error,
    )
}

fn same_store(url: &str, identity: &str) -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(1)))
        .build()
        .into();
    agent
        .head(format!("{url}/api/store"))
        .call()
        .is_ok_and(|response| {
            response.status() == StatusCode::NO_CONTENT
                && response
                    .headers()
                    .get(STORE_HEADER)
                    .is_some_and(|value| value == identity)
        })
}

async fn validate_host_and_set_headers(
    State(port): State<u16>,
    request: Request,
    next: Next,
) -> Response {
    let mut hosts = request.headers().get_all(header::HOST).iter();
    let valid = hosts
        .next()
        .and_then(|host| host.to_str().ok())
        .is_some_and(|host| {
            ["127.0.0.1", "[::1]", "localhost"].iter().any(|name| {
                host.eq_ignore_ascii_case(&format!("{name}:{port}"))
                    || port == 80 && host.eq_ignore_ascii_case(name)
            })
        })
        && hosts.next().is_none();
    let mut response = if valid {
        next.run(request).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    };
    response
        .headers_mut()
        .insert(header::CONTENT_SECURITY_POLICY, CSP);
    response
        .headers_mut()
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-cache"));
    response
}

impl Server {
    pub(super) fn run(self) -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(self.serve())
    }

    async fn serve(self) -> Result<()> {
        // Sample the token first: a commit racing startup will either be in the
        // initial snapshot or invalidate it on the next tick.
        let version = self.store.data_version()?;
        let (sender, changes) = tokio::sync::watch::channel(self.store.web_revision()?);
        let db = live::Database::new(self.store);
        let app = live::App {
            db: db.clone(),
            changes: changes.clone(),
            project: self.project,
            identity: self.identity,
        }
        .routes()
        .route("/", get(assets::index))
        .route("/index.html", get(assets::index))
        .route("/p/{*path}", get(assets::index))
        .route("/assets/{*path}", get(assets::asset))
        .layer(middleware::from_fn_with_state(
            self.port,
            validate_host_and_set_headers,
        ));
        let mut servers = tokio::task::JoinSet::new();
        for listener in self.listeners {
            let listener = tokio::net::TcpListener::from_std(listener)?;
            let router = app.clone();
            let mut changes = changes.clone();
            servers.spawn(async move {
                axum::serve(listener, router)
                    .with_graceful_shutdown(async move {
                        let _ = changes
                            .wait_for(|r| *r == birka_core::web::StoreRevision::SchemaChanged)
                            .await;
                    })
                    .await
            });
        }
        live::poll(db, version, sender).await?;
        // Let connected browsers read the terminal event. A stalled HTTP client
        // must not keep an obsolete server alive indefinitely.
        let _ = tokio::time::timeout(Duration::from_secs(2), servers.join_all()).await;
        Ok(())
    }
}
