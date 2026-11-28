use std::{
    convert::Infallible,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{Query, RawQuery, State},
    http::{HeaderMap, StatusCode, header},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{get, head},
};
use birka::ErrorResponse;
use birka_core::{
    AssigneeFilter, Error, ErrorCode, LabelFilter, ListFilters, ListState, Result, Store,
    web::{ListScope, Snapshot, StoreRevision},
};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio_stream::{StreamExt, wrappers::WatchStream};

#[derive(Clone)]
pub(super) struct Database(Arc<Mutex<Store>>);

impl Database {
    pub(super) fn new(store: Store) -> Self {
        Self(Arc::new(Mutex::new(store)))
    }

    async fn read<T: Send + 'static>(
        &self,
        read: impl FnOnce(&Store) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let db = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let store = db
                .lock()
                .map_err(|_| Error::new(ErrorCode::Internal, "The Store reader stopped."))?;
            read(&store)
        })
        .await
        .map_err(|e| Error::library(ErrorCode::Internal, "Cannot read the Store.", e))?
    }
}

pub(super) async fn poll(
    db: Database,
    mut version: i64,
    changes: watch::Sender<StoreRevision>,
) -> Result<()> {
    let mut interval = tokio::time::interval(Duration::from_millis(250));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    while *changes.borrow() != StoreRevision::SchemaChanged {
        interval.tick().await;
        let next = db
            .read(move |store| {
                let current = store.data_version()?;
                if current == version {
                    Ok(None)
                } else {
                    Ok(Some((current, store.web_revision()?)))
                }
            })
            .await;
        match next {
            Ok(None) => {}
            Ok(Some((current, revision))) => {
                version = current;
                changes.send_if_modified(|old| std::mem::replace(old, revision) != revision);
            }
            Err(error) if error.code == ErrorCode::Busy => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[derive(Clone)]
pub(super) struct App {
    pub(super) db: Database,
    pub(super) changes: watch::Receiver<StoreRevision>,
    pub(super) project: Option<String>,
    pub(super) identity: String,
}

impl App {
    pub(super) fn routes(self) -> Router {
        Router::new()
            .route(
                "/api/store",
                head(|State(app): State<Self>| async move {
                    (
                        StatusCode::NO_CONTENT,
                        [(super::STORE_HEADER, app.identity)],
                    )
                }),
            )
            .route("/api/sidebar", get(sidebar))
            .route("/api/list", get(list))
            .route("/api/panel", get(panel))
            .route("/api/events", get(events))
            .with_state(self)
    }
}

#[derive(Deserialize)]
struct ProjectQuery {
    project: Option<String>,
}

async fn sidebar(
    State(app): State<App>,
    Query(query): Query<ProjectQuery>,
    headers: HeaderMap,
) -> Response {
    let project = query.project.or(app.project);
    let named = project.is_some();
    let view = app
        .db
        .read(move |store| store.web_sidebar(Path::new("."), project.as_deref()))
        .await;
    snapshot_response(&app.identity, &headers, "sidebar", named, view)
}

#[derive(Deserialize)]
struct ListQuery {
    project: Option<String>,
    #[serde(default)]
    loose: bool,
    tree: Option<i64>,
    around: Option<i64>,
    q: Option<String>,
    assignee: Option<String>,
    #[serde(default)]
    open: bool,
}

impl ListQuery {
    /// Axum's Query reads the scalar fields, but `label` may repeat in `raw`.
    fn filters(&self, raw: &str) -> ListFilters {
        ListFilters {
            search: self.q.clone(),
            labels: LabelFilter::AllOf(
                form_urlencoded::parse(raw.as_bytes())
                    .filter(|(key, _)| key == "label")
                    .map(|(_, value)| value.into_owned())
                    .collect(),
            ),
            // Every nonempty Actor name stays addressable, so empty means unassigned.
            assignee: match self.assignee.as_deref() {
                None => AssigneeFilter::Any,
                Some("") => AssigneeFilter::Unassigned,
                Some(name) => AssigneeFilter::Actor(name.to_owned()),
            },
            state: if self.open {
                ListState::Open
            } else {
                ListState::All
            },
        }
    }
}

async fn list(
    State(app): State<App>,
    Query(query): Query<ListQuery>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
) -> Response {
    let scope = match (query.loose, query.tree, query.around) {
        (false, None, None) => ListScope::All,
        (true, None, None) => ListScope::Loose,
        (false, Some(n @ 1..), None) => ListScope::Tree(n),
        (false, None, Some(n @ 1..)) => ListScope::Around(n),
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    let raw = raw.unwrap_or_default();
    let filters = query.filters(&raw);
    // Keep arbitrary filter text out of the ETag while validating this exact URL.
    let mut key = DefaultHasher::new();
    raw.hash(&mut key);
    let project = query.project.or(app.project);
    let named = project.is_some();
    let view = app
        .db
        .read(move |store| {
            store.web_issue_list(Path::new("."), project.as_deref(), scope, &filters)
        })
        .await;
    snapshot_response(
        &app.identity,
        &headers,
        &format!("list:{:x}", key.finish()),
        named,
        view,
    )
}

#[derive(Deserialize)]
struct PanelQuery {
    project: Option<String>,
    issue: i64,
}

async fn panel(
    State(app): State<App>,
    Query(query): Query<PanelQuery>,
    headers: HeaderMap,
) -> Response {
    if query.issue < 1 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let project = query.project.or(app.project);
    let named = project.is_some();
    let view = app
        .db
        .read(move |store| store.web_issue_panel(Path::new("."), project.as_deref(), query.issue))
        .await;
    snapshot_response(
        &app.identity,
        &headers,
        &format!("panel:{}", query.issue),
        named,
        view,
    )
}

fn snapshot_response<T: Serialize>(
    identity: &str,
    headers: &HeaderMap,
    region: &str,
    named: bool,
    view: Result<Snapshot<T>>,
) -> Response {
    let view = match view {
        Ok(view) => view,
        Err(error) => {
            let status = match error.code {
                ErrorCode::Busy => StatusCode::SERVICE_UNAVAILABLE,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            return (status, Json(ErrorResponse { error: &error })).into_response();
        }
    };
    let tag = format!(
        "\"{identity}:{region}:{}:{}\"",
        view.project.as_deref().unwrap_or_default(),
        view.seq
    );
    let unchanged = headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|tags| tags.split(','))
        .map(str::trim)
        .any(|t| t == "*" || t.strip_prefix("W/").unwrap_or(t) == tag);
    let response = if named && view.project.is_none() {
        (StatusCode::NOT_FOUND, Json(view)).into_response()
    } else if unchanged {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        Json(view).into_response()
    };
    (
        [
            (header::ETAG.as_str(), tag),
            (super::STORE_HEADER, identity.to_owned()),
        ],
        response,
    )
        .into_response()
}

async fn events(State(app): State<App>) -> Response {
    let stream = WatchStream::new(app.changes).map(|revision| {
        Ok::<_, Infallible>(match revision {
            StoreRevision::Seq(seq) => Event::default().id(seq.to_string()).data(seq.to_string()),
            StoreRevision::SchemaChanged => {
                Event::default().event("schema_changed").data("restart")
            }
        })
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}
