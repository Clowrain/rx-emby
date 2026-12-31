use axum::{
    body::Body,
    extract::Request,
    http::{header, Method, StatusCode},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../../web_ui/"]
struct WebUi;

pub(crate) async fn serve(request: Request) -> Response {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let path = request.uri().path();
    if path == "/api" || path.starts_with("/api/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let name = path.trim_start_matches('/');
    let file = if name.is_empty() || !name.contains('.') {
        "index.html"
    } else {
        name
    };
    let Some(asset) = WebUi::get(file) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = mime_guess::from_path(file).first_or_octet_stream();
    let length = asset.data.len();
    let body = if request.method() == Method::HEAD {
        Body::empty()
    } else {
        Body::from(asset.data)
    };
    (
        [
            (header::CONTENT_TYPE, mime.to_string()),
            (header::CONTENT_LENGTH, length.to_string()),
        ],
        body,
    )
        .into_response()
}

pub(crate) fn cover(name: &str) -> Option<(Vec<u8>, &'static str)> {
    let mime = mime_guess::from_path(name).first()?;
    let mime = match (mime.type_().as_str(), mime.subtype().as_str()) {
        ("image", "jpeg") => "image/jpeg",
        ("image", "png") => "image/png",
        ("image", "webp") => "image/webp",
        _ => return None,
    };
    Some((
        WebUi::get(&format!("covers/{name}"))?.data.into_owned(),
        mime,
    ))
}
