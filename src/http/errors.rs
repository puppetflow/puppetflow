use std::sync::OnceLock;

use indexmap::IndexMap;
use laravel::axum::extract::OriginalUri;
use laravel::config::filesystems::DiskConfig;
use laravel::http::{Method, Next, Request, StatusCode, header, middleware};
use laravel::inertia::props;
use laravel::prelude::*;
use laravel::routing::RouteTable;
use serde_json::json;

use crate::config::puppetflow::Puppetflow;
use crate::http::flash::FlashMessage;

const ERROR_PAGE: &str = "Dashboard/ErrorPage";

const ERROR_PAGE_STATUSES: [u16; 4] = [403, 404, 500, 503];

/// PHP's `Router::$verbs`, in the order a `405` lists the methods a URI supports.
const VERBS: [Method; 7] = [
    Method::GET,
    Method::HEAD,
    Method::POST,
    Method::PUT,
    Method::PATCH,
    Method::DELETE,
    Method::OPTIONS,
];

/// A path no route matches, so that the fallback answers it.
const FALLBACK_PATH: &str = "/__fallback__";

/// The methods of the routes at each URI, without the fallbacks.
static ROUTE_METHODS: OnceLock<matchit::Router<Vec<Method>>> = OnceLock::new();

/// PHP's `MethodNotAllowedHttpException` for a URI that only routes of other methods match.
#[derive(Debug, thiserror::Error)]
#[error("The {method} method is not supported for route {path}. Supported methods: {allowed}.")]
struct MethodNotAllowed {
    method: Method,
    path: String,
    allowed: String,
}

/// Index the application's routes for [`answer_other_methods`].
pub fn remember_routes(routes: &RouteTable) {
    let mut by_uri: IndexMap<&str, Vec<Method>> = IndexMap::new();
    for route in routes
        .iter()
        .filter(|route| route.domain.is_none() && !route.uri.ends_with("{fallback}"))
    {
        let methods = by_uri.entry(route.uri.as_str()).or_default();
        for method in &route.methods {
            if method == "ANY" {
                methods.extend(VERBS.iter().cloned());
            } else if let Ok(method) = Method::from_bytes(method.as_bytes()) {
                methods.push(method);
            }
        }
    }

    let mut index = matchit::Router::new();
    for (uri, methods) in by_uri {
        if let Err(error) = index.insert(uri, methods) {
            tracing::warn!("route `{uri}` can't be indexed for method fallbacks: {error}");
        }
    }
    let _ = ROUTE_METHODS.set(index);
}

/// PHP's fallback is a `GET` route of every URI, so a `GET` or `HEAD` request of a URI that only
/// routes of other methods match gets the fallback, and every other method a `405` that lists
/// `GET` and `HEAD` with the methods of the URI's routes, before any route middleware runs.
#[middleware]
pub async fn answer_other_methods(request: Request, next: Next) -> laravel::Result<Response> {
    let Some(routes) = ROUTE_METHODS.get() else {
        return Ok(next.run(request).await);
    };
    let method = request.method().clone();
    let methods = routes
        .at(request.path())
        .map(|matched| matched.value.as_slice())
        .unwrap_or_default();
    let accepts = |verb: &Method| methods.contains(verb) || (*verb == Method::HEAD && methods.contains(&Method::GET));
    if accepts(&method) || serves_storage(request.path()) {
        return Ok(next.run(request).await);
    }
    if method == Method::GET || method == Method::HEAD {
        if methods.is_empty() || routes.at(FALLBACK_PATH).is_ok() {
            return Ok(next.run(request).await);
        }
        return Ok(next.run(to_fallback(request)).await);
    }

    let allowed: Vec<&str> = VERBS
        .iter()
        .filter(|verb| **verb != method && (accepts(verb) || **verb == Method::GET || **verb == Method::HEAD))
        .map(Method::as_str)
        .collect();
    if method == Method::OPTIONS {
        return Ok((
            [
                (header::ALLOW, allowed.join(",")),
                (header::CONTENT_TYPE, "text/html; charset=utf-8".to_owned()),
            ],
            "",
        )
            .into_response());
    }

    let path = request.path().trim_matches('/');
    let allowed = allowed.join(", ");
    Err(laravel::Error::new(
        StatusCode::METHOD_NOT_ALLOWED,
        MethodNotAllowed {
            method,
            path: if path.is_empty() { "/" } else { path }.to_owned(),
            allowed: allowed.clone(),
        },
    )
    .with_header(header::ALLOW, allowed))
}

/// The request, routed to the fallback while its handlers and middleware still see its own URI.
fn to_fallback(request: Request) -> Request {
    let mut request = request.into_http();
    let original = request.uri().clone();
    let fallback = match original.query() {
        Some(query) => format!("{FALLBACK_PATH}?{query}"),
        None => FALLBACK_PATH.to_owned(),
    };
    request.extensions_mut().get_or_insert_with(|| OriginalUri(original));
    if let Ok(fallback) = fallback.parse() {
        *request.uri_mut() = fallback;
    }

    Request::from_http(request)
}

