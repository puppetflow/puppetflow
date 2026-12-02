//! Request input as one JSON object (query string merged under the body) and rule checks that
//! report the same messages as the API has always returned.

use std::sync::LazyLock;

use laravel::db::{self, col};
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use regex::Regex;
use serde_json::{Map, Value};

use crate::services::data_table::time;

/// The query string and the body, the body winning on conflicting keys.
pub fn all(request: &Request) -> Map<String, Value> {
    let mut input = query(request);
    let body: Map<String, Value> = request.parse().unwrap_or_default();
    input.extend(body);

    input
}

/// The query string, nested on `key[sub]` brackets, with blank values read as null.
pub fn query(request: &Request) -> Map<String, Value> {
    let mut root = Value::Object(Map::new());
    for pair in request.uri().query().unwrap_or_default().split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode(key);
        let value = decode(value);
        let value = match value.trim() {
            "" => Value::Null,
            trimmed => Value::String(trimmed.to_owned()),
        };
        insert(&mut root, &segments(&key), value);
    }

    match lists(root) {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn decode(text: &str) -> String {
    let text = text.replace('+', " ");
    urlencoding::decode(&text).map_or(text.clone(), |decoded| decoded.into_owned())
}

fn segments(key: &str) -> Vec<String> {
    let Some(open) = key.find('[') else {
        return vec![key.to_owned()];
    };
    let mut segments = vec![key[..open].to_owned()];
    let mut rest = &key[open..];
    while let Some(stripped) = rest.strip_prefix('[') {
        let Some(close) = stripped.find(']') else {
            break;
        };
        segments.push(stripped[..close].to_owned());
        rest = &stripped[close + 1..];
    }

    segments
}

fn insert(target: &mut Value, segments: &[String], value: Value) {
    let Value::Object(map) = target else {
        return;
    };
    let Some((first, rest)) = segments.split_first() else {
        return;
    };
    let key = if first.is_empty() {
        next_index(map).to_string()
    } else {
        first.clone()
    };
    if rest.is_empty() {
        map.insert(key, value);
        return;
    }
    let child = map.entry(key).or_insert_with(|| Value::Object(Map::new()));
    if !child.is_object() {
        *child = Value::Object(Map::new());
    }
    insert(child, rest, value);
}

fn next_index(map: &Map<String, Value>) -> usize {
    map.keys()
        .filter_map(|key| key.parse::<usize>().ok())
        .max()
        .map_or(0, |max| max + 1)
}

/// Objects keyed `0..n` in order become lists, as PHP arrays do.
fn lists(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let is_list = !map.is_empty() && map.keys().enumerate().all(|(index, key)| *key == index.to_string());
            let entries = map.into_iter().map(|(key, value)| (key, lists(value)));
            if is_list {
                Value::Array(entries.map(|(_, value)| value).collect())
            } else {
                Value::Object(entries.collect())
            }
        }
        other => other,
    }
}

/// The value at a dotted path.
pub fn get<'a>(input: &'a Map<String, Value>, path: &str) -> Option<&'a Value> {
    let mut segments = path.split('.');
    let mut current = input.get(segments.next()?)?;
    for segment in segments {
        current = match current {
            Value::Object(map) => map.get(segment)?,
            Value::Array(items) => items.get(segment.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }

    Some(current)
}

pub fn string(input: &Map<String, Value>, path: &str) -> Option<String> {
    match get(input, path)? {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(if *flag { "1" } else { "" }.to_owned()),
        _ => None,
    }
}

pub fn int(input: &Map<String, Value>, path: &str) -> Option<i64> {
    get(input, path).and_then(as_int)
}

/// `$request->boolean()`.
pub fn boolean(input: &Map<String, Value>, path: &str) -> bool {
    match get(input, path) {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64() == Some(1.0),
        Some(Value::String(text)) => ["1", "true", "on", "yes"].contains(&text.to_lowercase().as_str()),
        _ => false,
    }
}

/// A validated `boolean` field is `true` only for `true`, `1` and `"1"`.
pub fn accepted_true(input: &Map<String, Value>, path: &str) -> bool {
    match get(input, path) {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_i64() == Some(1),
        Some(Value::String(text)) => text == "1",
        _ => false,
    }
}

/// `$request->integer($key, $default)`.
pub fn integer_or(input: &Map<String, Value>, path: &str, default: i64) -> i64 {
    match get(input, path) {
        None | Some(Value::Null) => default,
        Some(Value::Number(number)) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|float| float as i64))
            .unwrap_or(default),
        Some(Value::Bool(flag)) => i64::from(*flag),
        Some(Value::String(text)) => leading_int(text),
        _ => default,
    }
}

