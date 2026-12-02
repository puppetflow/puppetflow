use laravel::prelude::*;

use crate::http::handlers::account::{api_keys, profile, upload};
use crate::http::handlers::dashboard;

pub fn public(route: &mut Router) {
    route.get("/uploads/{*path}", upload::show);
}

pub fn web(route: &mut Router) {
    route.get("/", dashboard::show);
    route.get("/profile", profile::show);
    route.put("/profile", profile::update);
    route.patch("/profile/preference", profile::update_preference);
    route.patch("/profile/onboarding", profile::update_onboarding);
    route.delete("/profile/onboarding", profile::reset_onboarding);
    route.put("/profile/password", profile::update_password);
    route.put("/profile/icon", profile::update_icon);
    route.post("/profile/avatar", profile::update_avatar);
    route.delete("/profile/avatar", profile::destroy_avatar);
    route.post("/api-keys", api_keys::store);
    route.delete("/api-keys/{api_key}", api_keys::destroy);
}
