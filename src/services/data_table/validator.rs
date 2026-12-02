use std::collections::HashSet;
use std::sync::LazyLock;

use laravel::validation::InvalidInput;
use regex::Regex;
use serde_json::{Map, Value};

use crate::enums::DataTableColumnType;
use crate::models::DataTableColumn;
use crate::services::data_table::time;

const RESERVED: [&str; 3] = ["id", "created_at", "updated_at"];

static ISO_DATETIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})\n?$").expect("valid regex")
});

/// Checks row values keyed by column ID and returns them keyed by column name, in column order.
/// Columns left out are `null`, unless the update is `partial`.
pub fn validate(
    columns: &[DataTableColumn],
    values: &Map<String, Value>,
    partial: bool,
) -> laravel::Result<Map<String, Value>> {
    let ids: HashSet<&str> = columns.iter().map(|column| column.id.as_str()).collect();
    let unknown = values.keys().any(|key| !ids.contains(key.as_str()));
    let reserved = values.keys().any(|key| RESERVED.contains(&key.to_lowercase().as_str()));
    if unknown || reserved {
        return Err(invalid("values", "The row contains unknown or reserved columns."));
    }

    let mut normalized = Map::new();
    for column in columns {
        match values.get(&column.id) {
            Some(value) => {
                normalized.insert(column.name.clone(), normalize(column, value)?);
            }
            None if !partial => {
                normalized.insert(column.name.clone(), Value::Null);
            }
            None => {}
        }
    }

    Ok(normalized)
}

/// Checks row values keyed by column name, matching names regardless of case.
pub fn validate_named(
    columns: &[DataTableColumn],
    values: &Value,
    partial: bool,
) -> laravel::Result<Map<String, Value>> {
    let empty = Map::new();
    let values = match values {
        Value::Object(values) => values,
        Value::Array(items) if items.is_empty() => &empty,
        _ => return Err(invalid("values", "Data table column names must be strings.")),
    };
    if values.keys().any(|key| is_integer_key(key)) {
        return Err(invalid("values", "Data table column names must be strings."));
    }

    let lowered: Vec<String> = values.keys().map(|key| key.to_lowercase()).collect();
    if lowered.iter().collect::<HashSet<_>>().len() != lowered.len() {
        return Err(invalid(
            "values",
            "Data table column names must be unique ignoring case.",
        ));
    }

    let names: HashSet<String> = columns.iter().map(|column| column.name.to_lowercase()).collect();
    let reserved = lowered.iter().any(|key| RESERVED.contains(&key.as_str()));
    let unknown = lowered.iter().any(|key| !names.contains(key));
    if unknown || reserved {
        return Err(invalid("values", "The row contains unknown or reserved columns."));
    }

    let mut normalized = Map::new();
    for column in columns {
        let matching = values
            .iter()
            .find(|(key, _)| key.to_lowercase() == column.name.to_lowercase());
        match matching {
            Some((_, value)) => {
                normalized.insert(column.name.clone(), normalize(column, value)?);
            }
            None if !partial => {
                normalized.insert(column.name.clone(), Value::Null);
            }
            None => {}
        }
    }

    Ok(normalized)
}

/// Checks many rows, reporting errors under `rows.{index}`.
pub fn validate_many(
    columns: &[DataTableColumn],
    rows: &[Map<String, Value>],
) -> laravel::Result<Vec<Map<String, Value>>> {
    rows.iter()
        .enumerate()
        .map(|(index, values)| validate(columns, values, false).map_err(|error| prefix_errors(error, index)))
        .collect()
}

pub fn validate_many_named(columns: &[DataTableColumn], rows: &[Value]) -> laravel::Result<Vec<Map<String, Value>>> {
    rows.iter()
        .enumerate()
        .map(|(index, values)| validate_named(columns, values, false).map_err(|error| prefix_errors(error, index)))
        .collect()
}

pub fn invalid(field: impl Into<String>, message: impl Into<String>) -> laravel::Error {
    InvalidInput::new().with(field.into(), message.into()).into()
}

fn normalize(column: &DataTableColumn, value: &Value) -> laravel::Result<Value> {
    if value.is_null() {
        return Ok(Value::Null);
    }

    match column.kind {
        DataTableColumnType::String => match value {
            Value::String(_) => Ok(value.clone()),
            _ => Err(invalid_value(column, "a string")),
        },
        DataTableColumnType::Number => match value {
            Value::Number(_) => Ok(value.clone()),
            _ => Err(invalid_value(column, "a number")),
        },
        DataTableColumnType::Boolean => match value {
            Value::Bool(_) => Ok(value.clone()),
            _ => Err(invalid_value(column, "a boolean")),
        },
        DataTableColumnType::Datetime => {
            let Value::String(text) = value else {
                return Err(invalid_value(column, "an ISO 8601 datetime"));
            };
            if !ISO_DATETIME.is_match(text) {
                return Err(invalid_value(column, "an ISO 8601 datetime"));
            }

            time::parse(text)
                .map(|timestamp| Value::String(time::iso8601(timestamp)))
                .ok_or_else(|| invalid_value(column, "an ISO 8601 datetime"))
        }
    }
}

fn invalid_value(column: &DataTableColumn, expected: &str) -> laravel::Error {
    invalid(
        format!("values.{}", column.name),
        format!("The {} value must be {expected}.", column.name),
    )
}

fn prefix_errors(error: laravel::Error, index: usize) -> laravel::Error {
    let Some(errors) = error.downcast_ref::<InvalidInput>() else {
        return error;
    };

    let mut prefixed = InvalidInput::new();
    for (field, messages) in errors.errors() {
        for message in messages {
            prefixed.add(format!("rows.{index}.{field}"), message.clone());
        }
    }

    prefixed.into()
}

/// Whether a JSON object key would decode as an integer array key, which isn't a column name.
pub fn is_integer_key(key: &str) -> bool {
    let digits = key.strip_prefix('-').unwrap_or(key);
    !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'))
        && key != "-0"
        && key.parse::<i64>().is_ok()
}
