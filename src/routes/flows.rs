use laravel::prelude::*;

use crate::http::handlers::flows::{
    actions, batch, content, duplication, flows, icons, placement, repository_links, versions,
};
use crate::http::handlers::folders::folders;

pub fn web(route: &mut Router) {
    route.post("/flows/batch-delete", batch::destroy);
    // GET    /flows/runs                                              flows.runs.page                Flow\FlowRunsPageController (invokable)
    // DELETE /flows/runs/batch-delete                                 flows.runs.page.destroyBatch   Flow\FlowRunsPageController@destroyBatch
    route.get("/flows/import-mailboxes", flows::import_mailbox_options);
    route.get("/flows", flows::index);
    route.get("/flows/create", flows::create);
    route.post("/flows", flows::store);
    route.get("/flows/{flow}", flows::show);
    route.put("/flows/{flow}", flows::update);
    route.patch("/flows/{flow}", flows::update);
    route.delete("/flows/{flow}", flows::destroy);
    route.get("/flows/{flow}/version", content::version);
    route.get("/flows/{flow}/export-inputs", content::export_inputs);
    route.put("/flows/{flow}/code", content::update_code);
    route.post("/flows/{flow}/publish", content::publish);
    route.post("/flows/{flow}/unpublish", content::unpublish);
    route.get("/flows/{flow}/versions", versions::index);
    route.get("/flows/{flow}/versions/{flow_version}", versions::show);
    route.post("/flows/{flow}/versions/{flow_version}/restore", versions::restore);
    route.post("/flows/{flow}/versions/{flow_version}/publish", versions::publish);
    route.put("/flows/{flow}/input", content::save_input);
    route.patch("/flows/{flow}/move", placement::move_flow);
    route.post("/flows/{flow}/duplicate", duplication::duplicate);
    route.post("/flows/{flow}/icon", icons::store);
    route.delete("/flows/{flow}/icon", icons::destroy);
    route.delete("/flows/{flow}/cookies", content::clear_cookies);
    route.put("/flows/{flow}/visibility", placement::update_visibility);
    route.post("/flows/{flow}/library-check-update", content::check_library);
    route.post("/flows/{flow}/library-update", content::update_library);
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
    route.post("/flows/{flow}/actions", actions::store);
    route.delete("/flows/{flow}/actions/bulk-delete", actions::destroy_batch);
    route.put("/actions/{flow_action}", actions::update);
    route.delete("/actions/{flow_action}", actions::destroy);
    // GET    /flows/{flow}/mailbox-watchers                           mailbox-watchers.index         Flow\MailboxWatcherController@index
    // POST   /flows/{flow}/mailbox-watchers                           mailbox-watchers.store         Flow\MailboxWatcherController@store
    // GET    /flows/{flow}/mailbox-watchers/suggestions               mailbox-watchers.suggestions   Flow\MailboxWatcherController@suggestions
    // GET    /flows/{flow}/mailbox-watchers/setup-status              mailbox-watchers.setup-status  Flow\MailboxWatcherController@setupStatus
    // DELETE /flows/{flow}/mailbox-watchers/bulk-delete               mailbox-watchers.bulk-delete   Flow\MailboxWatcherController@destroyBatch
    // PUT    /flows/{flow}/mailbox-watchers/{watcher}                 mailbox-watchers.update        Flow\MailboxWatcherController@update
    // DELETE /flows/{flow}/mailbox-watchers/{watcher}                 mailbox-watchers.destroy       Flow\MailboxWatcherController@destroy
    route.post("/folders", folders::store);
    route.put("/folders/{folder}", folders::update);
    route.patch("/folders/{folder}/move", folders::move_folder);
    route.delete("/folders/{folder}", folders::destroy);
    route.post("/flows/{flow}/repository-link", repository_links::store);
    route.delete("/flows/{flow}/repository-link", repository_links::destroy);
}

/// Under `/api`, throttled by `TRIGGER_RATE_LIMIT_PER_MINUTE`.
pub fn api(_route: &mut Router) {
    // POST   /trigger/{token}                                         trigger.incoming               Trigger\TriggerIncomingController (invokable)
}
