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

    let cache_control = cache_control(&response);
    let response = response
        .with_header("cache-control", cache_control)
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

/// `Cache-Control` as Symfony's `ResponseHeaderBag` sends it: `no-cache, private` by default, the
/// directives sorted by name, and `private` added unless the response says `public`, `private` or
/// `s-maxage`.
fn cache_control(response: &Response) -> String {
    let headers = response.headers();
    let mut directives: Vec<(String, Option<String>)> = headers
        .get_all(header::CACHE_CONTROL)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|directive| {
            let directive = directive.trim();
            if directive.is_empty() {
                return None;
            }
            let (name, value) = match directive.split_once('=') {
                Some((name, value)) => (name.trim(), Some(value.trim().trim_matches('"').to_owned())),
                None => (directive, None),
            };
            Some((name.to_ascii_lowercase(), value))
        })
        .collect();

    if directives.is_empty() {
        if headers.contains_key(header::LAST_MODIFIED) || headers.contains_key(header::EXPIRES) {
            return "private, must-revalidate".to_owned();
        }
        return "no-cache, private".to_owned();
    }

    directives.sort_by(|(left, _), (right, _)| left.cmp(right));
    directives.dedup_by(|(right, _), (left, _)| left == right);
    let mut value = directives
        .iter()
        .map(|(name, value)| match value {
            Some(value)
                if value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)) =>
            {
                format!("{name}={value}")
            }
            Some(value) => format!("{name}=\"{value}\""),
            None => name.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let has = |wanted: &str| directives.iter().any(|(name, _)| name == wanted);
    if !has("public") && !has("private") && !has("s-maxage") {
        value.push_str(", private");
    }

    value
}

/// `media-library/media/{mediaAsset}/preview`, the only page that may be framed.
fn is_media_preview(path: &str) -> bool {
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();

    matches!(segments.as_slice(), ["media-library", "media", asset, "preview"] if !asset.is_empty())
}
