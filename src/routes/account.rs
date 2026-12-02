use laravel::prelude::*;

pub fn public(_route: &mut Router) {
    // GET    /uploads/{*path}            uploads.show               UploadController (invokable)
}

pub fn web(_route: &mut Router) {
    // GET    /                           dashboard                  DashboardController (invokable)
    // GET    /profile                    profile                    User\ProfileController@show
    // PUT    /profile                    profile.update             User\ProfileController@update
    // PATCH  /profile/preference         profile.preference         User\ProfileController@updatePreference
    // PATCH  /profile/onboarding         profile.onboarding         User\ProfileController@updateOnboarding
    // DELETE /profile/onboarding         profile.onboarding.reset   User\ProfileController@resetOnboarding
    // PUT    /profile/password           profile.password           User\ProfileController@updatePassword
    // PUT    /profile/icon               profile.icon               User\ProfileController@updateIcon
    // POST   /profile/avatar             profile.avatar             User\ProfileController@updateAvatar
    // DELETE /profile/avatar             profile.avatar.destroy     User\ProfileController@destroyAvatar
    // POST   /api-keys                   api-keys.store             User\ApiKeyController@store
    // DELETE /api-keys/{apiKey}          api-keys.destroy           User\ApiKeyController@destroy
}
