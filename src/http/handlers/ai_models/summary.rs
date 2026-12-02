//! The JSON shapes the resource pages share for owners, teams and integrations.

use std::collections::HashMap;

use laravel::db::{self, Condition, col};
use laravel::time::Timestamp;
use laravel::validation::InvalidInput;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::enums::{IntegrationProvider, IntegrationProviderInterface};
use crate::models::{Integration, User};
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::services::feature_flags;
use crate::services::explorer::ownership;
use crate::support::json;

/// A model's columns, without its relationships, with dates written as the frontend expects.
pub(crate) fn attributes(
    model: &impl Serialize,
    relations: &[&str],
    dates: &[(&str, Option<&Timestamp>)],
) -> Map<String, Value> {
    let mut attributes = match serde_json::to_value(model) {
        Ok(Value::Object(attributes)) => attributes,
        _ => Map::new(),
    };
    for relation in relations {
        attributes.shift_remove(*relation);
    }
    for (key, value) in dates {
        if let Some(slot) = attributes.get_mut(*key) {
            *slot = date(*value);
        }
    }

    attributes
}

pub(crate) fn date(value: Option<&Timestamp>) -> Value {
    value.map_or(Value::Null, |value| Value::String(json::format(value)))
}

/// An owner loaded with only its ID and name.
pub(crate) fn user(user: Option<&User>) -> Value {
    match user {
        Some(user) => json!({ "id": user.id, "name": user.name, "icon_url": null }),
        None => Value::Null,
    }
}

pub(crate) fn team(team: Option<&WorkspaceTeam>) -> Value {
    match team {
        Some(team) => json!({ "id": team.id, "name": team.name }),
        None => Value::Null,
    }
}

/// An integration loaded with only its ID, name and provider, with its appended attributes.
pub(crate) fn integration(integration: Option<&Integration>, provider_first: bool) -> Value {
    let Some(integration) = integration else {
        return Value::Null;
    };
    let provider = IntegrationProvider::try_from_value(&integration.provider);
    let empty = Value::Object(Map::new());

    let mut summary = Map::new();
    summary.insert("id".to_owned(), json!(integration.id));
    if provider_first {
        summary.insert("provider".to_owned(), json!(provider.map(IntegrationProvider::value)));
        summary.insert("name".to_owned(), json!(integration.name));
    } else {
        summary.insert("name".to_owned(), json!(integration.name));
        summary.insert("provider".to_owned(), json!(provider.map(IntegrationProvider::value)));
    }
    summary.insert(
        "provider_status".to_owned(),
        json!(provider.and_then(|provider| provider.resolve_status(&empty))),
    );
    summary.insert(
        "provider_external_url".to_owned(),
        json!(provider.and_then(|provider| provider.resolve_external_url(&empty))),
    );
    summary.insert("webhook_url".to_owned(), Value::Null);
    summary.insert("is_readonly".to_owned(), Value::Bool(false));

    Value::Object(summary)
}

/// The workspace's teams by name, when teams are enabled.
pub(crate) async fn teams(workspace_id: &str) -> laravel::Result<Vec<Value>> {
    if !feature_flags::teams_enabled().await? {
        return Ok(Vec::new());
    }

    Ok(WorkspaceTeam::query()
        .filter(WorkspaceTeam::workspace_id.eq(workspace_id))
        .order_by(WorkspaceTeam::name)
        .get()
        .await?
        .iter()
        .map(|team| json!({ "id": team.id, "name": team.name }))
        .collect())
}

/// The ownership filter of the resource lists: `user`/`mine`, `workspace`, `team` or `team:{id}`.
pub(crate) async fn ownership_scope_filter(
    filter: &str,
    workspace_id: &str,
    user_id: &str,
) -> laravel::Result<Option<Condition>> {
    Ok(match filter {
        "user" | "mine" => Some(col("scope").eq("user") & col("user_id").eq(user_id)),
        "workspace" => Some(col("scope").eq("workspace")),
        "team" => Some(col("scope").eq("team")),
        _ => match filter.strip_prefix("team:") {
            Some(team_id) => {
                let team_id = ownership::resolve_workspace_team_id(Some(team_id), workspace_id).await?;
                Some(col("scope").eq("team") & col("team_id").eq(team_id))
            }
            None => None,
        },
    })
}

/// The IDs a bulk deletion names, each distinct and existing in the workspace.
#[laravel::input]
#[validate(authenticated)]
pub struct BulkIds {
    #[validate(required, min_items(1))]
    pub ids: Vec<String>,
}

impl BulkIds {
    pub(crate) async fn ensure_exist(&self, table: &str, workspace_id: &str) -> laravel::Result<()> {
        let existing: Vec<String> = db::table(table)
            .filter(col("workspace_id").eq(workspace_id))
            .filter(col("id").is_in(&self.ids))
            .pluck("id")
            .await?;

        let mut errors = InvalidInput::new();
        for (index, id) in self.ids.iter().enumerate() {
            if self.ids.iter().filter(|other| *other == id).count() > 1 {
                errors.add(
                    format!("ids.{index}"),
                    format!("The ids.{index} field has a duplicate value."),
                );
            }
            if !existing.contains(id) {
                errors.add(format!("ids.{index}"), format!("The selected ids.{index} is invalid."));
            }
        }

        if errors.is_empty() { Ok(()) } else { Err(errors.into()) }
    }
}

/// Adds `owner_workspace_role` from the roles of [`owner_workspace_roles`].
///
/// [`owner_workspace_roles`]: crate::services::explorer::ownership::owner_workspace_roles
pub(crate) fn with_owner_role(map: &mut Map<String, Value>, roles: &HashMap<String, String>, owner_id: Option<&str>) {
    map.insert(
        "owner_workspace_role".to_owned(),
        Value::String(ownership::role_of(roles, owner_id)),
    );
}
