use laravel::http::{Next, Request, Response, header, middleware};

#[middleware]
pub async fn add_security_headers(request: Request, next: Next) -> Response {
    let previews_media = is_media_preview(request.path());
    let secure = request.is_secure();

    let response = next.run(request).await;

    let pdf_preview = previews_media
        && response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.to_ascii_lowercase().starts_with("application/pdf"));

    let response = response
        .with_header(
            "content-security-policy",
            if pdf_preview {
                "frame-ancestors 'self'"
            } else {
                "base-uri 'self'; frame-ancestors 'none'; object-src 'none'"
            },
        )
        .with_header("permissions-policy", "camera=(), geolocation=(), microphone=()")
        .with_header("referrer-policy", "strict-origin-when-cross-origin")
        .with_header("x-content-type-options", "nosniff")
        .with_header("x-frame-options", if pdf_preview { "SAMEORIGIN" } else { "DENY" });

    if secure && laravel::config().app.env.is_production() {
        return response.with_header("strict-transport-security", "max-age=31536000");
    }

    response
}

/// `media-library/media/{mediaAsset}/preview`, the only page that may be framed.
fn is_media_preview(path: &str) -> bool {
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();

    matches!(segments.as_slice(), ["media-library", "media", asset, "preview"] if !asset.is_empty())
}
