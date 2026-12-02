use laravel::prelude::*;

use crate::http::handlers::snippets::{self, versions};

pub fn web(route: &mut Router) {
    route.get("/snippets", snippets::index);
    route.get("/snippets/suggestions", snippets::suggestions);
    route.get("/snippets/groups", snippets::groups);
    route.post("/snippets/export", snippets::export);
    route.post("/snippets", snippets::store);
    route.delete("/snippets/bulk-delete", snippets::destroy_batch);
    route.put("/snippets/{snippet}", snippets::update);
    route.post("/snippets/{snippet}/publish", snippets::publish);
    route.post("/snippets/{snippet}/unpublish", snippets::unpublish);
    route.get("/snippets/{snippet}/versions", versions::index);
    route.get("/snippets/{snippet}/versions/{snippet_version}", versions::show);
    route.post(
        "/snippets/{snippet}/versions/{snippet_version}/restore",
        versions::restore,
    );
    route.post(
        "/snippets/{snippet}/versions/{snippet_version}/publish",
        versions::publish,
    );
    route.delete("/snippets/{snippet}", snippets::destroy);
    route.get("/snippets/{snippet}/usages", snippets::usages);
    route.post(
        "/snippets/{snippet}/library-check-update",
        snippets::check_library_source_update,
    );
    route.post("/snippets/{snippet}/library-update", snippets::update_library_source);
}
