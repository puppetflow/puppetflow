use laravel::prelude::*;

use crate::http::handlers::library::{blueprints, items};

pub fn web(route: &mut Router) {
    route.get("/library/items", items::index);
    route.post("/library/blueprints/{namespace}/import", blueprints::import);
    route.post("/library/blueprints/{namespace}/upvote", blueprints::upvote);
}
