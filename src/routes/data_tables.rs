use laravel::prelude::*;

use crate::http::handlers::data_tables::{columns, resources, rows, tables};

pub fn web(route: &mut Router) {
    route.get("/data-tables", tables::index);
    route.post("/data-tables", tables::store);
    route.delete("/data-tables/bulk-delete", tables::destroy_batch);
    route.get("/data-tables/{data_table}", tables::show);
    route.put("/data-tables/{data_table}", tables::update);
    route.delete("/data-tables/{data_table}", tables::destroy);
    route.post("/data-tables/{data_table}/export", tables::download_export);
    route.post("/data-tables/{data_table}/columns", columns::store);
    route.put("/data-tables/{data_table}/columns/reorder", columns::reorder);
    route.put("/data-tables/{data_table}/columns/{data_table_column}", columns::update);
    route.delete(
        "/data-tables/{data_table}/columns/{data_table_column}",
        columns::destroy,
    );
    route.get("/data-tables/{data_table}/rows", rows::index);
    route.post("/data-tables/{data_table}/rows", rows::store);
    route.post("/data-tables/{data_table}/rows/import", rows::import);
    route.delete("/data-tables/{data_table}/rows/bulk-delete", rows::destroy_batch);
    route.put("/data-tables/{data_table}/rows/{row_id}", rows::update);
    route.delete("/data-tables/{data_table}/rows/{row_id}", rows::destroy);
    route.get("/flows/{flow}/data-table-resources", resources::index);
}
