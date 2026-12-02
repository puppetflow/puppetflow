use laravel::http::{Method, Next, Request, Response, StatusCode, header, middleware};

/// Turns Inertia's `409` + `X-Inertia-Redirect` for a redirect to a URL with a fragment back into
/// the plain redirect that PHP's Inertia adapter sends, which the bundled client follows.
#[middleware]
pub async fn keep_fragment_redirects(request: Request, next: Next) -> Response {
    let see_other = matches!(*request.method(), Method::PUT | Method::PATCH | Method::DELETE);
    let response = next.run(request).await;
    if response.status() != StatusCode::CONFLICT {
        return response;
    }

    let (mut parts, body) = response.into_http().into_parts();
    let Some(location) = parts.headers.remove("x-inertia-redirect") else {
        return Response::from_http(laravel::axum::http::Response::from_parts(parts, body));
    };
    parts.status = if see_other {
        StatusCode::SEE_OTHER
    } else {
        StatusCode::FOUND
    };
    parts.headers.insert(header::LOCATION, location);

    Response::from_http(laravel::axum::http::Response::from_parts(parts, body))
}