/// PHP's `intval` of a string: the leading integer, or 0.
fn leading_int(text: &str) -> i64 {
    let text = text.trim_start();
    let (sign, digits) = match text.as_bytes().first() {
        Some(b'-') => (-1, &text[1..]),
        Some(b'+') => (1, &text[1..]),
        _ => (1, text),
    };
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());

    digits[..end].parse::<i64>().map_or(0, |value| sign * value)
}

fn as_int(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64().or_else(|| {
            number
                .as_f64()
                .filter(|float| float.fract() == 0.0)
                .map(|float| float as i64)
        }),
        Value::String(text) => {
            let text = text.trim();
            let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
            let canonical = !digits.is_empty()
                && digits.bytes().all(|byte| byte.is_ascii_digit())
                && (digits == "0" || !digits.starts_with('0'));
            canonical.then(|| text.parse::<i64>().ok()).flatten()
        }
        Value::Bool(flag) => Some(i64::from(*flag)),
        _ => None,
    }
}

fn is_numeric(value: &Value) -> bool {
    match value {
        Value::Number(_) => true,
        Value::String(text) => text.trim().parse::<f64>().is_ok_and(f64::is_finite),
        _ => false,
    }
}

fn numeric_value(value: &Value) -> f64 {
    match value {
        Value::Number(number) => number.as_f64().unwrap_or_default(),
        Value::String(text) => text.trim().parse().unwrap_or_default(),
        _ => 0.0,
    }
}

