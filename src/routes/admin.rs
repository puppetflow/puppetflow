use laravel::prelude::*;

pub fn authenticated(_route: &mut Router) {
    // POST   /leave-impersonate                               impersonate.leave                          Admin\UserController@leaveImpersonate
}

/// Under `/admin`, for instance administrators.
pub fn web(_route: &mut Router) {
    // DELETE /users/bulk-delete                               admin.users.bulk-delete                    Admin\UserController@destroyBatch
    // GET    /users                                           admin.users.index                          Admin\UserController@index
    // POST   /users                                           admin.users.store                          Admin\UserController@store
    // PUT|PATCH /users/{user}                                 admin.users.update                         Admin\UserController@update
    // DELETE /users/{user}                                    admin.users.destroy                        Admin\UserController@destroy
    // POST   /registration-requests/{registrationRequest}/approve  admin.registration-requests.approve  Admin\UserController@approveRegistrationRequest
    // DELETE /registration-requests/{registrationRequest}     admin.registration-requests.reject         Admin\UserController@rejectRegistrationRequest
    // POST   /users/{user}/impersonate                        admin.users.impersonate                    Admin\UserController@impersonate
    // GET    /users-search                                    admin.users.search                         Admin\UserController@search
    // GET    /workspaces                                      admin.workspaces                           Admin\WorkspaceController@index
    // POST   /workspaces                                      admin.workspaces.store                     Admin\WorkspaceController@store
    // PUT    /workspaces/{workspace}                          admin.workspaces.update                    Admin\WorkspaceController@update
    // DELETE /workspaces/{workspace}                          admin.workspaces.destroy                   Admin\WorkspaceController@destroy
    // PUT    /workspaces/{workspace}/transfer-ownership       admin.workspaces.transfer-ownership        Admin\WorkspaceController@transferOwnership
    // GET    /server                                          admin.server                               Admin\SettingsController@index
    // PUT    /server                                          admin.server.update                        Admin\SettingsController@update
    // POST   /server/magic-link/challenge                     admin.server.magic-link.challenge          Admin\SettingsController@requestMagicLinkChallenge  [Throttle::per_minute(10)]
    // PUT    /server/magic-link                               admin.server.magic-link.confirm            Admin\SettingsController@confirmMagicLinkChallenge  [Throttle::per_minute(20)]
    // POST   /server/license/ping                             admin.server.license.ping                  Admin\SettingsController@pingLicense
    // PUT    /server/branding                                 admin.server.branding.update               Admin\WhitelabelController@update (proprietary)
    // POST   /server/branding/logo                            admin.server.branding.logo.upload          Admin\WhitelabelController@uploadLogo (proprietary)
    // DELETE /server/branding/logo                            admin.server.branding.logo.destroy         Admin\WhitelabelController@destroyLogo (proprietary)
    // DELETE /server/branding                                 admin.server.branding.reset                Admin\WhitelabelController@reset (proprietary)
}

/// Under `/admin`, only when the license isn't managed by the instance operator.
pub fn license(_route: &mut Router) {
    // POST   /server/license                                  admin.server.license.upload                Admin\SettingsController@uploadLicense
    // GET    /server/license/download                         admin.server.license.download              Admin\SettingsController@downloadLicense
    // DELETE /server/license                                  admin.server.license.delete                Admin\SettingsController@deleteLicense
}
