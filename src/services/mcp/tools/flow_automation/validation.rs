use laravel::validation::{Rule as FrameworkRule, Rules};
use serde_json::{Map, Value};

use super::super::invalid;
use crate::support::coerce;

/// The Laravel rules the tool arguments are checked with.
pub enum Rule<'a> {
    Required,
    Sometimes,
    Nullable,
    Prohibited,
    String,
    Boolean,
    Array,
    ArrayKeys(&'a [&'a str]),
    Max(usize),
    In(&'a [String]),
    Url,
    NotMatching(fn(&str) -> bool),
}

impl Rule<'_> {
    fn is_implicit(&self) -> bool {
        matches!(self, Self::Required | Self::Prohibited)
    }
}

/// Checks one field like Laravel's validator, failing with the field's first message. `attribute`
/// is the name messages show.
pub async fn check(data: &Map<String, Value>, path: &str, attribute: &str, rules: &[Rule<'_>]) -> laravel::Result<()> {
    let value = lookup(data, path);
    if value.is_none() && rules.iter().any(|rule| matches!(rule, Rule::Sometimes)) {
        return Ok(());
    }
    let nullable = rules.iter().any(|rule| matches!(rule, Rule::Nullable));

    for rule in rules {
        if matches!(rule, Rule::Sometimes | Rule::Nullable) {
            continue;
        }
        if !rule.is_implicit() {
            let Some(value) = value else {
                continue;
            };
            if value.as_str().is_some_and(|text| coerce::trim(text).is_empty()) || (nullable && value.is_null()) {
                continue;
            }
        }
        if !passes(rule, value).await {
            return Err(invalid(path, &message(rule, attribute, value)));
        }
    }

    Ok(())
}

/// The value at a dotted path, `None` when the path is missing.
pub fn lookup<'a>(data: &'a Map<String, Value>, path: &str) -> Option<&'a Value> {
    let mut segments = path.split('.');
    let mut value = data.get(segments.next()?)?;
    for segment in segments {
        value = coerce::array_get(value, segment)?;
    }

    Some(value)
}

/// The fields of `keys` the input has, as Laravel returns validated data.
pub fn validated(data: &Map<String, Value>, keys: &[&str]) -> Map<String, Value> {
    keys.iter()
        .filter_map(|key| data.get(*key).map(|value| ((*key).to_owned(), value.clone())))
        .collect()
}

/// A value the `boolean` rule accepted, as stored.
pub fn boolean(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_i64() == Some(1),
        Value::String(text) => text == "1",
        _ => false,
    }
}

async fn passes(rule: &Rule<'_>, value: Option<&Value>) -> bool {
    let present = || value.unwrap_or(&Value::Null);
    match rule {
        Rule::Required => is_filled(value),
        Rule::Prohibited => !is_filled(value),
        Rule::Sometimes | Rule::Nullable => true,
        Rule::String => present().is_string(),
        Rule::Boolean => match present() {
            Value::Bool(_) => true,
            Value::Number(number) => matches!(number.as_i64(), Some(0 | 1)),
            Value::String(text) => text == "0" || text == "1",
            _ => false,
        },
        Rule::Array => coerce::is_array(present()),
        Rule::ArrayKeys(keys) => {
            let value = present();
            coerce::is_array(value)
                && coerce::array_entries(value)
                    .iter()
                    .all(|(key, _)| keys.contains(&key.as_str()))
        }
        Rule::Max(max) => size(present()) <= *max,
        Rule::In(allowed) => {
            let value = present();
            !coerce::is_array(value) && allowed.contains(&coerce::scalar_string(value).unwrap_or_default())
        }
        Rule::Url => match present() {
            Value::String(url) => valid_url(url).await,
            _ => false,
        },
        Rule::NotMatching(matches) => match present() {
            Value::String(text) => !matches(text),
            value @ Value::Number(_) => !matches(&coerce::scalar_string(value).unwrap_or_default()),
            _ => false,
        },
    }
}

fn message(rule: &Rule<'_>, attribute: &str, value: Option<&Value>) -> String {
    match rule {
        Rule::Required => format!("The {attribute} field is required."),
        Rule::Prohibited => format!("The {attribute} field is prohibited."),
        Rule::String => format!("The {attribute} field must be a string."),
        Rule::Boolean => format!("The {attribute} field must be true or false."),
        Rule::Array | Rule::ArrayKeys(_) => format!("The {attribute} field must be an array."),
        Rule::Max(max) if value.is_some_and(coerce::is_array) => {
            format!("The {attribute} field must not have more than {max} items.")
        }
        Rule::Max(max) => format!("The {attribute} field must not be greater than {max} characters."),
        Rule::In(_) => format!("The selected {attribute} is invalid."),
        Rule::Url => format!("The {attribute} field must be a valid URL."),
        Rule::NotMatching(_) => format!("The {attribute} field format is invalid."),
        Rule::Sometimes | Rule::Nullable => String::new(),
    }
}

fn is_filled(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::String(text)) => !coerce::trim(text).is_empty(),
        Some(value) if coerce::is_array(value) => !coerce::is_empty_array(value),
        Some(_) => true,
    }
}

fn size(value: &Value) -> usize {
    match value {
        Value::Array(_) | Value::Object(_) => coerce::array_len(value),
        Value::String(text) => text.chars().count(),
        value => coerce::scalar_string(value).unwrap_or_default().chars().count(),
    }
}

async fn valid_url(url: &str) -> bool {
    let mut input = Map::new();
    input.insert("url".to_owned(), Value::String(url.to_owned()));

    Rules::new()
        .field("url", [FrameworkRule::url(["http", "https"])])
        .validate(&input)
        .await
        .is_ok()
}