/// One validation rule.
pub enum Rule {
    Required,
    RequiredWith(&'static str),
    RequiredWithout(&'static str),
    Present,
    Prohibited,
    Sometimes,
    Nullable,
    String,
    Integer,
    Boolean,
    Array,
    /// A list submitted as an associative array is rejected with the raw attribute name.
    Object,
    Min(i64),
    Max(i64),
    In(Vec<String>),
    Email,
    Uuid,
    Date,
    Regex(&'static Regex),
    Distinct,
    Exists {
        table: &'static str,
        column: &'static str,
        wheres: Vec<(&'static str, String)>,
    },
    Unique {
        table: &'static str,
        column: &'static str,
        ignore: Option<String>,
        wheres: Vec<(&'static str, String)>,
    },
}

impl Rule {
    pub fn one_of<I: IntoIterator<Item = S>, S: Into<String>>(values: I) -> Self {
        Self::In(values.into_iter().map(Into::into).collect())
    }

    pub fn exists(table: &'static str, column: &'static str) -> Self {
        Self::Exists {
            table,
            column,
            wheres: Vec::new(),
        }
    }

    pub fn exists_where(table: &'static str, column: &'static str, wheres: Vec<(&'static str, String)>) -> Self {
        Self::Exists { table, column, wheres }
    }

    pub fn unique(
        table: &'static str,
        column: &'static str,
        ignore: Option<String>,
        wheres: Vec<(&'static str, String)>,
    ) -> Self {
        Self::Unique {
            table,
            column,
            ignore,
            wheres,
        }
    }

    fn is_implicit(&self) -> bool {
        matches!(
            self,
            Self::Required | Self::RequiredWith(_) | Self::RequiredWithout(_) | Self::Present
        )
    }
}

pub static LOOKUP_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9_-]*\n?$").expect("valid pattern"));
pub static PRINTABLE_ASCII: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\x20-\x7E]+\n?$").expect("valid pattern"));
pub static BROWSER_LANGUAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(crate::support::browser_language::PATTERN).expect("valid pattern"));

/// Checks `input` against `rules` like Laravel's validator, failing with every message at once.
pub async fn validate(input: &Map<String, Value>, rules: Vec<(&str, Vec<Rule>)>) -> laravel::Result<()> {
    let errors = collect(input, rules).await?;
    if errors.is_empty() { Ok(()) } else { Err(errors.into()) }
}

/// The messages of every failing rule, without failing.
pub async fn collect(input: &Map<String, Value>, rules: Vec<(&str, Vec<Rule>)>) -> laravel::Result<InvalidInput> {
    let mut errors = InvalidInput::new();
    for (pattern, field_rules) in &rules {
        for attribute in expand(input, pattern) {
            check(input, pattern, &attribute, field_rules, &mut errors).await?;
        }
    }

    Ok(errors)
}

/// A validation error on one field.
pub fn invalid(field: &str, message: impl Into<String>) -> laravel::Error {
    InvalidInput::new().with(field, message).into()
}

fn expand(input: &Map<String, Value>, pattern: &str) -> Vec<String> {
    let Some(star) = pattern.find('*') else {
        return vec![pattern.to_owned()];
    };
    let prefix = pattern[..star].trim_end_matches('.');
    let rest = &pattern[star + 1..];
    let keys: Vec<String> = match get(input, prefix) {
        Some(Value::Array(items)) => (0..items.len()).map(|index| index.to_string()).collect(),
        Some(Value::Object(map)) => map.keys().cloned().collect(),
        _ => return Vec::new(),
    };

    keys.into_iter()
        .flat_map(|key| expand(input, &format!("{prefix}.{key}{rest}")))
        .collect()
}

async fn check(
    input: &Map<String, Value>,
    pattern: &str,
    attribute: &str,
    rules: &[Rule],
    errors: &mut InvalidInput,
) -> laravel::Result<()> {
    let value = get(input, attribute);
    if rules.iter().any(|rule| matches!(rule, Rule::Sometimes)) && value.is_none() {
        return Ok(());
    }
    let nullable = rules.iter().any(|rule| matches!(rule, Rule::Nullable));
    let numeric = rules.iter().any(|rule| matches!(rule, Rule::Integer));
    let label = if pattern.contains('*') {
        attribute.to_owned()
    } else {
        attribute.replace('_', " ")
    };
    let blank = match value {
        None => true,
        Some(Value::String(text)) => text.trim().is_empty(),
        _ => false,
    };

    let mut failed = false;
    for rule in rules {
        if !rule.is_implicit() && (blank || (nullable && value.is_some_and(Value::is_null))) {
            continue;
        }
        if failed && matches!(rule, Rule::Exists { .. } | Rule::Unique { .. }) {
            continue;
        }
        let Some(message) = failure(input, pattern, attribute, &label, value, rule, numeric).await? else {
            continue;
        };
        failed = true;
        errors.add(attribute, message);
        if rule.is_implicit() {
            break;
        }
    }

    Ok(())
}

async fn failure(
    input: &Map<String, Value>,
    pattern: &str,
    attribute: &str,
    label: &str,
    value: Option<&Value>,
    rule: &Rule,
    numeric: bool,
) -> laravel::Result<Option<String>> {
    let value = value.unwrap_or(&Value::Null);
    let message = match rule {
        Rule::Sometimes | Rule::Nullable => None,
        Rule::Required => (!filled(value)).then(|| format!("The {label} field is required.")),
        Rule::RequiredWith(other) => {
            let other_present = get(input, other).is_some_and(filled);
            (other_present && !filled(value)).then(|| {
                format!(
                    "The {label} field is required when {} is present.",
                    other.replace('_', " ")
                )
            })
        }
        Rule::RequiredWithout(other) => {
            let other_missing = !get(input, other).is_some_and(filled);
            (other_missing && !filled(value)).then(|| {
                format!(
                    "The {label} field is required when {} is not present.",
                    other.replace('_', " ")
                )
            })
        }
        Rule::Present => get(input, attribute)
            .is_none()
            .then(|| format!("The {label} field must be present.")),
        Rule::Prohibited => filled(value).then(|| format!("The {label} field is prohibited.")),
        Rule::String => (!value.is_string()).then(|| format!("The {label} field must be a string.")),
        Rule::Integer => as_int(value)
            .is_none()
            .then(|| format!("The {label} field must be an integer.")),
        Rule::Boolean => {
            let accepted = match value {
                Value::Bool(_) => true,
                Value::Number(number) => matches!(number.as_i64(), Some(0 | 1)),
                Value::String(text) => text == "0" || text == "1",
                _ => false,
            };
            (!accepted).then(|| format!("The {label} field must be true or false."))
        }
        Rule::Array => {
            (!value.is_array() && !value.is_object()).then(|| format!("The {label} field must be an array."))
        }
        Rule::Object => match value {
            Value::Array(items) if !items.is_empty() => Some(format!("The {attribute} field must be an object.")),
            _ => None,
        },
        Rule::Min(min) => {
            let (size, kind) = size(value, numeric);
            (size < *min as f64).then(|| match kind {
                Size::Numeric => format!("The {label} field must be at least {min}."),
                Size::Array => format!("The {label} field must have at least {min} items."),
                Size::String => format!("The {label} field must be at least {min} characters."),
            })
        }
        Rule::Max(max) => {
            let (size, kind) = size(value, numeric);
            (size > *max as f64).then(|| match kind {
                Size::Numeric => format!("The {label} field must not be greater than {max}."),
                Size::Array => format!("The {label} field must not have more than {max} items."),
                Size::String => format!("The {label} field must not be greater than {max} characters."),
            })
        }
        Rule::In(values) => {
            let allowed = match value {
                Value::String(text) => values.contains(text),
                Value::Number(number) => values.contains(&number.to_string()),
                Value::Bool(flag) => values.contains(&if *flag { "1" } else { "" }.to_owned()),
                _ => false,
            };
            (!allowed).then(|| format!("The selected {label} is invalid."))
        }
        Rule::Email => {
            let valid = value.as_str().is_some_and(is_email);
            (!valid).then(|| format!("The {label} field must be a valid email address."))
        }
        Rule::Uuid => {
            let valid = value.as_str().is_some_and(is_uuid);
            (!valid).then(|| format!("The {label} field must be a valid UUID."))
        }
        Rule::Date => {
            let valid = match value {
                Value::String(text) => time::parse(text).is_some(),
                Value::Number(_) => true,
                _ => false,
            };
            (!valid).then(|| format!("The {label} field must be a valid date."))
        }
        Rule::Regex(pattern) => {
            let valid = match value {
                Value::String(text) => pattern.is_match(text),
                Value::Number(number) => pattern.is_match(&number.to_string()),
                _ => false,
            };
            (!valid).then(|| format!("The {label} field format is invalid."))
        }
        Rule::Distinct => {
            let duplicated = expand(input, pattern)
                .iter()
                .filter(|other| other.as_str() != attribute)
                .filter_map(|other| get(input, other))
                .any(|other| loosely_equal(other, value));
            duplicated.then(|| format!("The {label} field has a duplicate value."))
        }
        Rule::Exists { table, column, wheres } => {
            let found = match scalar(value) {
                Some(text) => {
                    let mut query = db::table(*table).filter(col(*column).eq(text));
                    for (column, expected) in wheres {
                        query = query.filter(col(*column).eq(expected.as_str()));
                    }
                    query.exists().await?
                }
                None => false,
            };
            (!found).then(|| format!("The selected {label} is invalid."))
        }
        Rule::Unique {
            table,
            column,
            ignore,
            wheres,
        } => {
            let taken = match scalar(value) {
                Some(text) => {
                    let mut query = db::table(*table).filter(col(*column).eq(text));
                    if let Some(ignore) = ignore {
                        query = query.filter(col("id").ne(ignore.as_str()));
                    }
                    for (column, expected) in wheres {
                        query = query.filter(col(*column).eq(expected.as_str()));
                    }
                    query.exists().await?
                }
                None => false,
            };
            taken.then(|| format!("The {label} has already been taken."))
        }
    };

    Ok(message)
}

enum Size {
    Numeric,
    Array,
    String,
}

/// Laravel's `getSize`: a numeric value's own size only under a numeric rule, otherwise its
/// length, while the message stays the numeric one.
fn size(value: &Value, numeric: bool) -> (f64, Size) {
    if numeric {
        let size = if is_numeric(value) {
            numeric_value(value)
        } else {
            size(value, false).0
        };
        return (size, Size::Numeric);
    }
    match value {
        Value::Array(items) => (items.len() as f64, Size::Array),
        Value::Object(map) => (map.len() as f64, Size::Array),
        Value::String(text) => (text.chars().count() as f64, Size::String),
        Value::Number(number) => (number.to_string().chars().count() as f64, Size::String),
        Value::Bool(flag) => (if *flag { 1.0 } else { 0.0 }, Size::String),
        Value::Null => (0.0, Size::String),
    }
}

fn filled(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
        _ => true,
    }
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn loosely_equal(left: &Value, right: &Value) -> bool {
    match (scalar(left), scalar(right)) {
        (Some(left), Some(right)) => left == right,
        _ => left == right,
    }
}

fn is_email(text: &str) -> bool {
    let Some((local, domain)) = text.rsplit_once('@') else {
        return false;
    };

    !local.is_empty() && !domain.is_empty() && !text.chars().any(char::is_whitespace) && !domain.starts_with('.')
}

fn is_uuid(text: &str) -> bool {
    static UUID: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[\da-fA-F]{8}-[\da-fA-F]{4}-[\da-fA-F]{4}-[\da-fA-F]{4}-[\da-fA-F]{12}$").expect("valid pattern")
    });

    UUID.is_match(text)
}
