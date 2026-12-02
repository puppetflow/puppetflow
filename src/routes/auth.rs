use laravel::prelude::*;

/// Guests only, except in safe mode.
pub fn guest(_route: &mut Router) {
    // GET    /login                           login                  Auth\LoginController@show  (mark the handler #[laravel::auth::page(login)])
    // POST   /login                           -                      Auth\LoginController@store  [Throttle::per_minute(10)]
    // GET    /auth/{provider}/redirect        social.redirect        Auth\SocialLoginController@redirect
    // GET    /auth/{provider}/callback        social.callback        Auth\SocialLoginController@callback
    // GET    /register                        register               Auth\RegisterController@show
    // POST   /register                        -                      Auth\RegisterController@store  [Throttle::per_minute(5)]
    // POST   /auth/email/challenge            email-auth.request     Auth\EmailAuthController@requestCode  [Throttle::per_minute(10)]
    // POST   /auth/email/verify               email-auth.verify      Auth\EmailAuthController@verify  [Throttle::per_minute(20)]
    // GET    /two-factor/challenge            two-factor.challenge   Auth\TwoFactorController@challenge
    // POST   /two-factor/challenge            -                      Auth\TwoFactorController@verify  [Throttle::per_minute(10)]
}

pub fn public(_route: &mut Router) {
    // GET    /auth/email/magic/{challenge}/{token}  email-auth.magic  Auth\EmailAuthController@magic  [Throttle::per_minute(20)]
}

pub fn authenticated(_route: &mut Router) {
    // POST   /logout                          logout                 Auth\LoginController@destroy
    // GET    /two-factor/setup                two-factor.setup       Auth\TwoFactorController@setup
    // POST   /two-factor/enable               two-factor.enable      Auth\TwoFactorController@enable
    // DELETE /two-factor/disable              two-factor.disable     Auth\TwoFactorController@disable
}
