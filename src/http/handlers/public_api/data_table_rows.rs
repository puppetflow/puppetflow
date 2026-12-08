use laravel::auth::Authenticated;
use laravel::http::{Download, StatusCode};
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use super::input::{self, Rule};
use super::{api_data_table, api_row_id, json_status};
use crate::models::User;
use crate::policies::Ability;
use crate::services::data_table::columns_of;
use crate::services::data_table::export;
use crate::services::data_table::rows::{self, RuntimeFilter};

const FILTER_OPERATORS: [&str; 12] = [
    "eq",
    "neq",
    "gt",
    "gte",
    "lt",
    "lte",
    "like",
    "ilike",
    "is_empty",
    "is_not_empty",
    "is_true",
    "is_false",
];

#[derive(serde::Deserialize)]
pub struct DataTableParams {
    data_table: String,
}

#[derive(serde::Deserialize)]
pub struct RowParams {
    data_table: String,
    row: String,
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<DataTableParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::View).await?;
    let input = input::all(&request);
    let mut rules = filter_rules(false);
    rules.extend([
        (
            "per_page",
            vec![Rule::Sometimes, Rule::Integer, Rule::Min(1), Rule::Max(100)],
        ),
        (
            "sort_by",
            vec![Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(63)],
        ),
        ("sort_direction", vec![Rule::Sometimes, Rule::one_of(["asc", "desc"])]),
    ]);
    input::validate(&input, rules).await?;

    let per_page = input::int(&input, "per_page").unwrap_or(50).clamp(1, 100) as u64;
    let sort_by = input::string(&input, "sort_by").unwrap_or_else(|| "id".to_owned());
    let direction = input::string(&input, "sort_direction").unwrap_or_else(|| "asc".to_owned());
    let page = rows::paginate_named(
        &table,
        per_page,
        &internal_filters(&input),
        internal_match_type(&input),
        Some(&sort_by),
        &direction,
    )
    .await?;

    Ok(Json(serde_json::to_value(page)?))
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
        vec![("values", vec![Rule::Required, Rule::Array, Rule::Object])],
    )
    .await?;

    let row = rows::runtime_insert(&table, &values(&input), true).await?;

    Ok(json_status(StatusCode::CREATED, row))
}

pub async fn store_bulk(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<DataTableParams>,
    request: Request,
) -> laravel::Result<Response> {
    let table = api_data_table(&params.data_table, &user, Ability::Update).await?;
    let input = input::all(&request);
    input::validate(
        &input,
        vec![
            ("rows", vec![Rule::Required, Rule::Array, Rule::Min(1), Rule::Max(1000)]),
            ("rows.*", vec![Rule::Required, Rule::Array, Rule::Object]),
        ],
    )
    .await?;

    let rows = list_values(input.get("rows"));
    let inserted = rows::create_many_named(&table, &rows).await?;

    Ok(json_status(StatusCode::CREATED, json!({ "inserted": inserted })))
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<RowParams>,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::View).await?;

    Ok(Json(rows::find_named(&table, api_row_id(&params.row)?).await?))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<RowParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::Update).await?;
    let input = input::all(&request);
    input::validate(
        &input,
        vec![("values", vec![Rule::Required, Rule::Array, Rule::Min(1), Rule::Object])],
    )
    .await?;

    let row_id = api_row_id(&params.row)?;

    Ok(Json(rows::update(&table, row_id, &values(&input), true).await?))
}

