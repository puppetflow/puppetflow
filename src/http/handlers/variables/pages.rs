use std::collections::HashMap;

use laravel::db;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use crate::enums::IntegrationCategoryEnum;
use crate::http::CurrentContext;
use crate::http::handlers::ai_models::summary;
use crate::models::{Integration, UserVariable};
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use, shared_view};
use crate::proprietary::authorization::{AuthorizationContext, scope};
use crate::proprietary::services::feature_flags;
use crate::services::explorer::ownership;
use crate::services::variable::php_array;

const PROTECTED_TYPES: [&str; 4] = ["secret", "mcp_credentials", "vault", "otp"];
pub(super) const STRUCTURED_TYPES: [&str; 3] = ["object", "array", "json"];

#[laravel::query]
pub struct VariableFilters {
    search: Option<String>,
    group: Option<String>,
    scope: Option<String>,
    edit: Option<String>,
}

pub async fn index(
    CurrentContext {
        user,
        workspace,
        authorization,
    }: CurrentContext,
    Query(filters): Query<VariableFilters>,
) -> laravel::Result<Page> {
    let workspace_id = workspace.id.as_str();
    let variables_enabled = feature_flags::enabled("variables_enabled").await?;

    let mut query = visible_variables(&authorization, variables_enabled);
    if let Some(search) = filters.search.as_deref().filter(|search| !search.is_empty()) {
        let pattern = format!("%{search}%");
        query = query.filter(db::raw!("(\"key\" like {pattern} or \"group\" like {pattern})"));
    }
    match filters.group.as_deref() {
        Some("__ungrouped__") => query = query.filter(UserVariable::group.is_null()),
        Some(group) if !group.is_empty() => query = query.filter(UserVariable::group.eq(group)),
        _ => {}
    }
    if let Some(condition) =
        summary::ownership_scope_filter(filters.scope.as_deref().unwrap_or_default(), workspace_id, &user.id).await?
    {
        query = query.filter(condition);
    }

    let variables = query
        .with((UserVariable::user, UserVariable::vault_integration, UserVariable::team))
        .order_by(db::raw!("COALESCE(\"group\", '')"))
        .order_by(UserVariable::key)
        .order_by(UserVariable::id)
        .paginate(25)
        .await?
        .with_query_string();

    let roles = ownership::owner_workspace_roles(
        workspace_id,
        variables.items().iter().map(|variable| variable.user_id.clone()),
    )
    .await?;
    let variables = variables.map(|variable| {
        let can_manage = scope::can_manage(&authorization, &variable.workspace_id, Some(&variable.user_id));
        variable_json(&variable, &roles, can_manage, can_use(&authorization, &variable))
    });

    let mut editing_variable = Value::Null;
    if let Some(edit) = filters.edit.as_deref().filter(|edit| !edit.is_empty())
        && variables_enabled
    {
        let candidate = visible_variables(&authorization, true)
            .filter(UserVariable::id.eq(edit))
            .with((UserVariable::user, UserVariable::vault_integration, UserVariable::team))
            .first()
            .await?;
        if let Some(candidate) = candidate
            && scope::can_manage(&authorization, &candidate.workspace_id, Some(&candidate.user_id))
        {
            let roles = ownership::owner_workspace_roles(workspace_id, [candidate.user_id.clone()]).await?;
            editing_variable = variable_json(&candidate, &roles, true, can_use(&authorization, &candidate));
        }
    }

    let mut groups: Vec<String> = visible_variables(&authorization, variables_enabled)
        .filter(UserVariable::group.is_not_null())
        .distinct()
        .pluck(UserVariable::group)
        .await?
        .into_iter()
        .flatten()
        .collect();
    groups.sort();
    groups.dedup();

    let vault_integrations: Vec<Value> = if feature_flags::enabled("vaults_enabled").await? {
        Integration::query()
            .filter(Integration::category.eq(IntegrationCategoryEnum::Vault))
            .filter(Integration::is_active.eq(true))
            .filter(Integration::stale.eq(false))
            .filter(shared_use(&authorization, &SharedColumns::of("integrations")))
            .get()
            .await?
            .iter()
            .map(|integration| summary::integration(Some(integration), true))
            .collect()
    } else {
        Vec::new()
    };

    Ok(inertia::render(
        "Variables/Variables",
        props! {
            variables => variables,
            editingVariable => editing_variable,
            groups => groups,
            teams => summary::teams(workspace_id).await?,
            filters => json!({
                "search": filters.search.clone().unwrap_or_default(),
                "group": filters.group,
                "scope": filters.scope,
            }),
            isWorkspaceAdmin => scope::is_administrator(&authorization),
            vaultIntegrations => vault_integrations,
        },
    ))
}

