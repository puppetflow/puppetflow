use laravel::prelude::*;

pub fn web(_route: &mut Router) {
    // POST   /flows/batch-delete                                      flows.destroyBatch             Flow\FlowBatchController@destroy
    // GET    /flows/runs                                              flows.runs.page                Flow\FlowRunsPageController (invokable)
    // DELETE /flows/runs/batch-delete                                 flows.runs.page.destroyBatch   Flow\FlowRunsPageController@destroyBatch
    // GET    /flows/import-mailboxes                                  flows.importMailboxes          Flow\FlowController@importMailboxOptions
    // GET    /flows                                                   flows.index                    Flow\FlowController@index
    // GET    /flows/create                                            flows.create                   Flow\FlowController@create
    // POST   /flows                                                   flows.store                    Flow\FlowController@store
    // GET    /flows/{flow}                                            flows.show                     Flow\FlowController@show
    // PUT|PATCH /flows/{flow}                                         flows.update                   Flow\FlowController@update
    // DELETE /flows/{flow}                                            flows.destroy                  Flow\FlowController@destroy
    // GET    /flows/{flow}/version                                    flows.version                  Flow\FlowContentController@version
    // GET    /flows/{flow}/export-inputs                              flows.exportInputs             Flow\FlowContentController@exportInputs
    // PUT    /flows/{flow}/code                                       flows.code.update              Flow\FlowContentController@updateCode
    // POST   /flows/{flow}/publish                                    flows.publish                  Flow\FlowContentController@publish
    // POST   /flows/{flow}/unpublish                                  flows.unpublish                Flow\FlowContentController@unpublish
    // GET    /flows/{flow}/versions                                   flows.versions.index           Flow\FlowVersionController@index
    // GET    /flows/{flow}/versions/{flowVersion}                     flows.versions.show            Flow\FlowVersionController@show
    // POST   /flows/{flow}/versions/{flowVersion}/restore             flows.versions.restore         Flow\FlowVersionController@restore
    // POST   /flows/{flow}/versions/{flowVersion}/publish             flows.versions.publish         Flow\FlowVersionController@publish
    // PUT    /flows/{flow}/input                                      flows.input.save               Flow\FlowContentController@saveInput
    // PATCH  /flows/{flow}/move                                       flows.move                     Flow\FlowPlacementController@move
    // POST   /flows/{flow}/duplicate                                  flows.duplicate                Flow\FlowDuplicationController (invokable)
    // POST   /flows/{flow}/icon                                       flows.icon                     Flow\FlowIconController@store
    // DELETE /flows/{flow}/icon                                       flows.icon.destroy             Flow\FlowIconController@destroy
    // DELETE /flows/{flow}/cookies                                    flows.cookies.clear            Flow\FlowContentController@clearCookies
    // PUT    /flows/{flow}/visibility                                 flows.visibility               Flow\FlowPlacementController@updateVisibility
    // POST   /flows/{flow}/library-check-update                       flows.library.checkUpdate      Flow\FlowContentController@checkLibrary
    // POST   /flows/{flow}/library-update                             flows.library.update           Flow\FlowContentController@updateLibrary
    // POST   /flows/{flow}/run                                        flows.run                      Flow\FlowRunController@store
    // GET    /flows/{flow}/runs                                       flows.runs.index               Flow\FlowRunController@index
    // GET    /flows/{flow}/runs/{run}                                 flows.runs.show                Flow\FlowRunController@show
    // GET    /flows/{flow}/runs/{run}/sniff-bodies/{captureId}        flows.runs.sniffBody           Flow\FlowRunController@sniffBody  (captureId: [a-f0-9]{32}, else 404)
    // GET    /flows/{flow}/runs/{run}/artifacts/{type}                flows.runs.artifacts           Flow\FlowRunController@artifacts
    // GET    /flows/{flow}/runs/{run}/artifacts/{type}/{*filename}    flows.runs.artifacts.download  Flow\FlowRunController@downloadArtifact
    // GET    /flows/{flow}/runs/{run}/recording                       flows.runs.recording           Flow\FlowRunController@recording
    // GET    /flows/{flow}/runs/{run}/recording/lastshot              flows.runs.recording.lastshot  Flow\FlowRunController@recordingLastshot
    // GET    /flows/{flow}/runs/{run}/recording/player                flows.runs.recording.player    Flow\FlowRunController@recordingPlayer
    // GET    /runs/{run}/recording/player                             runs.recording.player          Flow\FlowRunController@recordingPlayerShort
    // POST   /flows/{flow}/runs/{run}/kill                            flows.runs.kill                Flow\FlowRunController@kill
    // POST   /flows/{flow}/runs/{run}/continue                        flows.runs.continue            Flow\FlowRunController@continueRun
    // GET    /flows/{flow}/runs/{run}/wait-status                     flows.runs.waitStatus          Flow\FlowRunController@waitStatus
    // GET    /flows/{flow}/runs/{run}/stream-token                    flows.runs.streamToken         Flow\FlowRunController@streamToken
    // DELETE /flows/{flow}/runs/{run}                                 flows.runs.destroy             Flow\FlowRunController@destroy
    // POST   /flows/{flow}/runs/batch-delete                          flows.runs.destroyBatch        Flow\FlowRunController@destroyBatch
    // DELETE /flows/{flow}/runs                                       flows.runs.destroyAll          Flow\FlowRunController@destroyAll
    // POST   /flows/{flow}/triggers                                   triggers.store                 Flow\FlowTriggerController@store
    // DELETE /flows/{flow}/triggers/bulk-delete                       triggers.bulk-delete           Flow\FlowTriggerController@destroyBatch
    // PUT    /triggers/{trigger}                                      triggers.update                Flow\FlowTriggerController@update
    // DELETE /triggers/{trigger}                                      triggers.destroy               Flow\FlowTriggerController@destroy
    // POST   /flows/{flow}/actions                                    actions.store                  Flow\FlowActionController@store
    // DELETE /flows/{flow}/actions/bulk-delete                        actions.bulk-delete            Flow\FlowActionController@destroyBatch
    // PUT    /actions/{action}                                        actions.update                 Flow\FlowActionController@update
    // DELETE /actions/{action}                                        actions.destroy                Flow\FlowActionController@destroy
    // GET    /flows/{flow}/mailbox-watchers                           mailbox-watchers.index         Flow\MailboxWatcherController@index
    // POST   /flows/{flow}/mailbox-watchers                           mailbox-watchers.store         Flow\MailboxWatcherController@store
    // GET    /flows/{flow}/mailbox-watchers/suggestions               mailbox-watchers.suggestions   Flow\MailboxWatcherController@suggestions
    // GET    /flows/{flow}/mailbox-watchers/setup-status              mailbox-watchers.setup-status  Flow\MailboxWatcherController@setupStatus
    // DELETE /flows/{flow}/mailbox-watchers/bulk-delete               mailbox-watchers.bulk-delete   Flow\MailboxWatcherController@destroyBatch
    // PUT    /flows/{flow}/mailbox-watchers/{watcher}                 mailbox-watchers.update        Flow\MailboxWatcherController@update
    // DELETE /flows/{flow}/mailbox-watchers/{watcher}                 mailbox-watchers.destroy       Flow\MailboxWatcherController@destroy
    // POST   /folders                                                 folders.store                  Folder\FolderController@store
    // PUT    /folders/{folder}                                        folders.update                 Folder\FolderController@update
    // PATCH  /folders/{folder}/move                                   folders.move                   Folder\FolderController@move
    // DELETE /folders/{folder}                                        folders.destroy                Folder\FolderController@destroy
    // POST   /flows/{flow}/repository-link                            flows.repositoryLink.save      Flow\FlowRepositoryLinkController@store
    // DELETE /flows/{flow}/repository-link                            flows.repositoryLink.remove    Flow\FlowRepositoryLinkController@destroy
}

/// Under `/api`, throttled by `TRIGGER_RATE_LIMIT_PER_MINUTE`.
pub fn api(_route: &mut Router) {
    // POST   /trigger/{token}                                         trigger.incoming               Trigger\TriggerIncomingController (invokable)
}
