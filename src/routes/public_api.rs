use laravel::prelude::*;

use crate::http::handlers::public_api::{
    data_table_columns, data_table_rows, data_tables, flow_search, flow_versions, flows, media_assets, media_folders,
    runs, teams, users, workspace_members, workspaces,
};

pub fn web(route: &mut Router) {
    route.get("/api/docs", crate::http::handlers::api_docs::ui);
    route.get("/api/docs/openapi.json", crate::http::handlers::api_docs::spec);
}

/// Under `/api/v1`, authenticated by API key (`Auth<User>` / `Authenticated<User>` work as usual).
pub fn api(route: &mut Router) {
    route.get("/flows/search", flow_search::flows);

    route.get("/users", users::index);
    route.post("/users", users::store);
    route.get("/users/{user}", users::show);
    route.put("/users/{user}", users::update);
    route.patch("/users/{user}", users::update);
    route.post("/users/{user}/login-link", users::login_link);

    route.get("/workspaces", workspaces::index);
    route.post("/workspaces", workspaces::store);
    route.get("/workspaces/{workspace}", workspaces::show);
    route.put("/workspaces/{workspace}", workspaces::update);
    route.patch("/workspaces/{workspace}", workspaces::update);
    route.get("/workspaces/{workspace}/teams", teams::index);
    route.post("/workspaces/{workspace}/teams", teams::store);
    route.get("/workspaces/{workspace}/members", workspace_members::index);
    route.post("/workspaces/{workspace}/members", workspace_members::store);
    route.get("/workspaces/{workspace}/members/{member}", workspace_members::show);
    route.put("/workspaces/{workspace}/members/{member}", workspace_members::update);
    route.patch("/workspaces/{workspace}/members/{member}", workspace_members::update);
    route.delete("/workspaces/{workspace}/members/{member}", workspace_members::destroy);
    route.get("/teams/{team}", teams::show);
    route.put("/teams/{team}", teams::update);
    route.patch("/teams/{team}", teams::update);
    route.post("/teams/{team}/members", teams::add_members);
    route.put("/teams/{team}/members", teams::replace_members);
    route.put(
        "/workspaces/{workspace}/members/{member}/teams",
        teams::set_member_teams,
    );

    route.get("/workspaces/{workspace}/data-tables", data_tables::index);
    route.post("/workspaces/{workspace}/data-tables", data_tables::store);
    route.get("/data-tables/{data_table}", data_tables::show);
    route.put("/data-tables/{data_table}", data_tables::update);
    route.patch("/data-tables/{data_table}", data_tables::update);
    route.delete("/data-tables/{data_table}", data_tables::destroy);
    route.get("/data-tables/{data_table}/export", data_table_rows::export);

    route.get("/data-tables/{data_table}/columns", data_table_columns::index);
    route.post("/data-tables/{data_table}/columns", data_table_columns::store);
    route.put("/data-tables/{data_table}/columns/reorder", data_table_columns::reorder);
    route.get("/data-tables/{data_table}/columns/{column}", data_table_columns::show);
    route.put("/data-tables/{data_table}/columns/{column}", data_table_columns::update);
    route.patch("/data-tables/{data_table}/columns/{column}", data_table_columns::update);
    route.delete(
        "/data-tables/{data_table}/columns/{column}",
        data_table_columns::destroy,
    );

    route.get("/data-tables/{data_table}/rows", data_table_rows::index);
    route.post("/data-tables/{data_table}/rows", data_table_rows::store);
    route.patch("/data-tables/{data_table}/rows", data_table_rows::update_filtered);
    route.delete("/data-tables/{data_table}/rows", data_table_rows::destroy_filtered);
    route.post("/data-tables/{data_table}/rows/bulk", data_table_rows::store_bulk);
    route.post("/data-tables/{data_table}/rows/upsert", data_table_rows::upsert);
    route.get("/data-tables/{data_table}/rows/{row}", data_table_rows::show);
    route.put("/data-tables/{data_table}/rows/{row}", data_table_rows::update);
    route.patch("/data-tables/{data_table}/rows/{row}", data_table_rows::update);
    route.delete("/data-tables/{data_table}/rows/{row}", data_table_rows::destroy);

    route.get("/workspaces/{workspace}/media", media_assets::index);
    route.post("/workspaces/{workspace}/media", media_assets::store);
    route.post(
        "/workspaces/{workspace}/media/batch-delete",
        media_assets::destroy_batch,
    );
    route.get("/workspaces/{workspace}/media-folders", media_folders::index);
    route.post("/workspaces/{workspace}/media-folders", media_folders::store);
    route.get("/media/{media}", media_assets::show);
    route.patch("/media/{media}", media_assets::update);
    route.delete("/media/{media}", media_assets::destroy);
    route.get("/media/{media}/content", media_assets::content);
    route.patch("/media/{media}/content", media_assets::update_content);
    route.get("/media/{media}/download", media_assets::download);
    route.get("/media/{media}/thumbnail", media_assets::thumbnail);
    route.get("/media-folders/{folder}", media_folders::show);
    route.patch("/media-folders/{folder}", media_folders::update);
    route.delete("/media-folders/{folder}", media_folders::destroy);

    route.get("/flows", flow_search::flows);
    route.get("/folders", flow_search::folders);
    route.get("/runs/search", flow_search::search_runs);

    route.get("/flows/{id}", flow_search::show);
    route.post("/flows/{id}/trigger", flows::trigger);
    route.get("/flows/{id}/versions", flow_versions::index);
    route.get("/flows/{id}/versions/{version}", flow_versions::show);
    route.post("/flows/{id}/versions/{version}/restore", flow_versions::restore);

    route.get("/flows/{id}/runs", runs::index);
    route.get("/flows/{id}/runs/search", flow_search::runs);
    route.get("/flows/{id}/runs/{run}", runs::show);
    route.get("/flows/{id}/runs/{run}/result", runs::result);
    route.get("/flows/{id}/runs/{run}/sniff-bodies/{capture_id}", runs::sniff_body);
    route.post("/flows/{id}/runs/{run}/continue", runs::continue_run);
    route.get("/flows/{id}/runs/{run}/recording", runs::recording);
    route.get("/flows/{id}/runs/{run}/recording/lastshot", runs::recording_lastshot);
    route.get("/flows/{id}/runs/{run}/artifacts/{type}", runs::artifacts);
    route.get(
        "/flows/{id}/runs/{run}/artifacts/{type}/{*filename}",
        runs::download_artifact,
    );
}
