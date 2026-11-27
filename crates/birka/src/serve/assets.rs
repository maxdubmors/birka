use axum::{
    body::Body,
    extract::Path,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[cfg_attr(web_bundle, folder = "web-dist/")]
#[cfg_attr(not(web_bundle), folder = "web-placeholder/")]
struct Web;

fn file(path: &str, cache: &'static str) -> Response {
    let Some(file) = Web::get(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [
            (header::CONTENT_TYPE, file.metadata.mimetype()),
            (header::CACHE_CONTROL, cache),
        ],
        Body::from(file.data),
    )
        .into_response()
}

pub(super) async fn index() -> Response {
    file("index.html", "no-cache")
}

pub(super) async fn asset(Path(path): Path<String>) -> Response {
    file(&format!("assets/{path}"), "immutable, max-age=31536000")
}
