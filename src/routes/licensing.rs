use laravel::prelude::*;

/// Only when the license isn't managed by the instance operator.
pub fn web(_route: &mut Router) {
    // GET    /license                    license.launcher            Licensing\LicenseLauncherController@show
    // POST   /license                    license.import              Licensing\LicenseLauncherController@store
    // POST   /license/community          license.community.request   Licensing\LicenseLauncherController@requestCommunityLicense  [Throttle::per_minute(5)]
}
