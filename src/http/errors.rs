use laravel::http::{Request, StatusCode};
use laravel::inertia::props;
use laravel::prelude::*;
use serde_json::json;

use crate::config::puppetflow::Puppetflow;
use crate::http::flash::FlashMessage;

const ERROR_PAGE: &str = "Dashboard/ErrorPage";

const ERROR_PAGE_STATUSES: [u16; 4] = [403, 404, 500, 503];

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
/// replace with the debug page.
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
        _ => return response,
    };
    let is_html = response
        .headers()
        .get(laravel::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/html"));
    if !is_html {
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

    let (mut parts, _) = response.into_http().into_parts();
    parts.headers.remove(laravel::http::header::CONTENT_LENGTH);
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
