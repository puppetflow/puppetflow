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

/// The attribute order of a table PHP just inserted: its fill order, then the generated keys.
pub const CREATED_TABLE_KEYS: &[&str] = &[
    "workspace_id",
    "user_id",
    "team_id",
    "name",
    "description",
    "group",
    "visibility",
    "id",
    "updated_at",
    "created_at",
];

/// The attribute order of a column PHP just inserted.
pub const CREATED_COLUMN_KEYS: &[&str] = &[
    "name",
    "type",
    "position",
    "data_table_id",
    "id",
    "updated_at",
    "created_at",
];

/// Moves `keys` to the front of the object, in that order.
pub fn with_leading_keys(value: Value, keys: &[&str]) -> Value {
    let Value::Object(mut object) = value else {
        return value;
    };
    let mut ordered = serde_json::Map::with_capacity(object.len());
    for key in keys {
        if let Some(item) = object.shift_remove(*key) {
            ordered.insert((*key).to_owned(), item);
        }
    }
    ordered.extend(object);

    Value::Object(ordered)
}

/// The columns of a data table, in display order.
pub async fn columns_of(table: &DataTable) -> laravel::Result<Vec<DataTableColumn>> {
    DataTableColumn::query()
        .filter(DataTableColumn::data_table_id.eq(&table.id))
        .order_by(DataTableColumn::position.asc())
        .get()
        .await
}
