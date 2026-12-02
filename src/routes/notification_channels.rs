use laravel::prelude::*;

use crate::http::handlers::notification_channels as channels;

pub fn web(route: &mut Router) {
    route.get("/channels", channels::index);
    route.get("/channels/suggestions", channels::suggestions);
    route.get("/channels/setup-status", channels::setup_status);
    route.post("/channels", channels::store);
    route.delete("/channels/bulk-delete", channels::destroy_batch);
    route.get("/channels/{channel}", channels::show);
    route.put("/channels/{channel}", channels::update);
    route.delete("/channels/{channel}", channels::destroy);
    route.get("/channels/{channel}/usages", channels::usages);
    route.post("/channels/{channel}/test", channels::test);
}
