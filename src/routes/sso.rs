// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::middleware::PreventRequestForgery;
use laravel::prelude::*;

use crate::http::middleware::throttle;
use crate::proprietary::http::handlers::admin::sso as admin_sso;
use crate::proprietary::http::handlers::auth::sso;

pub fn public(route: &mut Router) {
    route.get("/sso/saml/login", sso::saml_redirect);
    route
        .post("/sso/saml/acs", sso::saml_acs)
        .without_middleware::<PreventRequestForgery>();
    route.get("/sso/saml/metadata", sso::saml_metadata);
    route
        .post("/sso/ldap/login", sso::ldap_login)
        .middleware(throttle(10));
}

pub fn authenticated(route: &mut Router) {
    route.get("/profile/sso/saml/link", sso::saml_link);
    route
        .post("/profile/sso/ldap/link", sso::ldap_link)
        .middleware(throttle(10));
    route.delete("/profile/sso/{type}", sso::unlink);
}

/// Under `/admin`, for instance administrators.
pub fn admin(route: &mut Router) {
    route.put("/server/sso/{type}", admin_sso::update);
    route.post("/server/sso/{type}/test", admin_sso::test);
    route.patch("/server/sso/{type}", admin_sso::toggle);
    route.delete("/server/sso/{type}", admin_sso::destroy);
}
