pub mod dialect;
pub mod export;
pub mod rows;
pub mod runtime;
pub mod schema;
pub mod sql;
pub mod time;
pub mod validator;

use serde_json::{Value, json};

use crate::models::{DataTable, DataTableColumn};
use crate::support::json;

/// The table as the PHP model serializes it, `physical_name` hidden.
pub fn table_json(table: &DataTable) -> Value {
    json!({
        "id": table.id,
        "workspace_id": table.workspace_id,
        "user_id": table.user_id,
        "team_id": table.team_id,
        "name": table.name,
        "description": table.description,
        "visibility": table.visibility,
        "created_at": table.created_at.as_ref().map(json::format),
        "updated_at": table.updated_at.as_ref().map(json::format),
        "group": table.group,
    })
}

pub fn column_json(column: &DataTableColumn) -> Value {
    json!({
        "id": column.id,
        "data_table_id": column.data_table_id,
        "name": column.name,
        "type": column.kind,
        "position": column.position,
        "created_at": column.created_at.as_ref().map(json::format),
        "updated_at": column.updated_at.as_ref().map(json::format),
    })
}

/// The columns of a data table, in display order.
pub async fn columns_of(table: &DataTable) -> laravel::Result<Vec<DataTableColumn>> {
    DataTableColumn::query()
        .filter(DataTableColumn::data_table_id.eq(&table.id))
        .order_by(DataTableColumn::position.asc())
        .get()
        .await
}
