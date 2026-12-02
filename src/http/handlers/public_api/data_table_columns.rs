use laravel::auth::Authenticated;
use laravel::http::StatusCode;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::input::{self, Rule};
use super::{api_data_table, api_data_table_column, iso8601, json_status};
use crate::enums::DataTableColumnType;
use crate::models::{DataTableColumn, User};
use crate::policies::Ability;
use crate::services::data_table::columns_of;
use crate::services::data_table::schema;

#[derive(serde::Deserialize)]
pub struct DataTableParams {
    data_table: String,
}

#[derive(serde::Deserialize)]
pub struct ColumnParams {
    data_table: String,
    column: String,
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<DataTableParams>,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::View).await?;

    Ok(Json(serialize_all(&columns_of(&table).await?)))
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<DataTableParams>,
    request: Request,
) -> laravel::Result<Response> {
    let table = api_data_table(&params.data_table, &user, Ability::Update).await?;
    let input = input::all(&request);
    input::validate(
        &input,
        vec![
            ("name", vec![Rule::Required, Rule::String, Rule::Max(63)]),
            (
                "type",
                vec![Rule::Required, Rule::one_of(DataTableColumnType::values())],
            ),
            ("position", vec![Rule::Sometimes, Rule::Integer, Rule::Min(0)]),
        ],
    )
    .await?;

    let name = input::string(&input, "name").unwrap_or_default();
    let kind = input::string(&input, "type")
        .and_then(|kind| DataTableColumnType::try_from_value(&kind))
        .unwrap_or(DataTableColumnType::String);
    let column = schema::add_column(&table, &name, kind, input::int(&input, "position")).await?;

    Ok(json_status(StatusCode::CREATED, serialize(&column)))
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<ColumnParams>,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::View).await?;
    let column = api_data_table_column(&table, &params.column).await?;

    Ok(Json(serialize(&column)))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<ColumnParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::Update).await?;
    let column = api_data_table_column(&table, &params.column).await?;
    let input = input::all(&request);
    input::validate(
        &input,
        vec![
            ("name", vec![Rule::Sometimes, Rule::String, Rule::Max(63)]),
            ("position", vec![Rule::Sometimes, Rule::Integer, Rule::Min(0)]),
        ],
    )
    .await?;

    let name = input::string(&input, "name");
    let column = schema::update_column(&column, name.as_deref(), input::int(&input, "position")).await?;

    Ok(Json(serialize(&column)))
}

pub async fn reorder(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<DataTableParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::Update).await?;
    let input = input::all(&request);
    input::validate(
        &input,
        vec![
            ("ids", vec![Rule::Required, Rule::Array]),
            ("ids.*", vec![Rule::Required, Rule::String, Rule::Distinct]),
        ],
    )
    .await?;

    let ids: Vec<String> = match input.get("ids") {
        Some(Value::Array(items)) => items.iter().filter_map(|id| id.as_str().map(str::to_owned)).collect(),
        Some(Value::Object(items)) => items.values().filter_map(|id| id.as_str().map(str::to_owned)).collect(),
        _ => Vec::new(),
    };
    let columns = schema::reorder_columns(&table, &ids).await?;

    Ok(Json(serialize_all(&columns)))
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<ColumnParams>,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::Update).await?;
    let column = api_data_table_column(&table, &params.column).await?;
    schema::delete_column(&column).await?;

    Ok(Json(json!({ "message": "Data table column deleted." })))
}

fn serialize_all(columns: &[DataTableColumn]) -> Value {
    Value::Array(columns.iter().map(serialize).collect())
}

fn serialize(column: &DataTableColumn) -> Value {
    json!({
        "id": column.id,
        "data_table_id": column.data_table_id,
        "name": column.name,
        "type": column.kind.value(),
        "position": column.position,
        "created_at": iso8601(column.created_at.as_ref()),
        "updated_at": iso8601(column.updated_at.as_ref()),
    })
}