/// Whether the framework serves a local disk's files at the path, ahead of the fallback.
fn serves_storage(path: &str) -> bool {
    laravel::config().filesystems.disks.values().any(|disk| {
        let DiskConfig::Local(local) = disk else {
            return false;
        };
        local
            .mount
            .as_deref()
            .and_then(|mount| path.strip_prefix(mount))
            .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// A production run refused because the subscription cycle's run quota is used up.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct RunQuotaExceeded(pub String);

/// A `{{variable}}` that the user triggering a run can't resolve.
#[derive(Debug, thiserror::Error)]
#[error("Variable '{key}' is missing or unavailable to the user triggering this run.")]
pub struct UnresolvedVariable {
    pub key: String,
}

/// PHP's `AuthorizationException` raised while starting or bootstrapping a run.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct RunUnauthorized(pub String);

impl RunUnauthorized {
    pub fn error(message: impl Into<String>) -> laravel::Error {
        laravel::Error::new(StatusCode::FORBIDDEN, Self(message.into()))
    }

    /// A policy denial from `authorize`, keeping its status and message.
    pub fn denied(denial: laravel::Result<()>) -> laravel::Error {
        match denial {
            Err(error) => laravel::Error::new(error.status(), Self(error.to_string())),
            Ok(()) => Self::error("This action is unauthorized."),
        }
    }
}

pub fn render_run_quota_exceeded(error: &RunQuotaExceeded, request: &Request, _: StatusCode) -> Option<Response> {
    Some(message_or_back(
        request,
        StatusCode::TOO_MANY_REQUESTS,
        error.to_string(),
    ))
}

pub fn render_unresolved_variable(error: &UnresolvedVariable, request: &Request, _: StatusCode) -> Option<Response> {
    Some(message_or_back(
        request,
        StatusCode::UNPROCESSABLE_ENTITY,
        error.to_string(),
    ))
}

/// Renders 403, 404, 500 and 503 errors of browser requests with the dashboard's error page.
pub fn render_error_page(response: Response, error: &laravel::Error, request: &Request) -> Response {
    let status = response.status();
    if status == StatusCode::PAYLOAD_TOO_LARGE && is_post_too_large(error) {
        return message_or_back(request, status, post_too_large_message());
    }
    if request.expects_json() {
        return without_reason_message(response, error);
    }
    if request.session().is_err() || !ERROR_PAGE_STATUSES.contains(&status.as_u16()) {
        return minimal_page(response, error);
    }
    let Some(inertia) = request.inertia() else {
        return minimal_page(response, error);
    };

    (status, inertia.render(ERROR_PAGE, props! { status => status.as_u16() })).into_response()
}

/// Laravel's `errors::minimal` views, for the statuses that have one and a server failure doesn't
/// replace with the debug page, and Symfony's page for the other client errors.
fn minimal_page(response: Response, error: &laravel::Error) -> Response {
    let status = response.status();
    let title = match status.as_u16() {
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        419 => "Page Expired",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ if status.is_client_error() && !laravel::config().app.debug && is_html(&response) => {
            return exception_page(response);
        }
        _ => return response,
    };
    if !is_html(&response) {
        return response;
    }

    let message = match status {
        StatusCode::FORBIDDEN => {
            let message = error.to_string();
            if message.is_empty() || message == title {
                title.to_owned()
            } else {
                escape_html(&message)
            }
        }
        _ => title.to_owned(),
    };
    let page = include_str!("error_page.html")
        .replace("__TITLE__", title)
        .replace("__CODE__", status.as_str())
        .replace("__MESSAGE__", &message);

    with_page(response, page)
}

/// Symfony's page for an HTTP error without a Laravel view, such as a `405`, outside debug mode.
fn exception_page(response: Response) -> Response {
    let status = response.status();
    let reason = match status.as_u16() {
        413 => "Content Too Large",
        422 => "Unprocessable Content",
        _ => status.canonical_reason().unwrap_or_default(),
    };
    let page = include_str!("exception_page.html")
        .replace("__STATUS_TEXT__", &escape_html(reason))
        .replace("__CODE__", status.as_str());

    with_page(response, page)
}

fn is_html(response: &Response) -> bool {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/html"))
}

fn with_page(response: Response, page: String) -> Response {
    let (mut parts, _) = response.into_http().into_parts();
    parts.headers.remove(header::CONTENT_LENGTH);
    let body = page.into_response().into_http().into_body();
    Response::from_http(laravel::axum::http::Response::from_parts(parts, body))
}

/// PHP's `e()`: `htmlspecialchars` with quotes, as Blade prints a value.
pub(crate) fn escape_html(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#039;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// A bare `abort(status)` answers JSON clients with an empty message rather than the status's reason.
fn without_reason_message(response: Response, error: &laravel::Error) -> Response {
    let status = response.status();
    let reason = match status.as_u16() {
        413 => Some("Content Too Large"),
        419 | 429 => None,
        422 => Some("Unprocessable Content"),
        400..=499 => status.canonical_reason(),
        _ => None,
    };
    if reason.is_none_or(|reason| error.to_string() != reason) {
        return response;
    }

    let (mut parts, _) = response.into_http().into_parts();
    parts.headers.remove(laravel::http::header::CONTENT_LENGTH);
    let body = Json(json!({ "message": "" })).into_response().into_http().into_body();
    Response::from_http(laravel::axum::http::Response::from_parts(parts, body))
}

/// The framework's body limits, PHP's `PostTooLargeException`, as opposed to an application's own `413`.
fn is_post_too_large(error: &laravel::Error) -> bool {
    error
        .chain()
        .last()
        .is_some_and(|cause| cause.to_string() == "The POST data is too large.")
}

fn post_too_large_message() -> String {
    format!(
        "The upload request exceeds the PHP post_max_size limit of {}.",
        max_request_bytes(&laravel::config().section::<Puppetflow>().media)
    )
}

/// The largest request body: twenty files of the largest upload, plus a megabyte for the form.
pub fn max_request_bytes(media: &crate::config::puppetflow::Media) -> usize {
    usize::try_from(media.max_upload_bytes)
        .unwrap_or_default()
        .saturating_mul(20)
        .saturating_add(1_048_576)
}

fn message_or_back(request: &Request, status: StatusCode, message: String) -> Response {
    if request.expects_json() {
        return (status, Json(json!({ "message": message }))).into_response();
    }

    Redirect::back().with_error(message).into_response()
}
