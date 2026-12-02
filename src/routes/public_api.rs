use laravel::prelude::*;

pub fn web(_route: &mut Router) {
    // GET    /api/docs                       api.docs         Api\ApiDocController@ui
    // GET    /api/docs/openapi.json          api.docs.spec    Api\ApiDocController@spec
}

/// Under `/api/v1`, authenticated by API key (`Auth<User>` / `Authenticated<User>` work as usual).
pub fn api(_route: &mut Router) {
    // GET    /flows/search                                         api.v1.flows.search                          Api\FlowSearchApiController@flows
    // GET    /users                                                api.v1.users.index                           Api\UserApiController@index
    // POST   /users                                                api.v1.users.store                           Api\UserApiController@store
    // GET    /users/{user}                                         api.v1.users.show                            Api\UserApiController@show
    // PUT|PATCH /users/{user}                                      api.v1.users.update                          Api\UserApiController@update
    // POST   /users/{user}/login-link                              api.v1.users.login-link                      Api\UserApiController@loginLink
    // GET    /workspaces                                           api.v1.workspaces.index                      Api\WorkspaceApiController@index
    // POST   /workspaces                                           api.v1.workspaces.store                      Api\WorkspaceApiController@store
    // GET    /workspaces/{workspace}                               api.v1.workspaces.show                       Api\WorkspaceApiController@show
    // PUT|PATCH /workspaces/{workspace}                            api.v1.workspaces.update                     Api\WorkspaceApiController@update
    // GET    /workspaces/{workspace}/teams                         api.v1.workspaces.teams.index                Api\TeamApiController@index
    // POST   /workspaces/{workspace}/teams                         api.v1.workspaces.teams.store                Api\TeamApiController@store
    // GET    /workspaces/{workspace}/members                       api.v1.workspaces.members.index              Api\WorkspaceMemberApiController@index
    // POST   /workspaces/{workspace}/members                       api.v1.workspaces.members.store              Api\WorkspaceMemberApiController@store
    // GET    /workspaces/{workspace}/members/{member}              api.v1.workspaces.members.show               Api\WorkspaceMemberApiController@show
    // PUT|PATCH /workspaces/{workspace}/members/{member}           api.v1.workspaces.members.update             Api\WorkspaceMemberApiController@update
    // DELETE /workspaces/{workspace}/members/{member}              api.v1.workspaces.members.destroy            Api\WorkspaceMemberApiController@destroy
    // GET    /teams/{team}                                         api.v1.teams.show                            Api\TeamApiController@show
    // PUT|PATCH /teams/{team}                                      api.v1.teams.update                          Api\TeamApiController@update
    // POST   /teams/{team}/members                                 api.v1.teams.members.add                     Api\TeamApiController@addMembers
    // PUT    /teams/{team}/members                                 api.v1.teams.members.replace                 Api\TeamApiController@replaceMembers
    // PUT    /workspaces/{workspace}/members/{member}/teams        api.v1.workspaces.members.teams.replace      Api\TeamApiController@setMemberTeams
    // GET    /workspaces/{workspace}/data-tables                   api.v1.workspaces.data-tables.index          Api\DataTableApiController@index
    // POST   /workspaces/{workspace}/data-tables                   api.v1.workspaces.data-tables.store          Api\DataTableApiController@store
    // GET    /data-tables/{dataTable}                              api.v1.data-tables.show                      Api\DataTableApiController@show
    // PUT|PATCH /data-tables/{dataTable}                           api.v1.data-tables.update                    Api\DataTableApiController@update
    // DELETE /data-tables/{dataTable}                              api.v1.data-tables.destroy                   Api\DataTableApiController@destroy
    // GET    /data-tables/{dataTable}/columns                      api.v1.data-tables.columns.index             Api\DataTableColumnApiController@index
    // POST   /data-tables/{dataTable}/columns                      api.v1.data-tables.columns.store             Api\DataTableColumnApiController@store
    // PUT    /data-tables/{dataTable}/columns/reorder              api.v1.data-tables.columns.reorder           Api\DataTableColumnApiController@reorder
    // GET    /data-tables/{dataTable}/columns/{column}             api.v1.data-tables.columns.show              Api\DataTableColumnApiController@show
    // PUT|PATCH /data-tables/{dataTable}/columns/{column}          api.v1.data-tables.columns.update            Api\DataTableColumnApiController@update
    // DELETE /data-tables/{dataTable}/columns/{column}             api.v1.data-tables.columns.destroy           Api\DataTableColumnApiController@destroy
    // GET    /data-tables/{dataTable}/rows                         api.v1.data-tables.rows.index                Api\DataTableRowApiController@index
    // POST   /data-tables/{dataTable}/rows                         api.v1.data-tables.rows.store                Api\DataTableRowApiController@store
    // PATCH  /data-tables/{dataTable}/rows                         api.v1.data-tables.rows.update-filtered      Api\DataTableRowApiController@updateFiltered
    // DELETE /data-tables/{dataTable}/rows                         api.v1.data-tables.rows.destroy-filtered     Api\DataTableRowApiController@destroyFiltered
    // POST   /data-tables/{dataTable}/rows/bulk                    api.v1.data-tables.rows.store-bulk           Api\DataTableRowApiController@storeBulk
    // POST   /data-tables/{dataTable}/rows/upsert                  api.v1.data-tables.rows.upsert               Api\DataTableRowApiController@upsert
    // GET    /data-tables/{dataTable}/rows/{row}                   api.v1.data-tables.rows.show                 Api\DataTableRowApiController@show
    // PUT|PATCH /data-tables/{dataTable}/rows/{row}                api.v1.data-tables.rows.update               Api\DataTableRowApiController@update
    // DELETE /data-tables/{dataTable}/rows/{row}                   api.v1.data-tables.rows.destroy              Api\DataTableRowApiController@destroy
    // GET    /workspaces/{workspace}/media                         api.v1.workspaces.media.index                Api\MediaAssetApiController@index
    // POST   /workspaces/{workspace}/media                         api.v1.workspaces.media.store                Api\MediaAssetApiController@store
    // POST   /workspaces/{workspace}/media/batch-delete            api.v1.workspaces.media.destroy-batch        Api\MediaAssetApiController@destroyBatch
    // GET    /workspaces/{workspace}/media-folders                 api.v1.workspaces.media-folders.index        Api\MediaFolderApiController@index
    // POST   /workspaces/{workspace}/media-folders                 api.v1.workspaces.media-folders.store        Api\MediaFolderApiController@store
    // GET    /media/{media}                                        api.v1.media.show                            Api\MediaAssetApiController@show
    // PATCH  /media/{media}                                        api.v1.media.update                          Api\MediaAssetApiController@update
    // DELETE /media/{media}                                        api.v1.media.destroy                         Api\MediaAssetApiController@destroy
    // GET    /media/{media}/content                                api.v1.media.content                         Api\MediaAssetApiController@content
    // PATCH  /media/{media}/content                                api.v1.media.content.update                  Api\MediaAssetApiController@updateContent
    // GET    /media/{media}/download                               api.v1.media.download                        Api\MediaAssetApiController@download
    // GET    /media/{media}/thumbnail                              api.v1.media.thumbnail                       Api\MediaAssetApiController@thumbnail
    // GET    /media-folders/{folder}                               api.v1.media-folders.show                    Api\MediaFolderApiController@show
    // PATCH  /media-folders/{folder}                               api.v1.media-folders.update                  Api\MediaFolderApiController@update
    // DELETE /media-folders/{folder}                               api.v1.media-folders.destroy                 Api\MediaFolderApiController@destroy
    // GET    /flows                                                api.v1.flows.index                           Api\FlowSearchApiController@flows
    // GET    /folders                                              api.v1.folders.index                         Api\FlowSearchApiController@folders
    // GET    /runs/search                                          api.v1.runs.search                           Api\FlowSearchApiController@searchRuns
    // GET    /flows/{id}                                           api.v1.flows.show                            Api\FlowSearchApiController@show
    // POST   /flows/{id}/trigger                                   api.v1.flows.trigger                         Api\FlowApiController@trigger
    // GET    /flows/{id}/versions                                  api.v1.flows.versions.index                  Api\FlowVersionApiController@index
    // GET    /flows/{id}/versions/{version}                        api.v1.flows.versions.show                   Api\FlowVersionApiController@show  (version: digits only, else 404)
    // POST   /flows/{id}/versions/{version}/restore                api.v1.flows.versions.restore                Api\FlowVersionApiController@restore  (version: digits only, else 404)
    // GET    /flows/{id}/runs                                      api.v1.flows.runs.index                      Api\RunApiController@index
    // GET    /flows/{id}/runs/search                               api.v1.flows.runs.search                     Api\FlowSearchApiController@runs
    // GET    /flows/{id}/runs/{run}                                api.v1.flows.runs.show                       Api\RunApiController@show
    // GET    /flows/{id}/runs/{run}/result                         api.v1.flows.runs.result                     Api\RunApiController@result
    // GET    /flows/{id}/runs/{run}/sniff-bodies/{captureId}       api.v1.flows.runs.sniff-body                 Api\RunApiController@sniffBody  (captureId: [a-f0-9]{32}, else 404)
    // POST   /flows/{id}/runs/{run}/continue                       api.v1.flows.runs.continue                   Api\RunApiController@continueRun
    // GET    /flows/{id}/runs/{run}/recording                      api.v1.flows.runs.recording                  Api\RunApiController@recording
    // GET    /flows/{id}/runs/{run}/recording/lastshot             api.v1.flows.runs.recording.lastshot         Api\RunApiController@recordingLastshot
    // GET    /flows/{id}/runs/{run}/artifacts/{type}               api.v1.flows.runs.artifacts                  Api\RunApiController@artifacts
    // GET    /flows/{id}/runs/{run}/artifacts/{type}/{*filename}   api.v1.flows.runs.artifacts.download         Api\RunApiController@downloadArtifact
}
