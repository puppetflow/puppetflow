use laravel::http::middleware::Throttle;
use laravel::prelude::*;

use crate::http::handlers::auth::{email_auth, login, register, social, two_factor};

/// Guests only, except in safe mode.
pub fn guest(route: &mut Router) {
    route.get("/login", login::show);
    route.post("/login", login::store).middleware(Throttle::per_minute(10));
    route.get("/auth/{provider}/redirect", social::redirect);
    route.get("/auth/{provider}/callback", social::callback);
    route.get("/register", register::show);
    route
        .post("/register", register::store)
        .middleware(Throttle::per_minute(5));
    route
        .post("/auth/email/challenge", email_auth::request_code)
        .middleware(Throttle::per_minute(10));
    route
        .post("/auth/email/verify", email_auth::verify)
        .middleware(Throttle::per_minute(20));
    route.get("/two-factor/challenge", two_factor::challenge);
    route
        .post("/two-factor/challenge", two_factor::verify)
        .middleware(Throttle::per_minute(10));
}

pub fn public(route: &mut Router) {
    route
        .get("/auth/email/magic/{challenge}/{token}", email_auth::magic)
        .middleware(Throttle::per_minute(20));
}

pub fn authenticated(route: &mut Router) {
    route.post("/logout", login::destroy);
    route.get("/two-factor/setup", two_factor::setup);
    route.post("/two-factor/enable", two_factor::enable);
    route.delete("/two-factor/disable", two_factor::disable);
}
