use laravel::http::middleware::Throttle;
use laravel::prelude::*;

use crate::http::handlers::admin::{settings, users, workspaces};
use crate::proprietary::http::handlers::admin::whitelabel;

pub fn authenticated(route: &mut Router) {
    route.post("/leave-impersonate", users::leave_impersonate);
}

/// Under `/admin`, for instance administrators.
pub fn web(route: &mut Router) {
    route.delete("/users/bulk-delete", users::destroy_batch);
    route.get("/users", users::index);
    route.post("/users", users::store);
    route.put("/users/{user}", users::update);
    route.patch("/users/{user}", users::update);
    route.delete("/users/{user}", users::destroy);
    route.post(
        "/registration-requests/{registration_request}/approve",
        users::approve_registration_request,
    );
    route.delete(
        "/registration-requests/{registration_request}",
        users::reject_registration_request,
    );
    route.post("/users/{user}/impersonate", users::impersonate);
    route.get("/users-search", users::search);

    route.get("/workspaces", workspaces::index);
    route.post("/workspaces", workspaces::store);
    route.put("/workspaces/{workspace}", workspaces::update);
    route.delete("/workspaces/{workspace}", workspaces::destroy);
    route.put(
        "/workspaces/{workspace}/transfer-ownership",
        workspaces::transfer_ownership,
    );

    route.get("/server", settings::index);
    route.put("/server", settings::update);
    route
        .post("/server/magic-link/challenge", settings::request_magic_link_challenge)
        .middleware(Throttle::per_minute(10));
    route
        .put("/server/magic-link", settings::confirm_magic_link_challenge)
        .middleware(Throttle::per_minute(20));
    route.post("/server/license/ping", settings::ping_license);

    route.put("/server/branding", whitelabel::update);
    route.post("/server/branding/logo", whitelabel::upload_logo);
    route.delete("/server/branding/logo", whitelabel::destroy_logo);
    route.delete("/server/branding", whitelabel::reset);
}

/// Under `/admin`, only when the license isn't managed by the instance operator.
pub fn license(route: &mut Router) {
    route.post("/server/license", settings::upload_license);
    route.get("/server/license/download", settings::download_license);
    route.delete("/server/license", settings::delete_license);
}
