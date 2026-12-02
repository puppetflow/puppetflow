//! Laravel's validation rules applied to tool arguments. Clients only see the first error, so each
//! check fails with the message of the first rule its argument breaks; checking the arguments in
//! the order their rules are declared reports the same message Laravel would.

use laravel::db::{self, col};
use regex::Regex;
use serde_json::Value;

use crate::services::mcp::tools::{McpArguments, invalid};
use crate::support::coerce;

pub enum Rule<'a> {
    Sometimes,
    Nullable,
    Required,
    Present,
    String,
    Integer,
    Boolean,
    Array,
    /// An array whose keys are all in the list.
    ArrayKeys(&'a [&'a str]),
    Min(i64),
    Max(i64),
    In(&'a [&'a str]),
    /// A pattern written for the `regex` crate.
    Regex(&'a str),
    /// No other entry of the list holds the same value.
    Distinct,
    Exists {
        table: &'a str,
        column: &'a str,
        workspace_id: Option<&'a str>,
    },
    Unique {
        table: &'a str,
        column: &'a str,
        workspace_id: Option<&'a str>,
        ignore_id: Option<&'a str>,
    },
}

/// Checks a top-level argument.
pub async fn check(arguments: &McpArguments, field: &str, rules: &[Rule<'_>]) -> laravel::Result<()> {
    let label = field.replace('_', " ");
    match failure(&label, arguments.get(field), rules, &[]).await? {
        Some(message) => Err(invalid(field, &message)),
        None => Ok(()),
    }
}

/// Checks every entry of a list argument, as Laravel checks `field.*`.
pub async fn check_each(arguments: &McpArguments, field: &str, rules: &[Rule<'_>]) -> laravel::Result<()> {
    let Some(list) = arguments.get(field).filter(|value| coerce::is_array(value)) else {
        return Ok(());
    };
    let entries = coerce::array_entries(list);
    for (key, value) in &entries {
        let others: Vec<&Value> = entries
            .iter()
            .filter(|(other, _)| other != key)
            .map(|(_, value)| *value)
            .collect();
        let attribute = format!("{field}.{key}");
        if let Some(message) = failure(&attribute.replace('_', " "), Some(value), rules, &others).await? {
            return Err(invalid(&attribute, &message));
        }
    }

    Ok(())
}

/// Checks one key of every entry of a list argument, as Laravel checks `field.*.key`.
pub async fn check_each_key(
    arguments: &McpArguments,
    field: &str,
    key: &str,
    rules: &[Rule<'_>],
) -> laravel::Result<()> {
    let Some(list) = arguments.get(field).filter(|value| coerce::is_array(value)) else {
        return Ok(());
    };
    for (index, entry) in coerce::array_entries(list) {
        let attribute = format!("{field}.{index}.{key}");
        let value = coerce::array_get(entry, key).filter(|_| coerce::is_array(entry));
        if let Some(message) = failure(&attribute.replace('_', " "), value, rules, &[]).await? {
            return Err(invalid(&attribute, &message));
        }
    }

    Ok(())
}

/// `(int) $value`, or the default when the argument is missing or null.
pub fn int(arguments: &McpArguments, key: &str, default: i64) -> i64 {
    match arguments.get(key) {
        None | Some(Value::Null) => default,
        Some(Value::Bool(flag)) => i64::from(*flag),
        Some(value) => coerce::to_int(value).unwrap_or(0),
    }
}

/// Whether the argument was sent, `null` included.
pub fn has(arguments: &McpArguments, key: &str) -> bool {
    arguments.contains_key(key)
}

async fn failure(
    label: &str,
    value: Option<&Value>,
    rules: &[Rule<'_>],
    others: &[&Value],
) -> laravel::Result<Option<String>> {
    if value.is_none() && rules.iter().any(|rule| matches!(rule, Rule::Sometimes)) {
        return Ok(None);
    }
    let nullable = rules.iter().any(|rule| matches!(rule, Rule::Nullable));

    for rule in rules {
        let implicit = matches!(rule, Rule::Required | Rule::Present);
        let Some(value) = value else {
            if implicit {
                return Ok(Some(message(label, rule, rules)));
            }
            continue;
        };
        if !implicit && (is_blank_string(value) || (nullable && value.is_null())) {
            continue;
        }
        if !passes(rule, value, rules, others).await? {
            return Ok(Some(message(label, rule, rules)));
        }
    }

    Ok(None)
}

async fn passes(rule: &Rule<'_>, value: &Value, rules: &[Rule<'_>], others: &[&Value]) -> laravel::Result<bool> {
    Ok(match rule {
        Rule::Sometimes | Rule::Nullable | Rule::Present => true,
        Rule::Required => !(value.is_null() || is_blank_string(value) || coerce::is_empty_array(value)),
        Rule::String => value.is_string(),
        Rule::Integer => is_integer(value),
        Rule::Boolean => is_boolean(value),
        Rule::Array => coerce::is_array(value),
        Rule::ArrayKeys(keys) => {
            coerce::is_array(value)
                && coerce::array_entries(value)
                    .iter()
                    .all(|(key, _)| keys.contains(&key.as_str()))
        }
        Rule::Min(min) => size(value, rules) >= *min as f64,
        Rule::Max(max) => size(value, rules) <= *max as f64,
        Rule::In(allowed) => !coerce::is_array(value) && allowed.contains(&text(value).as_str()),
        Rule::Regex(pattern) => {
            (value.is_string() || value.is_number())
                && Regex::new(pattern)
                    .map_err(|error| laravel::Error::msg(error.to_string()))?
                    .is_match(&text(value))
        }
        Rule::Distinct => !others.iter().any(|other| same(value, other)),
        &Rule::Exists {
            table,
            column,
            workspace_id,
        } => {
            !coerce::is_array(value)
                && db::table(table)
                    .filter(col(column).eq(text(value)))
                    .filter(workspace_id.map(|workspace_id| col("workspace_id").eq(workspace_id)))
                    .exists()
                    .await?
        }
        &Rule::Unique {
            table,
            column,
            workspace_id,
            ignore_id,
        } => {
            !db::table(table)
                .filter(col(column).eq(text(value)))
                .filter(workspace_id.map(|workspace_id| col("workspace_id").eq(workspace_id)))
                .filter(ignore_id.map(|id| col("id").ne(id)))
                .exists()
                .await?
        }
    })
}

fn message(label: &str, rule: &Rule<'_>, rules: &[Rule<'_>]) -> String {
    let kind = kind(rules);
    match rule {
        Rule::Required => format!("The {label} field is required."),
        Rule::Present => format!("The {label} field must be present."),
        Rule::String => format!("The {label} field must be a string."),
        Rule::Integer => format!("The {label} field must be an integer."),
        Rule::Boolean => format!("The {label} field must be true or false."),
        Rule::Array | Rule::ArrayKeys(_) => format!("The {label} field must be an array."),
        Rule::Min(min) => match kind {
            Kind::Numeric => format!("The {label} field must be at least {min}."),
            Kind::Array => format!("The {label} field must have at least {min} items."),
            Kind::String => format!("The {label} field must be at least {min} characters."),
        },
        Rule::Max(max) => match kind {
            Kind::Numeric => format!("The {label} field must not be greater than {max}."),
            Kind::Array => format!("The {label} field must not have more than {max} items."),
            Kind::String => format!("The {label} field must not be greater than {max} characters."),
        },
        Rule::In(_) | Rule::Exists { .. } => format!("The selected {label} is invalid."),
        Rule::Regex(_) => format!("The {label} field format is invalid."),
        Rule::Distinct => format!("The {label} field has a duplicate value."),
        Rule::Unique { .. } => format!("The {label} has already been taken."),
        Rule::Sometimes | Rule::Nullable => String::new(),
    }
}

enum Kind {
    Numeric,
    Array,
    String,
}

fn kind(rules: &[Rule<'_>]) -> Kind {
    if rules.iter().any(|rule| matches!(rule, Rule::Integer)) {
        Kind::Numeric
    } else if rules
        .iter()
        .any(|rule| matches!(rule, Rule::Array | Rule::ArrayKeys(_)))
    {
        Kind::Array
    } else {
        Kind::String
    }
}

fn size(value: &Value, rules: &[Rule<'_>]) -> f64 {
    if matches!(kind(rules), Kind::Numeric) && coerce::is_numeric(value) {
        return match value {
            Value::Number(number) => number.as_f64().unwrap_or_default(),
            _ => coerce::trim(&text(value)).parse().unwrap_or_default(),
        };
    }
    if coerce::is_array(value) {
        return coerce::array_len(value) as f64;
    }

    text(value).chars().count() as f64
}

/// The value cast to a PHP string.
fn text(value: &Value) -> String {
    coerce::scalar_string(value).unwrap_or_default()
}

fn is_blank_string(value: &Value) -> bool {
    matches!(value, Value::String(text) if coerce::trim(text).is_empty())
}

fn same(value: &Value, other: &Value) -> bool {
    match (coerce::scalar_string(value), coerce::scalar_string(other)) {
        (Some(value), Some(other)) => value == other,
        _ => value == other,
    }
}

/// `FILTER_VALIDATE_INT`, which also accepts `true` and whole floats.
fn is_integer(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::Number(number) => match number.as_f64() {
            _ if number.as_i64().is_some() => true,
            Some(float) if number.is_f64() => float.fract() == 0.0 && float.abs() < 1e15,
            _ => false,
        },
        Value::String(text) => {
            let text = text.trim_matches([' ', '\t', '\n', '\r', '\x0B']);
            let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
            !digits.is_empty()
                && digits.bytes().all(|byte| byte.is_ascii_digit())
                && (digits == "0" || !digits.starts_with('0'))
                && text.parse::<i64>().is_ok()
        }
        _ => false,
    }
}

fn is_boolean(value: &Value) -> bool {
    match value {
        Value::Bool(_) => true,
        Value::Number(number) => matches!(number.as_i64(), Some(0 | 1)) && !number.is_f64(),
        Value::String(text) => text == "0" || text == "1",
        _ => false,
    }
}
