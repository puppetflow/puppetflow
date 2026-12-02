use laravel::http::middleware::Throttle;
use laravel::prelude::*;

use crate::http::handlers::ai_models;

pub fn web(route: &mut Router) {
    route.get("/ai-models", ai_models::index);
    route.get("/ai-models/suggestions", ai_models::suggestions);
    route.get("/ai-models/setup-status", ai_models::setup_status);
    route
        .get("/ai-models/discover", ai_models::discover)
        .middleware(Throttle::per_minute(30));
    route.post("/ai-models", ai_models::store);
    route.delete("/ai-models/bulk-delete", ai_models::destroy_batch);
    route.get("/ai-models/{ai_model}", ai_models::show);
    route.put("/ai-models/{ai_model}", ai_models::update);
    route.delete("/ai-models/{ai_model}", ai_models::destroy);
    route.get("/ai-models/{ai_model}/usages", ai_models::usages);
}
