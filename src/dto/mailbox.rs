use serde_json::{Map, Value, json};

use crate::enums::{MailboxWatcherRuleField, MailboxWatcherRuleOperator};
use crate::support::coerce;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct UnexpectedValue(String);

#[derive(Clone, Debug, PartialEq)]
pub struct MailboxWatcherCreateData {
    pub name: String,
    pub mailbox_id: String,
    pub group: Option<String>,
    pub extract_enabled: bool,
    pub extract_mode: String,
    pub extract_expression: Option<String>,
    pub is_active: bool,
    pub timeout: Option<i64>,
    pub scope: String,
    pub team_id: Option<String>,
    pub has_rules: bool,
    pub rules: Option<Vec<MailboxWatcherRuleData>>,
}

impl MailboxWatcherCreateData {
    pub fn from_validated(validated: &Map<String, Value>) -> Result<Self, UnexpectedValue> {
        Ok(Self {
            name: required_string(validated.get("name"), "name")?,
            mailbox_id: required_string(validated.get("mailbox_id"), "mailbox_id")?,
            group: nullable_string(validated.get("group"), "group")?,
            extract_enabled: optional_bool(validated, "extract_enabled", false)?,
            extract_mode: optional_string(validated, "extract_mode", "regex")?,
            extract_expression: nullable_string(validated.get("extract_expression"), "extract_expression")?,
            is_active: optional_bool(validated, "is_active", true)?,
            timeout: nullable_int(validated.get("timeout"), "timeout")?,
            scope: optional_string(validated, "scope", "owner")?,
            team_id: nullable_string(validated.get("team_id"), "team_id")?,
            has_rules: validated.contains_key("rules"),
            rules: rules(validated.get("rules"))?,
        })
    }

