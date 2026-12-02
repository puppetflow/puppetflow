use std::collections::BTreeMap;

use laravel::db::{self, Condition, col};
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

const FIELDS: [&str; 2] = ["country_code", "group"];

const OPERATORS: [&str; 2] = ["equals", "not_equals"];

const MAX_RULES: usize = 50;

#[derive(Clone, Debug)]
pub struct ProxyFilterRule {
    pub rule_group: i64,
    pub field: String,
    pub operator: String,
    pub value: String,
}

/// Normalizes a flow's proxy filter rules, or `None` without rules.
pub fn normalize(rules: Option<&Value>) -> laravel::Result<Option<Vec<ProxyFilterRule>>> {
    let rules = match rules {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(rules)) if rules.is_empty() => return Ok(None),
        Some(Value::Object(rules)) if rules.is_empty() => return Ok(None),
        Some(Value::Array(rules)) => rules.iter().collect::<Vec<_>>(),
        Some(Value::Object(rules)) => rules.values().collect(),
        Some(_) => return Err(invalid()),
    };
    if rules.len() > MAX_RULES {
        return Err(invalid());
    }

    rules
        .into_iter()
        .map(|rule| {
            let rule_group = rule.get("rule_group").and_then(Value::as_i64).filter(|group| {
                rule.get("rule_group").is_some_and(Value::is_i64) && (0..MAX_RULES as i64).contains(group)
            });
            let field = rule
                .get("field")
                .and_then(Value::as_str)
                .filter(|field| FIELDS.contains(field));
            let operator = rule
                .get("operator")
                .and_then(Value::as_str)
                .filter(|operator| OPERATORS.contains(operator));
            let value = rule.get("value").and_then(Value::as_str).map(str::trim);
            let (Some(rule_group), Some(field), Some(operator), Some(value)) = (rule_group, field, operator, value)
            else {
                return Err(invalid());
            };
            let is_country_code =
                |value: &str| value.len() == 2 && value.bytes().all(|byte| byte.is_ascii_alphabetic());
            if value.is_empty() || value.len() > 255 || (field == "country_code" && !is_country_code(value)) {
                return Err(invalid());
            }

            Ok(ProxyFilterRule {
                rule_group,
                field: field.to_owned(),
                operator: operator.to_owned(),
                value: if field == "country_code" {
                    value.to_uppercase()
                } else {
                    value.to_owned()
                },
            })
        })
        .collect::<laravel::Result<Vec<_>>>()
        .map(Some)
}

/// The normalized rules as stored in `flows.proxy_filter_rules`.
pub fn normalize_json(rules: Option<&Value>) -> laravel::Result<Value> {
    Ok(match normalize(rules)? {
        Some(rules) => Value::Array(
            rules
                .into_iter()
                .map(|rule| {
                    json!({
                        "rule_group": rule.rule_group,
                        "field": rule.field,
                        "operator": rule.operator,
                        "value": rule.value,
                    })
                })
                .collect(),
        ),
        None => Value::Null,
    })
}

/// The condition that keeps the workspace proxies matching the rules: the rules of a group must
/// all match, and any group may match.
pub fn condition(table: &str, rules: Option<&Value>) -> laravel::Result<Option<Condition>> {
    let Some(rules) = normalize(rules)? else {
        return Ok(None);
    };

    let mut groups: BTreeMap<i64, Vec<ProxyFilterRule>> = BTreeMap::new();
    for rule in rules {
        groups.entry(rule.rule_group).or_default().push(rule);
    }

    Ok(Some(db::any(groups.into_values().map(|rules| {
        db::all(rules.into_iter().map(|rule| {
            let column = format!("{table}.{}", rule.field);
            if rule.operator == "equals" {
                col(column).eq(rule.value)
            } else {
                col(&column).is_null() | col(&column).ne(rule.value)
            }
        }))
    }))))
}

fn invalid() -> laravel::Error {
    InvalidInput::new()
        .with("proxy_filter_rules", "The proxy filter rules are invalid.")
        .into()
}