pub async fn show(
    CurrentContext { user, .. }: CurrentContext,
    mut user_variable: UserVariable,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("variables_enabled").await?;
    feature_flags::abort_if_stale(user_variable.stale)?;
    user.authorize(crate::proprietary::policies::UserVariablePolicy::update, &user_variable)
        .await?;

    user_variable
        .load((UserVariable::user, UserVariable::vault_integration, UserVariable::team))
        .await?;
    let roles = ownership::owner_workspace_roles(&user_variable.workspace_id, [user_variable.user_id.clone()]).await?;
    let can_use = user
        .can(crate::proprietary::policies::UserVariablePolicy::r#use, &user_variable)
        .await?;

    Ok(Json(json!({
        "variable": variable_json(&user_variable, &roles, true, can_use),
    })))
}

pub async fn suggestions(
    CurrentContext {
        workspace,
        authorization,
        ..
    }: CurrentContext,
) -> laravel::Result<Json<Value>> {
    if !feature_flags::enabled("variables_enabled").await? {
        return Ok(Json(json!([])));
    }

    let variables = UserVariable::query()
        .filter(UserVariable::stale.eq(false))
        .filter(shared_use(&authorization, &SharedColumns::of("user_variables")))
        .with(UserVariable::team)
        .order_by(db::raw!(
            "CASE WHEN scope = 'workspace' THEN 0 WHEN scope = 'team' THEN 1 ELSE 2 END"
        ))
        .order_by(UserVariable::key)
        .get()
        .await?;

    let mut suggestions = Vec::new();
    for variable in &variables {
        let team_name = variable.team.as_ref().map(|team| team.name.clone());
        let can_manage = scope::can_manage(&authorization, &workspace.id, Some(&variable.user_id));
        let is_structured = STRUCTURED_TYPES.contains(&variable.kind.as_str());

        let mut suggestion = Map::new();
        suggestion.insert("id".to_owned(), json!(variable.id));
        suggestion.insert("key".to_owned(), json!(variable.key));
        suggestion.insert("type".to_owned(), json!(variable.kind));
        suggestion.insert("is_totp".to_owned(), json!(variable.is_totp()));
        suggestion.insert("scope".to_owned(), json!(variable.scope));
        suggestion.insert("team_name".to_owned(), json!(team_name));
        suggestion.insert("provider".to_owned(), json!(variable.vault_provider));
        suggestion.insert("can_manage".to_owned(), json!(can_manage));
        let decoded = is_structured.then(|| decode(&variable.value));
        if variable.kind == "text" {
            suggestion.insert("preview_value".to_owned(), json!(&*variable.value));
        } else if let Some(decoded) = &decoded {
            suggestion.insert("preview_value".to_owned(), decoded.clone());
        }
        suggestions.push(Value::Object(suggestion));

        if let Some(decoded) = decoded.filter(|decoded| matches!(decoded, Value::Object(_) | Value::Array(_))) {
            let shared = JsonPathShared {
                scope: &variable.scope,
                team_name: team_name.as_deref(),
                provider: variable.vault_provider.as_deref(),
                can_manage,
            };
            flatten_json_keys(&decoded, &variable.id, &variable.key, &shared, &mut suggestions, 0);
        }
    }

    Ok(Json(Value::Array(suggestions)))
}

struct JsonPathShared<'a> {
    scope: &'a str,
    team_name: Option<&'a str>,
    provider: Option<&'a str>,
    can_manage: bool,
}

fn flatten_json_keys(
    data: &Value,
    id_prefix: &str,
    label_prefix: &str,
    shared: &JsonPathShared<'_>,
    suggestions: &mut Vec<Value>,
    depth: usize,
) {
    if depth > 5 {
        return;
    }

    for (key, value) in crate::support::coerce::array_entries(data) {
        let full_id = format!("{id_prefix}.{key}");
        let full_label = format!("{label_prefix}.{key}");
        suggestions.push(json!({
            "id": full_id,
            "key": full_label,
            "type": "json_path",
            "scope": shared.scope,
            "team_name": shared.team_name,
            "provider": shared.provider,
            "preview_value": value,
            "can_manage": shared.can_manage,
        }));

        if let Value::Object(_) = value {
            flatten_json_keys(value, &full_id, &full_label, shared, suggestions, depth + 1);
        }
    }
}

fn decode(value: &str) -> Value {
    serde_json::from_str(value).map(php_array).unwrap_or(Value::Null)
}

fn visible_variables(authorization: &AuthorizationContext, enabled: bool) -> db::Builder<UserVariable> {
    let query = UserVariable::query()
        .filter(UserVariable::stale.eq(false))
        .filter(shared_view(authorization, &SharedColumns::of("user_variables")));

    if enabled {
        query
    } else {
        query.filter(db::raw!("1 = 0"))
    }
}

fn can_use(authorization: &AuthorizationContext, variable: &UserVariable) -> bool {
    scope::can_use(
        authorization,
        &variable.workspace_id,
        Some(&variable.user_id),
        &variable.scope,
        variable.team_id.as_deref(),
    )
}

/// A variable as the variables page lists it, with protected values blanked.
pub(super) fn variable_json(
    variable: &UserVariable,
    roles: &HashMap<String, String>,
    can_manage: bool,
    can_use: bool,
) -> Value {
    let columns = summary::attributes(
        variable,
        &["user", "workspace", "team", "vault_integration"],
        &[
            ("created_at", variable.created_at.as_ref()),
            ("updated_at", variable.updated_at.as_ref()),
        ],
    );
    let value = if PROTECTED_TYPES.contains(&variable.kind.as_str()) {
        String::new()
    } else {
        variable.value.to_string()
    };

    let mut map = Map::new();
    for (key, column) in columns {
        let is_key = key == "key";
        map.insert(key, column);
        if is_key {
            map.insert("value".to_owned(), Value::String(value.clone()));
        }
    }
    summary::with_owner_role(&mut map, roles, Some(&variable.user_id));
    map.insert("can_manage".to_owned(), Value::Bool(can_manage));
    map.insert("can_use".to_owned(), Value::Bool(can_use));
    map.insert("user".to_owned(), summary::user(variable.user.try_loaded()));
    map.insert(
        "vault_integration".to_owned(),
        summary::integration(variable.vault_integration.try_loaded().and_then(Option::as_ref), false),
    );
    map.insert(
        "team".to_owned(),
        summary::team(variable.team.try_loaded().and_then(Option::as_ref)),
    );

    Value::Object(map)
}