pub async fn update_filtered(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<DataTableParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::Update).await?;
    let input = input::all(&request);
    let mut rules = filter_rules(false);
    rules.extend([
        ("values", vec![Rule::Required, Rule::Array, Rule::Min(1), Rule::Object]),
        ("update_all", vec![Rule::Sometimes, Rule::Boolean]),
        ("dry_run", vec![Rule::Sometimes, Rule::Boolean]),
    ]);
    input::validate(&input, rules).await?;

    let filters = internal_filters(&input);
    let update_all = is_true(&input, "update_all");
    let dry_run = is_true(&input, "dry_run");
    if filters.is_empty() && !update_all {
        return Err(input::invalid(
            "filters",
            "At least one filter is required unless update_all is true.",
        ));
    }

    let rows = rows::runtime_update(
        &table,
        &filters,
        internal_match_type(&input),
        &values(&input),
        dry_run,
        update_all,
        true,
    )
    .await?;

    Ok(Json(json!({
        "updated": affected_count(&rows, dry_run),
        "rows": rows,
    })))
}

pub async fn upsert(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<DataTableParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::Update).await?;
    let input = input::all(&request);
    let mut rules = filter_rules(true);
    rules.extend([
        ("values", vec![Rule::Required, Rule::Array, Rule::Object]),
        ("dry_run", vec![Rule::Sometimes, Rule::Boolean]),
    ]);
    input::validate(&input, rules).await?;

    let dry_run = is_true(&input, "dry_run");
    let rows = rows::runtime_upsert(
        &table,
        &internal_filters(&input),
        internal_match_type(&input),
        &values(&input),
        dry_run,
        true,
    )
    .await?;

    Ok(Json(json!({
        "affected": affected_count(&rows, dry_run),
        "rows": rows,
    })))
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<RowParams>,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::Update).await?;
    rows::delete(&table, api_row_id(&params.row)?).await?;

    Ok(Json(json!({ "message": "Data table row deleted." })))
}

pub async fn destroy_filtered(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<DataTableParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::Update).await?;
    let input = input::all(&request);
    let mut rules = filter_rules(false);
    rules.extend([
        ("ids", vec![Rule::Sometimes, Rule::Array, Rule::Min(1), Rule::Max(100)]),
        (
            "ids.*",
            vec![Rule::Required, Rule::Integer, Rule::Min(1), Rule::Distinct],
        ),
        ("dry_run", vec![Rule::Sometimes, Rule::Boolean]),
    ]);
    input::validate(&input, rules).await?;

    let dry_run = is_true(&input, "dry_run");
    if input.get("ids").is_some_and(|ids| !ids.is_null()) {
        let ids: Vec<i64> = list_values(input.get("ids"))
            .iter()
            .filter_map(|id| match id {
                Value::Number(number) => number.as_i64(),
                Value::String(text) => text.trim().parse().ok(),
                _ => None,
            })
            .collect();

        if dry_run {
            let mut states = Vec::with_capacity(ids.len() * 2);
            for row_id in &ids {
                let Value::Object(before) = rows::find_named(&table, *row_id).await? else {
                    continue;
                };
                let mut after: Map<String, Value> = before.keys().map(|key| (key.clone(), Value::Null)).collect();
                let mut before = before;
                before.insert("dry_run_state".to_owned(), json!("before"));
                after.insert("dry_run_state".to_owned(), json!("after"));
                states.push(Value::Object(before));
                states.push(Value::Object(after));
            }

            return Ok(Json(json!({
                "deleted": ids.len(),
                "rows": states,
            })));
        }

        let deleted = rows::delete_many(&table, &ids).await?;

        return Ok(Json(json!({ "deleted": deleted })));
    }

    let filters = internal_filters(&input);
    if filters.is_empty() {
        return Err(input::invalid("filters", "At least one filter or row ID is required."));
    }

    let rows = rows::runtime_delete(&table, &filters, internal_match_type(&input), dry_run).await?;

    Ok(Json(json!({
        "deleted": affected_count(&rows, dry_run),
        "rows": rows,
    })))
}

