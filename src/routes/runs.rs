use laravel::http::middleware::LimitBody;
use laravel::prelude::*;

use crate::http::handlers::runs::{incoming, mailbox_watchers, page, runs, triggers};

pub fn web(route: &mut Router) {
    route.get("/flows/runs", page::index);
    route.delete("/flows/runs/batch-delete", page::destroy_batch);

    route.post("/flows/{flow}/run", runs::store);
    route.get("/flows/{flow}/runs", runs::index);
    route.post("/flows/{flow}/runs/batch-delete", runs::destroy_batch);
    route.delete("/flows/{flow}/runs", runs::destroy_all);
    route.get("/flows/{flow}/runs/{flow_run}", runs::show);
    route.delete("/flows/{flow}/runs/{flow_run}", runs::destroy);
    route.get(
        "/flows/{flow}/runs/{flow_run}/sniff-bodies/{capture_id}",
        runs::sniff_body,
    );
    route.get("/flows/{flow}/runs/{flow_run}/artifacts/{type}", runs::artifacts);
    route.get(
        "/flows/{flow}/runs/{flow_run}/artifacts/{type}/{*filename}",
        runs::download_artifact,
    );
    route.get("/flows/{flow}/runs/{flow_run}/recording", runs::recording);
    route.get(
        "/flows/{flow}/runs/{flow_run}/recording/lastshot",
        runs::recording_lastshot,
    );
    route.get("/flows/{flow}/runs/{flow_run}/recording/player", runs::recording_player);
    route.get("/runs/{flow_run}/recording/player", runs::recording_player_short);
    route.post("/flows/{flow}/runs/{flow_run}/kill", runs::kill);
    route.post("/flows/{flow}/runs/{flow_run}/continue", runs::continue_run);
    route.get("/flows/{flow}/runs/{flow_run}/wait-status", runs::wait_status);
    route.get("/flows/{flow}/runs/{flow_run}/stream-token", runs::stream_token);

    route.post("/flows/{flow}/triggers", triggers::store);
    route.delete("/flows/{flow}/triggers/bulk-delete", triggers::destroy_batch);
    route.put("/triggers/{flow_trigger}", triggers::update);
    route.delete("/triggers/{flow_trigger}", triggers::destroy);

    route.get("/flows/{flow}/mailbox-watchers", mailbox_watchers::index);
    route.post("/flows/{flow}/mailbox-watchers", mailbox_watchers::store);
    route.get(
        "/flows/{flow}/mailbox-watchers/suggestions",
        mailbox_watchers::suggestions,
    );
    route.get(
        "/flows/{flow}/mailbox-watchers/setup-status",
        mailbox_watchers::setup_status,
    );
    route.delete(
        "/flows/{flow}/mailbox-watchers/bulk-delete",
        mailbox_watchers::destroy_batch,
    );
    route.put(
        "/flows/{flow}/mailbox-watchers/{mailbox_watcher}",
        mailbox_watchers::update,
    );
    route.delete(
        "/flows/{flow}/mailbox-watchers/{mailbox_watcher}",
        mailbox_watchers::destroy,
    );
}

/// Under `/api`, throttled by `TRIGGER_RATE_LIMIT_PER_MINUTE`.
pub fn api(route: &mut Router) {
    // The handler enforces TRIGGER_MAX_PAYLOAD_BYTES with PHP's 413 message.
    route
        .post("/trigger/{token}", incoming::handle)
        .middleware(LimitBody::none());
}
