// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::{Method, Next, Request, Response, StatusCode, middleware};
use laravel::prelude::*;
use serde_json::json;

use crate::config::license::License;
use crate::proprietary::services::licensing::manager;

/// Locks the application until a usable license is installed.
#[middleware]
pub async fn ensure_valid_license(request: Request, next: Next) -> laravel::Result<Response> {
    let managed_license = laravel::config().section::<License>().managed_license;
    if passes_through(&request, managed_license) || manager::ensure_usable().await? {
        return Ok(next.run(request).await);
    }

    if request.expects_json() || is(&request, &["api/*"]) {
        return Ok((
            StatusCode::LOCKED,
            Json(json!({
                "message": "Puppetflow is locked until a valid license is activated.",
                "license": manager::status().await?,
            })),
        )
            .into_response());
    }

    if managed_license {
        return Ok((
            StatusCode::LOCKED,
            "Puppetflow is locked until a valid license is provisioned by the instance operator.",
        )
            .into_response());
    }

    Ok(Redirect::to(laravel::url::to("/license")).into_response())
}

fn passes_through(request: &Request, managed_license: bool) -> bool {
    if !managed_license && is(request, &["license", "license/*"]) {
        return true;
    }
    if is(
        request,
        &["up", "build/*", "img/*", "images/*", "favicon.ico", "robots.txt"],
    ) {
        return true;
    }

    *request.method() == Method::GET && is(request, &["storage/*"])
}

/// Whether the path matches one of the patterns, where a trailing `*` matches anything.
fn is(request: &Request, patterns: &[&str]) -> bool {
    let path = request.path().trim_matches('/');

    patterns.iter().any(|pattern| match pattern.strip_suffix('*') {
        Some(prefix) => path.starts_with(prefix),
        None => path == *pattern,
    })
}
