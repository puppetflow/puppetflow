// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::db::{self, Condition, Driver, Expr};
use serde::Serialize;
use serde_json::Value;

use crate::support::coerce;

const OPERATORS: [&str; 10] = [
    "contains",
    "equals",
    "not_equals",
    "starts_with",
    "ends_with",
    "gt",
    "gte",
    "lt",
    "lte",
    "exists",
];

const SOURCES: [&str; 3] = ["meta", "output", "input"];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MetadataFilter {
    pub key: String,
    pub operator: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// Matches runs with (`any`) or without (`none`) metadata; other values match everything.
pub fn presence(presence: Option<&str>) -> laravel::Result<Option<Condition>> {
    let has_meta = match db::default_connection()?.driver() {
        Driver::Postgres => db::raw!(
            "jsonb_typeof(COALESCE(flow_runs.meta::jsonb, '{{}}'::jsonb)) = 'object' AND COALESCE(flow_runs.meta::jsonb, '{{}}'::jsonb) <> '{{}}'::jsonb"
        ),
        _ => db::raw!(
            "CASE WHEN json_valid(flow_runs.meta) THEN json_type(flow_runs.meta) = 'object' AND json(flow_runs.meta) <> json('{{}}') ELSE 0 END"
        ),
    };

    Ok(match presence {
        Some("any") => Some(Condition::from(has_meta)),
        Some("none") => Some(db::col("flow_runs.meta").is_null() | !has_meta),
        _ => None,
    })
}

/// Matches runs whose metadata, output or input satisfy the filters, all of them or (`or`) any.
pub fn filters(filters: &[MetadataFilter], predicate: Option<&str>) -> laravel::Result<Option<Condition>> {
    if filters.is_empty() {
        return Ok(None);
    }

    let driver = db::default_connection()?.driver();
    let clauses = filters.iter().map(|filter| clause(driver, filter)).collect::<Vec<_>>();

    Ok(Some(if predicate == Some("or") {
        db::any(clauses)
    } else {
        db::all(clauses)
    }))
}

pub fn normalize(filters: &Value) -> Vec<MetadataFilter> {
    coerce::array_values(filters)
        .unwrap_or_default()
        .into_iter()
        .filter(|filter| coerce::is_array(filter))
        .filter_map(|filter| {
            let key = coerce::get_str(filter, "key").filter(|key| !key.is_empty())?;
            let operator = coerce::get_str(filter, "operator")
                .filter(|operator| OPERATORS.contains(operator))
                .unwrap_or("contains");
            let value = if operator == "exists" {
                None
            } else {
                Some(coerce::get(filter, "value").and_then(coerce::scalar_string)?)
            };

            Some(MetadataFilter {
                key: key.to_owned(),
                operator: operator.to_owned(),
                value,
            })
        })
        .collect()
}

fn clause(driver: Driver, filter: &MetadataFilter) -> Condition {
    db::any(
        SOURCES
            .iter()
            .map(|column| comparison(driver, json_scalar(driver, column, &filter.key), filter))
            .collect::<Vec<_>>(),
    )
}

fn json_scalar(driver: Driver, column: &str, key: &str) -> Expr {
    let key = key.to_owned();
    let raw = match (driver, column) {
        (Driver::Postgres, "meta") => db::raw!("flow_runs.meta::jsonb ->> {key}"),
        (Driver::Postgres, "output") => db::raw!("flow_runs.output::jsonb ->> {key}"),
        (Driver::Postgres, _) => db::raw!("flow_runs.input::jsonb ->> {key}"),
        (_, "meta") => db::raw!("CASE WHEN json_valid(flow_runs.meta) THEN CAST(flow_runs.meta ->> {key} AS TEXT) END"),
        (_, "output") => {
            db::raw!("CASE WHEN json_valid(flow_runs.output) THEN CAST(flow_runs.output ->> {key} AS TEXT) END")
        }
        _ => db::raw!("CASE WHEN json_valid(flow_runs.input) THEN CAST(flow_runs.input ->> {key} AS TEXT) END"),
    };

    Expr::from(raw)
}

fn comparison(driver: Driver, expression: Expr, filter: &MetadataFilter) -> Condition {
    let value = filter.value.clone().unwrap_or_default();
    let like = |expression: Expr, pattern: String| match driver {
        Driver::Postgres => expression.like_case_sensitive(pattern),
        _ => expression.like(pattern),
    };

    match filter.operator.as_str() {
        "exists" => expression.is_not_null(),
        "equals" => expression.eq(value),
        "not_equals" => expression.ne(value),
        "starts_with" => like(expression, format!("{value}%")),
        "ends_with" => like(expression, format!("%{value}")),
        "gt" => expression.gt(value),
        "gte" => expression.ge(value),
        "lt" => expression.lt(value),
        "lte" => expression.le(value),
        _ => like(expression, format!("%{value}%")),
    }
}
