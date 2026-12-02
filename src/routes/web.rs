use laravel::auth::RedirectIfAuthenticated;
use laravel::http::{MiddlewareGroup, StatusCode};
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::http::middleware::{authenticate, ensure_admin, ensure_workspace_access};
use crate::routes::{
    RouteSettings, account, admin, ai_models, auth, data_tables, flows, integrations, library, licensing, mailboxes,
    mcp, media, notification_channels, public_api, runs, snippets, sso, variables, workspaces,
};

pub fn routes(route: &mut Router, settings: RouteSettings) {
    mcp::public(route);
    if !settings.managed_license {
        licensing::web(route);
    }

    route.middleware(guest(settings)).group(auth::guest);
    auth::public(route);
    account::public(route);
    sso::public(route);

    route.middleware(authenticate).group(|route| {
        auth::authenticated(route);
        admin::authenticated(route);
        sso::authenticated(route);
    });

    route
        .middleware(authenticate)
        .middleware(ensure_workspace_access)
        .group(|route| {
            account::web(route);
            data_tables::web(route);
            media::web(route);
            library::web(route);
            flows::web(route);
            runs::web(route);
            variables::web(route);
            ai_models::web(route);
            mcp::web(route);
            notification_channels::web(route);
            integrations::web(route);
            mailboxes::web(route);
            snippets::web(route);
            workspaces::web(route);
            public_api::web(route);

            route.prefix("/admin").middleware(ensure_admin).group(|route| {
                admin::web(route);
                if !settings.managed_license {
                    admin::license(route);
                }
                sso::admin(route);
            });
        });

    route.fallback(async || {
        (
            StatusCode::NOT_FOUND,
            inertia::render("Dashboard/ErrorPage", props! { status => 404 }),
        )
    });
}

/// Pages only guests see. Safe mode signs every visitor in, so it has no guest pages to protect.
fn guest(settings: RouteSettings) -> MiddlewareGroup {
    if settings.safe_mode {
        MiddlewareGroup::new()
    } else {
        MiddlewareGroup::new().with(RedirectIfAuthenticated)
    }
}

pub fn health(route: &mut Router) {
    route.get("/up", crate::http::handlers::health::show);
}
