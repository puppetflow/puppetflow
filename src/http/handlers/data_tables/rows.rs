use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Rules, Sometimes, ValidatesRequest};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{FilterQuery, authorize_update, authorize_view, can_update_in_workspace, checked_filters, per_page};
use crate::http::CurrentContext;
use crate::models::DataTable;
use crate::services::data_table::rows;

#[laravel::query]
pub struct RowsQuery {
    pub per_page: Option<String>,
    #[default]
    pub filters: Vec<FilterQuery>,
}

#[laravel::input]
pub struct StoreDataTableRow {
    pub values: Sometimes<Value>,
}

impl ValidatesRequest for StoreDataTableRow {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let table: DataTable = request.model("data_table").await?;

        can_update_in_workspace(request, &table).await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules)
    }
}

#[laravel::input]
pub struct UpdateDataTableRow {
    pub values: Sometimes<Value>,
}

impl ValidatesRequest for UpdateDataTableRow {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let table: DataTable = request.model("data_table").await?;

        can_update_in_workspace(request, &table).await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules)
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct ImportDataTableRows {
    #[validate(required, min_items(1), max_items(1000))]
    pub rows: Vec<Value>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct DestroyDataTableRows {
    #[validate(required, min_items(1), max_items(100), distinct, each(required, min_value(1)))]
    pub ids: Vec<i64>,
}

#[derive(Deserialize)]
pub struct RowParams {
    pub row_id: String,
}

pub async fn index(
    CurrentContext { user, workspace, .. }: CurrentContext,
    table: DataTable,
    request: Request,
) -> laravel::Result<Json<Value>> {
    authorize_view(&user, &workspace.id, &table).await?;
    let query: RowsQuery = request.query().await?;
    let mut errors = InvalidInput::new();
    let filters = checked_filters(query.filters, &mut errors);
    if !errors.is_empty() {
        return Err(errors.into());
    }

    let page = rows::paginate(&table, per_page(query.per_page.as_deref()), &filters, None, "asc").await?;

    Ok(Json(serde_json::to_value(page)?))
}

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    table: DataTable,
    request: Request,
) -> laravel::Result<Response> {
    let input: StoreDataTableRow = request.validate().await?;
    authorize_update(&user, &workspace.id, &table).await?;
    let values = match input.values {
        Sometimes::Present(values) => php_array(values, "values")?,
        Sometimes::Missing => {
            return Err(InvalidInput::new()
                .with("values", "The values field must be present.")
                .into());
        }
    };

    let row = rows::create(&table, &values).await?;

    Ok((StatusCode::CREATED, Json(row)).into_response())
}

pub async fn import(
    CurrentContext { user, workspace, .. }: CurrentContext,
    table: DataTable,
    request: Request,
) -> laravel::Result<Response> {
    authorize_update(&user, &workspace.id, &table).await?;
    let input: ImportDataTableRows = request.validate().await?;

    let mut errors = InvalidInput::new();
    let mut imported_rows = Vec::with_capacity(input.rows.len());
    for (index, row) in input.rows.into_iter().enumerate() {
        let key = format!("rows.{index}");
        match row {
            Value::Object(row) if !row.is_empty() => imported_rows.push(row),
            Value::Array(items) if !items.is_empty() => {
                errors.add(&key, "Each imported row must be an object.");
            }
            Value::Null | Value::Array(_) | Value::Object(_) => {
                errors.add(&key, format!("The {key} field is required."));
            }
            Value::String(text) if text.trim().is_empty() => {
                errors.add(&key, format!("The {key} field is required."));
            }
            _ => {
                errors.add(&key, format!("The {key} field must be an array."));
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }

    let imported = rows::create_many(&table, &imported_rows).await?;

    Ok((StatusCode::CREATED, Json(json!({ "imported": imported }))).into_response())
}

pub async fn update(
    CurrentContext { user, workspace, .. }: CurrentContext,
    table: DataTable,
    Params(params): Params<RowParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let input: UpdateDataTableRow = request.validate().await?;
    authorize_update(&user, &workspace.id, &table).await?;
    let row_id = row_id(&params.row_id)?;
    let values = match input.values {
        Sometimes::Present(values) if !is_blank(&values) => php_array(values, "values")?,
        _ => {
            return Err(InvalidInput::new()
                .with("values", "The values field is required.")
                .into());
        }
    };

    Ok(Json(rows::update(&table, row_id, &Value::Object(values), false).await?))
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    table: DataTable,
    Params(params): Params<RowParams>,
) -> laravel::Result<Json<Value>> {
    authorize_update(&user, &workspace.id, &table).await?;
    rows::delete(&table, row_id(&params.row_id)?).await?;

    Ok(Json(json!({ "message": "Data table row deleted." })))
}

pub async fn destroy_batch(
    CurrentContext { user, workspace, .. }: CurrentContext,
    table: DataTable,
    request: Request,
) -> laravel::Result<Json<Value>> {
    authorize_update(&user, &workspace.id, &table).await?;
    let input: DestroyDataTableRows = request.validate().await?;
    let deleted = rows::delete_many(&table, &input.ids).await?;
    let message = if deleted == 1 {
        "Data table row deleted.".to_owned()
    } else {
        format!("{deleted} data table rows deleted.")
    };

    Ok(Json(json!({ "message": message, "deleted": deleted })))
}

/// A positive row ID made of digits only, or a 404.
fn row_id(raw: &str) -> laravel::Result<i64> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(laravel::abort(404));
    }

    match raw.parse::<i64>() {
        Ok(id) if id > 0 => Ok(id),
        _ => Err(laravel::abort(404)),
    }
}

fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(entries) => entries.is_empty(),
        _ => false,
    }
}

/// The value as a PHP array: an object as is, a list keyed by position.
fn php_array(value: Value, key: &str) -> laravel::Result<Map<String, Value>> {
    match value {
        Value::Object(entries) => Ok(entries),
        Value::Array(items) => Ok(items
            .into_iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item))
            .collect()),
        _ => Err(InvalidInput::new()
            .with(key, format!("The {key} field must be an array."))
            .into()),
    }
}
