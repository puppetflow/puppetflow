use laravel::prelude::*;

use crate::http::middleware::throttle;
use crate::proprietary::http::handlers::licensing::license_launcher;

/// Only when the license isn't managed by the instance operator.
pub fn web(route: &mut Router) {
    route.get("/license", license_launcher::show);
    route.post("/license", license_launcher::store);
    route
        .post("/license/community", license_launcher::request_community_license)
        .middleware(throttle(5));
}
