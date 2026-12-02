use laravel::prelude::*;

use crate::http::handlers::variables;

pub fn web(route: &mut Router) {
    route.get("/variables", variables::index);
    route.post("/variables", variables::store);
    route.post("/variables/import", variables::import);
    route.delete("/variables/bulk-delete", variables::destroy_batch);
    route.get("/variables/suggestions", variables::suggestions);
    route.get("/variables/{user_variable}", variables::show);
    route.put("/variables/{user_variable}", variables::update);
    route.get("/variables/{user_variable}/usages", variables::usages);
    route.delete("/variables/{user_variable}", variables::destroy);
}
