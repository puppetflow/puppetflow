use laravel::prelude::*;

use crate::http::handlers::flows::{
    actions, batch, content, duplication, flows, icons, placement, repository_links, versions,
};
use crate::http::handlers::folders::folders;

pub fn web(route: &mut Router) {
    route.post("/flows/batch-delete", batch::destroy);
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
    route.post("/flows/{flow}/actions", actions::store);
    route.delete("/flows/{flow}/actions/bulk-delete", actions::destroy_batch);
    route.put("/actions/{flow_action}", actions::update);
    route.delete("/actions/{flow_action}", actions::destroy);
    route.post("/folders", folders::store);
    route.put("/folders/{folder}", folders::update);
    route.patch("/folders/{folder}/move", folders::move_folder);
    route.delete("/folders/{folder}", folders::destroy);
    route.post("/flows/{flow}/repository-link", repository_links::store);
    route.delete("/flows/{flow}/repository-link", repository_links::destroy);
}