/// Streams every matching row as a CSV, JSON or XML file named after the table.
pub async fn export(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<DataTableParams>,
    request: Request,
) -> laravel::Result<Response> {
    let table = api_data_table(&params.data_table, &user, Ability::View).await?;
    let input = input::all(&request);
    let mut rules = filter_rules(false);
    rules.extend([
        ("format", vec![Rule::Sometimes, Rule::one_of(export::FORMATS)]),
        ("ids", vec![Rule::Sometimes, Rule::Array, Rule::Min(1), Rule::Max(1000)]),
        (
            "ids.*",
            vec![Rule::Required, Rule::Integer, Rule::Min(1), Rule::Distinct],
        ),
    ]);
    input::validate(&input, rules).await?;

    let format = input::string(&input, "format").unwrap_or_else(|| "csv".to_owned());
    let row_ids: Option<Vec<i64>> = input.get("ids").filter(|ids| !ids.is_null()).map(|ids| {
        list_values(Some(ids))
            .iter()
            .filter_map(|id| match id {
                Value::Number(number) => number.as_i64(),
                Value::String(text) => text.trim().parse().ok(),
                _ => None,
            })
            .collect()
    });
    let columns = columns_of(&table).await?;
    let rows = rows::export_rows_named(
        &table,
        &internal_filters(&input),
        internal_match_type(&input),
        row_ids.as_deref(),
    )
    .await?;
    let filename = export::filename(&table.name, &table.id, &format);
    let disposition = format!("attachment; filename={filename}");

    Ok(Download::try_stream(
        filename,
        export::write(&format, rows, columns, table.name.clone()),
    )
    .content_type(export::content_type(&format))
    .into_response()
    .with_headers([("content-disposition", disposition)]))
}

fn filter_rules(require_filters: bool) -> Vec<(&'static str, Vec<Rule>)> {
    let mut filters = vec![
        if require_filters {
            Rule::Required
        } else {
            Rule::Sometimes
        },
        Rule::Array,
        Rule::Max(20),
    ];
    if require_filters {
        filters.push(Rule::Min(1));
    }

    vec![
        ("filters", filters),
        ("filters.*.column", vec![Rule::Required, Rule::String, Rule::Max(63)]),
        (
            "filters.*.operator",
            vec![Rule::Required, Rule::one_of(FILTER_OPERATORS)],
        ),
        ("filters.*.value", vec![Rule::Sometimes, Rule::Nullable]),
        ("match_type", vec![Rule::Sometimes, Rule::one_of(["all", "any"])]),
    ]
}

/// The list items of an array, or the values of an associative one.
fn list_values(value: Option<&Value>) -> Vec<Value> {
    match value {
        Some(Value::Array(items)) => items.clone(),
        Some(Value::Object(items)) => items.values().cloned().collect(),
        _ => Vec::new(),
    }
}

fn values(input: &Map<String, Value>) -> Value {
    input
        .get("values")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()))
}

/// A validated `boolean` counts only when it is literally `true`.
fn is_true(input: &Map<String, Value>, key: &str) -> bool {
    input.get(key) == Some(&Value::Bool(true))
}

fn internal_filters(input: &Map<String, Value>) -> Vec<RuntimeFilter> {
    list_values(input.get("filters"))
        .iter()
        .map(|filter| {
            let operator = filter.get("operator").and_then(Value::as_str).unwrap_or_default();
            RuntimeFilter {
                key_name: filter
                    .get("column")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                condition: match operator {
                    "is_empty" => "isEmpty",
                    "is_not_empty" => "isNotEmpty",
                    "is_true" => "isTrue",
                    "is_false" => "isFalse",
                    other => other,
                }
                .to_owned(),
                key_value: filter.get("value").cloned().unwrap_or(Value::Null),
            }
        })
        .collect()
}

fn internal_match_type(input: &Map<String, Value>) -> &'static str {
    match input.get("match_type").and_then(Value::as_str) {
        Some("any") => "anyCondition",
        _ => "allConditions",
    }
}

fn affected_count(rows: &[Value], dry_run: bool) -> usize {
    if dry_run { rows.len() / 2 } else { rows.len() }
}
