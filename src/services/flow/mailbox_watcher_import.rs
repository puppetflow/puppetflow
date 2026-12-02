use std::sync::LazyLock;

use indexmap::{IndexMap, IndexSet};
use laravel::auth::Authorizable;
use laravel::db::{self, col};
use laravel::validation::InvalidInput;
use regex::Regex;
use serde_json::{Map, Value};

use crate::enums::{MailboxWatcherRuleField, MailboxWatcherRuleOperator};
use crate::models::{Flow, Mailbox, MailboxWatcher, MailboxWatcherRule, User};
use crate::proprietary::policies::MailboxPolicy;
use crate::support::ids;

static REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\$\{mailboxWatchers\.([^}]+)\}$").expect("valid regex"));

/// A Mailbox Watcher to create once the imported flow exists.
#[derive(Clone, Debug)]
pub struct PreparedWatcher {
    pub id: String,
    pub mailbox_id: String,
    pub name: String,
    pub group: Option<String>,
    pub extract_enabled: bool,
    pub extract_mode: String,
    pub extract_expression: Option<String>,
    pub is_active: bool,
    pub timeout: Option<i32>,
    pub rules: Vec<Value>,
}

pub struct Prepared {
    pub default_inputs: Option<Map<String, Value>>,
    pub watchers: Vec<PreparedWatcher>,
}

/// Maps the Mailbox Watchers the imported inputs reference onto destination mailboxes the user
/// may use, and points the inputs at the watchers' future ids.
pub async fn prepare(
    schemas: &[Value],
    mailbox_mappings: &Map<String, Value>,
    default_inputs: Option<&Map<String, Value>>,
    workspace_id: &str,
    user: &User,
) -> laravel::Result<Prepared> {
    let Some(default_inputs) = default_inputs else {
        return Ok(Prepared {
            default_inputs: None,
            watchers: Vec::new(),
        });
    };

    let schemas: IndexMap<String, &Map<String, Value>> = schemas
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|schema| Some((schema.get("source_id")?.as_str()?.to_owned(), schema)))
        .collect();
    let source_ids: IndexSet<String> = default_inputs.values().filter_map(reference_id).collect();
    let mut new_ids = IndexMap::new();
    let mut watchers = Vec::new();

    for source_id in source_ids {
        let Some(definition) = schemas.get(&source_id) else {
            return Err(InvalidInput::new()
                .with(
                    "mailbox_watcher_schemas",
                    format!("The referenced Mailbox Watcher {source_id} is missing from the import."),
                )
                .into());
        };

        let source_mailbox = definition.get("mailbox").and_then(Value::as_object);
        let source_mailbox_id = source_mailbox
            .and_then(|mailbox| mailbox.get("source_id"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(destination_id) = mailbox_mappings.get(source_mailbox_id).and_then(Value::as_str) else {
            let address = source_mailbox
                .and_then(|mailbox| mailbox.get("address"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            return Err(InvalidInput::new()
                .with(
                    "mailbox_mappings",
                    format!("A destination mailbox is required for {address}."),
                )
                .into());
        };

        let mailbox = Mailbox::query()
            .filter(Mailbox::id.eq(destination_id))
            .filter(Mailbox::workspace_id.eq(workspace_id))
            .filter(Mailbox::is_active.eq(true))
            .filter(Mailbox::stale.eq(false))
            .filter(db::exists(
                db::table("mailbox_domains")
                    .filter(col("mailbox_domains.id").eq(col("mailboxes.domain_id")))
                    .filter(col("mailbox_domains.stale").eq(false)),
            ))
            .first()
            .await?;
        let usable = match &mailbox {
            Some(mailbox) => user.can(MailboxPolicy::r#use, mailbox).await?,
            None => false,
        };
        let (Some(mailbox), true) = (mailbox, usable) else {
            return Err(InvalidInput::new()
                .with(
                    "mailbox_mappings",
                    "One of the selected destination mailboxes is unavailable.",
                )
                .into());
        };

        let new_id = ids::generate(MailboxWatcher::ID_PREFIX);
        new_ids.insert(source_id.clone(), new_id.clone());
        let optional_text = |key: &str| definition.get(key).and_then(Value::as_str).map(str::to_owned);
        watchers.push(PreparedWatcher {
            id: new_id,
            mailbox_id: mailbox.id,
            name: optional_text("name").unwrap_or_default(),
            group: optional_text("group"),
            extract_enabled: definition.get("extract_enabled").is_some_and(truthy),
            extract_mode: optional_text("extract_mode").unwrap_or_default(),
            extract_expression: optional_text("extract_expression"),
            is_active: definition.get("is_active").is_some_and(truthy),
            timeout: definition
                .get("timeout")
                .and_then(Value::as_i64)
                .and_then(|timeout| i32::try_from(timeout).ok()),
            rules: definition
                .get("rules")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        });
    }

    let remapped = default_inputs
        .iter()
        .map(|(key, value)| {
            let rewritten = reference_id(value)
                .and_then(|source_id| new_ids.get(&source_id))
                .map(|new_id| Value::String(format!("${{mailboxWatchers.{new_id}}}")))
                .unwrap_or_else(|| value.clone());
            (key.clone(), rewritten)
        })
        .collect();

    Ok(Prepared {
        default_inputs: Some(remapped),
        watchers,
    })
}

/// Creates the prepared watchers for the flow, with the flow's owner and scope.
pub async fn create(flow: &Flow, watchers: &[PreparedWatcher]) -> laravel::Result<()> {
    for definition in watchers {
        let watcher = MailboxWatcher::create()
            .id(definition.id.clone())
            .flow_id(flow.id.clone())
            .mailbox_id(definition.mailbox_id.clone())
            .name(definition.name.clone())
            .group(definition.group.clone())
            .extract_enabled(definition.extract_enabled)
            .extract_mode(definition.extract_mode.clone())
            .extract_expression(definition.extract_expression.clone())
            .is_active(definition.is_active)
            .timeout(definition.timeout)
            .user_id(Some(flow.owner_id.clone()))
            .scope(flow.visibility.clone())
            .team_id(flow.team_id.clone())
            .stale(false)
            .await?;
        for rule in &definition.rules {
            let field: MailboxWatcherRuleField = parse(rule.get("field"))?;
            let operator: MailboxWatcherRuleOperator = parse(rule.get("operator"))?;
            let mut builder = MailboxWatcherRule::create()
                .mailbox_watcher_id(watcher.id.clone())
                .field(field)
                .operator(operator)
                .value(rule.get("value").map(text).unwrap_or_default());
            if let Some(group) = rule.get("rule_group").and_then(integer) {
                builder = builder.rule_group(group as i32);
            }
            builder.await?;
        }
    }

    Ok(())
}

fn parse<T: std::str::FromStr<Err = crate::enums::UnknownCase>>(value: Option<&Value>) -> laravel::Result<T> {
    value
        .map(text)
        .unwrap_or_default()
        .parse()
        .map_err(|error: crate::enums::UnknownCase| laravel::Error::msg(error.to_string()))
}

fn reference_id(value: &Value) -> Option<String> {
    Some(REFERENCE.captures(value.as_str()?)?.get(1)?.as_str().to_owned())
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(text) => !text.is_empty() && text != "0",
        _ => false,
    }
}

fn integer(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(true) => "1".to_owned(),
        _ => String::new(),
    }
}