    pub fn persistence_attributes(&self, owner_id: &str, team_id: Option<&str>) -> Map<String, Value> {
        Map::from_iter([
            ("user_id".to_owned(), json!(owner_id)),
            ("name".to_owned(), json!(self.name)),
            ("group".to_owned(), json!(self.group)),
            ("mailbox_id".to_owned(), json!(self.mailbox_id)),
            ("extract_enabled".to_owned(), json!(self.extract_enabled)),
            ("extract_mode".to_owned(), json!(self.extract_mode)),
            ("extract_expression".to_owned(), json!(self.extract_expression)),
            ("is_active".to_owned(), json!(self.is_active)),
            ("timeout".to_owned(), json!(self.timeout)),
            ("scope".to_owned(), json!(self.scope)),
            ("team_id".to_owned(), json!(team_id)),
        ])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MailboxWatcherPatchData {
    present_fields: Vec<String>,
    pub name: Option<String>,
    pub mailbox_id: Option<String>,
    pub group: Option<String>,
    pub extract_enabled: Option<bool>,
    pub extract_mode: Option<String>,
    pub extract_expression: Option<String>,
    pub is_active: Option<bool>,
    pub timeout: Option<i64>,
    pub scope: Option<String>,
    pub team_id: Option<String>,
    pub user_id: Option<String>,
    pub rules: Option<Vec<MailboxWatcherRuleData>>,
}

impl MailboxWatcherPatchData {
    pub fn from_validated(validated: &Map<String, Value>) -> Result<Self, UnexpectedValue> {
        Ok(Self {
            present_fields: validated.keys().cloned().collect(),
            name: nullable_string(validated.get("name"), "name")?,
            mailbox_id: nullable_string(validated.get("mailbox_id"), "mailbox_id")?,
            group: nullable_string(validated.get("group"), "group")?,
            extract_enabled: nullable_bool(validated.get("extract_enabled"), "extract_enabled")?,
            extract_mode: nullable_string(validated.get("extract_mode"), "extract_mode")?,
            extract_expression: nullable_string(validated.get("extract_expression"), "extract_expression")?,
            is_active: nullable_bool(validated.get("is_active"), "is_active")?,
            timeout: nullable_int(validated.get("timeout"), "timeout")?,
            scope: nullable_string(validated.get("scope"), "scope")?,
            team_id: nullable_string(validated.get("team_id"), "team_id")?,
            user_id: nullable_string(validated.get("user_id"), "user_id")?,
            rules: rules(validated.get("rules"))?,
        })
    }

    pub fn has(&self, field: &str) -> bool {
        self.present_fields.iter().any(|present| present == field)
    }

    /// The watcher columns the request sent, with `null` for fields it cleared.
    pub fn persistence_attributes(&self) -> Map<String, Value> {
        let candidates: [(&str, Value); 10] = [
            ("name", self.name.clone().into()),
            ("mailbox_id", self.mailbox_id.clone().into()),
            ("group", self.group.clone().into()),
            ("extract_enabled", self.extract_enabled.into()),
            ("extract_mode", self.extract_mode.clone().into()),
            ("extract_expression", self.extract_expression.clone().into()),
            ("is_active", self.is_active.into()),
            ("timeout", self.timeout.into()),
            ("scope", self.scope.clone().into()),
            ("team_id", self.team_id.clone().into()),
        ];

        candidates
            .into_iter()
            .filter(|(key, _)| self.has(key))
            .map(|(key, value)| (key.to_owned(), value))
            .collect()
    }

    /// `Some(user_id)` when the request sent a `user_id`, which may be `None` to clear it.
    pub fn owner_data(&self) -> Option<Option<String>> {
        self.has("user_id").then(|| self.user_id.clone())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailboxWatcherRuleData {
    pub rule_group: i64,
    pub field: MailboxWatcherRuleField,
    pub operator: MailboxWatcherRuleOperator,
    pub value: String,
}

impl MailboxWatcherRuleData {
    pub fn from_validated(validated: &Value) -> Result<Self, UnexpectedValue> {
        let field = required_string(coerce::array_get(validated, "field"), "field")?;
        let operator = required_string(coerce::array_get(validated, "operator"), "operator")?;

        Ok(Self {
            rule_group: required_int(coerce::array_get(validated, "rule_group"), "rule_group")?,
            field: field.parse().map_err(|error| UnexpectedValue(format!("{error}")))?,
            operator: operator.parse().map_err(|error| UnexpectedValue(format!("{error}")))?,
            value: required_string(coerce::array_get(validated, "value"), "value")?,
        })
    }

    pub fn persistence_attributes(&self) -> Map<String, Value> {
        Map::from_iter([
            ("rule_group".to_owned(), json!(self.rule_group)),
            ("field".to_owned(), json!(self.field.value())),
            ("operator".to_owned(), json!(self.operator.value())),
            ("value".to_owned(), json!(self.value)),
        ])
    }
}

fn rules(value: Option<&Value>) -> Result<Option<Vec<MailboxWatcherRuleData>>, UnexpectedValue> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let Some(items) = coerce::array_values(value) else {
        return Err(UnexpectedValue("Validated rules must be an array or null.".into()));
    };

    items
        .into_iter()
        .map(|rule| {
            if !coerce::is_array(rule) {
                return Err(UnexpectedValue("Each validated rule must be an array.".into()));
            }

            MailboxWatcherRuleData::from_validated(rule)
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn optional_bool(values: &Map<String, Value>, key: &str, default: bool) -> Result<bool, UnexpectedValue> {
    match values.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(UnexpectedValue(format!("Validated {key} must be a boolean."))),
    }
}

fn optional_string(values: &Map<String, Value>, key: &str, default: &str) -> Result<String, UnexpectedValue> {
    match values.get(key) {
        None | Some(Value::Null) => Ok(default.to_owned()),
        value => required_string(value, key),
    }
}

fn nullable_bool(value: Option<&Value>, key: &str) -> Result<Option<bool>, UnexpectedValue> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(UnexpectedValue(format!("Validated {key} must be a boolean or null."))),
    }
}

fn nullable_int(value: Option<&Value>, key: &str) -> Result<Option<i64>, UnexpectedValue> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => coerce::as_int(value)
            .map(Some)
            .ok_or_else(|| UnexpectedValue(format!("Validated {key} must be an integer or null."))),
    }
}

fn required_int(value: Option<&Value>, key: &str) -> Result<i64, UnexpectedValue> {
    value
        .and_then(coerce::as_int)
        .ok_or_else(|| UnexpectedValue(format!("Validated {key} must be an integer.")))
}

fn required_string(value: Option<&Value>, key: &str) -> Result<String, UnexpectedValue> {
    match value {
        Some(Value::String(value)) => Ok(value.clone()),
        _ => Err(UnexpectedValue(format!("Validated {key} must be a string."))),
    }
}

fn nullable_string(value: Option<&Value>, key: &str) -> Result<Option<String>, UnexpectedValue> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(UnexpectedValue(format!("Validated {key} must be a string or null."))),
    }
}
