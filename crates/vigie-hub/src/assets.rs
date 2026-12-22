//! Web interface embedded in the binary.

use axum::{
    http::{StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;

use crate::api::ApiError;

#[derive(RustEmbed)]
#[folder = "../../web/dist"]
#[allow_missing = true]
struct Dist;

const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; img-src 'self' data:; \
    object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

pub async fn serve(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") || path.starts_with("ws/") {
        return ApiError::new(StatusCode::NOT_FOUND, "unknown route").into_response();
    }
    // The same page renders `/`, `/admin` and everything below it.
    let page = matches!(path, "" | "admin") || path.starts_with("admin/");
    let Some(file) = Dist::get(if page { "index.html" } else { path }) else {
        return (StatusCode::NOT_FOUND, "Page not found").into_response();
    };
    // Vite puts a hash of the content in the names of the files in `assets/`.
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let headers = [
        (header::CONTENT_TYPE, file.metadata.mimetype()),
        (header::CACHE_CONTROL, cache),
        (header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "same-origin"),
    ];
    (headers, file.data).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn admin_addresses_can_be_opened_directly() {
        let status = async |path: &'static str| serve(Uri::from_static(path)).await.status();
        // 404 everywhere if the web interface was not built.
        let page = status("/admin").await;
        assert_eq!(status("/admin/services").await, page);
        assert_eq!(status("/admin/servers/vps-1.example").await, page);
        assert_eq!(status("/administrator").await, StatusCode::NOT_FOUND);
        assert_eq!(status("/api/unknown").await, StatusCode::NOT_FOUND);
    }
}
