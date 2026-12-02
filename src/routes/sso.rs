// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::prelude::*;

pub fn public(_route: &mut Router) {
    // GET    /sso/saml/login                 sso.saml.login           Auth\SsoAuthController@samlRedirect
    // POST   /sso/saml/acs                   sso.saml.acs             Auth\SsoAuthController@samlAcs
    // GET    /sso/saml/metadata              sso.saml.metadata        Auth\SsoAuthController@samlMetadata
    // POST   /sso/ldap/login                 sso.ldap.login           Auth\SsoAuthController@ldapLogin  [Throttle::per_minute(10)]
}

pub fn authenticated(_route: &mut Router) {
    // GET    /profile/sso/saml/link          profile.sso.saml.link    Auth\SsoAuthController@samlLink
    // POST   /profile/sso/ldap/link          profile.sso.ldap.link    Auth\SsoAuthController@ldapLink  [Throttle::per_minute(10)]
    // DELETE /profile/sso/{type}             profile.sso.unlink       Auth\SsoAuthController@unlink
}

/// Under `/admin`, for instance administrators.
pub fn admin(_route: &mut Router) {
    // PUT    /server/sso/{type}              admin.server.sso.update  Admin\SsoController@update
    // POST   /server/sso/{type}/test         admin.server.sso.test    Admin\SsoController@test
    // PATCH  /server/sso/{type}              admin.server.sso.toggle  Admin\SsoController@toggle
    // DELETE /server/sso/{type}              admin.server.sso.destroy Admin\SsoController@destroy
}
