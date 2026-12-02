//! Validation of the loosely typed attribute maps that MCP tools and the public API pass to the flow
//! services, with the same rules and messages as request validation.

use laravel::validation::InvalidInput;
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Any,
    String,
    Boolean,
    Integer,
    Array,
}

#[derive(Clone, Debug)]
pub struct Field {
    name: String,
    kind: Kind,
    required: bool,
    sometimes: bool,
    nullable: bool,
    required_if: Option<(String, String)>,
    min: Option<i64>,
    max: Option<i64>,
    one_of: Option<Vec<String>>,
}

impl Field {
    pub fn new(name: &str, kind: Kind) -> Self {
        Self {
            name: name.to_owned(),
            kind,
            required: false,
            sometimes: false,
            nullable: false,
            required_if: None,
            min: None,
            max: None,
            one_of: None,
        }
    }

    pub fn string(name: &str) -> Self {
        Self::new(name, Kind::String)
    }

    pub fn boolean(name: &str) -> Self {
        Self::new(name, Kind::Boolean)
    }

    pub fn integer(name: &str) -> Self {
        Self::new(name, Kind::Integer)
    }

    pub fn array(name: &str) -> Self {
        Self::new(name, Kind::Array)
    }

    pub fn any(name: &str) -> Self {
        Self::new(name, Kind::Any)
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn required_when(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    pub fn sometimes(mut self) -> Self {
        self.sometimes = true;
        self
    }

    pub fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }

    pub fn required_if(mut self, other: &str, value: &str) -> Self {
        self.required_if = Some((other.to_owned(), value.to_owned()));
        self
    }

    pub fn min(mut self, min: i64) -> Self {
        self.min = Some(min);
        self
    }

    pub fn max(mut self, max: i64) -> Self {
        self.max = Some(max);
        self
    }

    pub fn one_of<S: Into<String>>(mut self, values: impl IntoIterator<Item = S>) -> Self {
        self.one_of = Some(values.into_iter().map(Into::into).collect());
        self
    }
}

/// Validates `input` against `fields`, returning the validated (and coerced) values of the fields
/// the input contains.
pub fn validate(input: &Map<String, Value>, fields: &[Field]) -> laravel::Result<Map<String, Value>> {
    validate_with(input, fields, Vec::new())
}

/// Like [`validate`], also reporting `extra` errors from checks of their own, such as custom rules,
/// for fields that passed their basic rules.
pub fn validate_with(
    input: &Map<String, Value>,
    fields: &[Field],
    extra: Vec<(String, String)>,
) -> laravel::Result<Map<String, Value>> {
    let mut errors = InvalidInput::new();
    let mut failed = false;
    let mut validated = Map::new();
    let mut failed_fields = Vec::new();

    for field in fields {
        match check(input, field) {
            Ok(Some(value)) => {
                validated.insert(field.name.clone(), value);
            }
            Ok(None) => {}
            Err(message) => {
                failed = true;
                failed_fields.push(field.name.clone());
                errors = errors.with(field.name.clone(), message);
            }
        }
    }
    for (field, message) in extra {
        if !failed_fields.contains(&field) {
            failed = true;
            errors = errors.with(field, message);
        }
    }

    if failed {
        return Err(errors.into());
    }

    Ok(validated)
}

pub fn label(name: &str) -> String {
    name.replace('_', " ")
}

fn check(input: &Map<String, Value>, field: &Field) -> Result<Option<Value>, String> {
    let label = label(&field.name);
    let value = input.get(&field.name);
    if field.sometimes && value.is_none() {
        return Ok(None);
    }

    let required = field.required
        || field.required_if.as_ref().is_some_and(|(other, expected)| {
            input
                .get(other)
                .is_some_and(|actual| loose_string(actual).as_deref() == Some(expected))
        });
    let is_blank = value.is_none_or(is_empty);
    if required && is_blank {
        return Err(match &field.required_if {
            Some((other, expected)) if !field.required => {
                format!(
                    "The {label} field is required when {} is {expected}.",
                    self::label(other)
                )
            }
            _ => format!("The {label} field is required."),
        });
    }

    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() && field.nullable {
        return Ok(Some(Value::Null));
    }
    if matches!(value, Value::String(text) if text.trim().is_empty()) && field.kind != Kind::Array {
        return Ok(Some(value.clone()));
    }

    let value = match field.kind {
        Kind::Any => value.clone(),
        Kind::String => match value {
            Value::String(_) => value.clone(),
            _ => return Err(format!("The {label} field must be a string.")),
        },
        Kind::Boolean => match boolean(value) {
            Some(value) => Value::Bool(value),
            None => return Err(format!("The {label} field must be true or false.")),
        },
        Kind::Integer => match integer(value) {
            Some(value) => Value::from(value),
            None => return Err(format!("The {label} field must be an integer.")),
        },
        Kind::Array => match value {
            Value::Array(_) | Value::Object(_) => value.clone(),
            _ => return Err(format!("The {label} field must be an array.")),
        },
    };

    if let Some(min) = field.min {
        let too_small = match &value {
            Value::String(text) => (text.chars().count() as i64) < min,
            Value::Number(number) => number.as_f64().is_some_and(|number| number < min as f64),
            _ => false,
        };
        if too_small {
            return Err(match value {
                Value::String(_) => format!("The {label} field must be at least {min} characters."),
                _ => format!("The {label} field must be at least {min}."),
            });
        }
    }
    if let Some(max) = field.max {
        let too_large = match &value {
            Value::String(text) => (text.chars().count() as i64) > max,
            Value::Number(number) => number.as_f64().is_some_and(|number| number > max as f64),
            _ => false,
        };
        if too_large {
            return Err(match value {
                Value::String(_) => format!("The {label} field must not be greater than {max} characters."),
                _ => format!("The {label} field must not be greater than {max}."),
            });
        }
    }
    if let Some(allowed) = &field.one_of
        && !loose_string(&value).is_some_and(|value| allowed.contains(&value))
    {
        return Err(format!("The selected {label} is invalid."));
    }

    Ok(Some(value))
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(items) => items.is_empty(),
        _ => false,
    }
}

/// `true`, `false`, `1`, `0`, `"1"` and `"0"`.
pub fn boolean(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(value) => Some(*value),
        Value::Number(number) => match number.as_i64() {
            Some(1) => Some(true),
            Some(0) => Some(false),
            _ => None,
        },
        Value::String(text) => match text.as_str() {
            "1" => Some(true),
            "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

pub fn integer(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => {
            let text = text.trim();
            let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
            (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| text.parse().ok())
                .flatten()
        }
        _ => None,
    }
}

fn loose_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(true) => Some("1".to_owned()),
        Value::Bool(false) => Some("0".to_owned()),
        _ => None,
    }
}
