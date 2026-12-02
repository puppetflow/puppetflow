use std::collections::HashMap;

use laravel::db;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use crate::enums::IntegrationCategoryEnum;
use crate::http::CurrentContext;
use crate::models::{AiModel, Integration};
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use, shared_view};
use crate::proprietary::authorization::{AuthorizationContext, scope};
use crate::proprietary::policies::AiModelPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::explorer::ownership;

use super::summary;

#[laravel::query]
pub struct AiModelFilters {
    search: Option<String>,
    group: Option<String>,
    scope: Option<String>,
}

pub async fn index(
    CurrentContext {
        user,
        workspace,
        authorization,
    }: CurrentContext,
    Query(filters): Query<AiModelFilters>,
) -> laravel::Result<Page> {
    let workspace_id = workspace.id.as_str();
    let is_admin = scope::is_administrator(&authorization);
    let filters_prop = json!({
        "search": filters.search.clone().unwrap_or_default(),
        "group": filters.group,
        "scope": filters.scope,
    });

    if !feature_flags::enabled("ai_enabled").await? {
        return Ok(inertia::render(
            "AiModels/AiModels",
            props! {
                aiModels => json!([]),
                groups => json!([]),
                aiIntegrations => json!([]),
                teams => json!([]),
                filters => filters_prop,
                isAdmin => is_admin,
            },
        ));
    }

    let mut query = visible_models(&authorization);
    if let Some(search) = filters.search.as_deref().filter(|search| !search.is_empty()) {
        let pattern = format!("%{search}%");
        query = query.filter(db::raw!(
            "(\"name\" like {pattern} or \"ai_model_id\" like {pattern} or \"group\" like {pattern})"
        ));
    }
    match filters.group.as_deref() {
        Some("__ungrouped__") => query = query.filter(AiModel::group.is_null()),
        Some(group) if !group.is_empty() => query = query.filter(AiModel::group.eq(group)),
        _ => {}
    }
    if let Some(condition) =
        summary::ownership_scope_filter(filters.scope.as_deref().unwrap_or_default(), workspace_id, &user.id).await?
    {
        query = query.filter(condition);
    }

    let ai_models = query
        .with((AiModel::user, AiModel::ai_integration, AiModel::team))
        .order_by(db::raw!("COALESCE(\"group\", '') ASC"))
        .order_by(AiModel::name)
        .get()
        .await?;
    let roles =
        ownership::owner_workspace_roles(workspace_id, ai_models.iter().map(|model| model.user_id.clone())).await?;
    let ai_models: Vec<Value> = ai_models.iter().map(|model| ai_model_json(model, &roles)).collect();

    let mut groups: Vec<String> = visible_models(&authorization)
        .filter(AiModel::group.is_not_null())
        .distinct()
        .pluck(AiModel::group)
        .await?
        .into_iter()
        .flatten()
        .collect();
    groups.sort();
    groups.dedup();

    let ai_integrations: Vec<Value> = Integration::query()
        .filter(Integration::category.eq(IntegrationCategoryEnum::Ai))
        .filter(Integration::is_active.eq(true))
        .filter(Integration::stale.eq(false))
        .filter(shared_use(&authorization, &SharedColumns::of("integrations")))
        .order_by(Integration::name)
        .get()
        .await?
        .iter()
        .map(|integration| summary::integration(Some(integration), false))
        .collect();

    Ok(inertia::render(
        "AiModels/AiModels",
        props! {
            aiModels => ai_models,
            groups => groups,
            aiIntegrations => ai_integrations,
            teams => summary::teams(workspace_id).await?,
            filters => filters_prop,
            isAdmin => is_admin,
        },
    ))
}

pub async fn show(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut ai_model: AiModel,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("ai_enabled").await?;
    ensure_workspace(&ai_model, &workspace.id)?;
    feature_flags::abort_if_stale(ai_model.stale)?;
    user.authorize(AiModelPolicy::update, &ai_model).await?;

    ai_model
        .load((AiModel::user, AiModel::ai_integration, AiModel::team))
        .await?;
    let roles = ownership::owner_workspace_roles(&ai_model.workspace_id, [ai_model.user_id.clone()]).await?;

    Ok(Json(json!({ "ai_model": ai_model_json(&ai_model, &roles) })))
}

pub async fn suggestions(
    CurrentContext {
        user,
        workspace,
        authorization,
    }: CurrentContext,
) -> laravel::Result<Json<Value>> {
    if !feature_flags::enabled("ai_enabled").await? {
        return Ok(Json(json!([])));
    }

    let workspace_id = workspace.id.as_str();
    let integration_ids = usable_integration_ids(&authorization, Some(workspace_id)).await?;
    let user_id = user.id.as_str();
    let models = AiModel::query()
        .filter(AiModel::workspace_id.eq(workspace_id))
        .filter(AiModel::ai_integration_id.is_in(integration_ids))
        .filter(AiModel::is_active.eq(true))
        .filter(AiModel::stale.eq(false))
        .filter(shared_use(&authorization, &SharedColumns::of("ai_models")))
        .with((AiModel::ai_integration, AiModel::team))
        .order_by(db::raw!("CASE WHEN user_id = {user_id} THEN 0 ELSE 1 END"))
        .order_by(AiModel::name)
        .get()
        .await?;

    let suggestions = models
        .iter()
        .map(|model| {
            json!({
                "id": model.id,
                "name": model.name,
                "ai_integration_id": model.ai_integration_id,
                "ai_model_id": model.ai_model_id,
                "capabilities": model.capabilities,
                "scope": model.scope,
                "team_name": model.team.try_loaded().and_then(Option::as_ref).map(|team| team.name.clone()),
                "can_manage": scope::can_manage(&authorization, workspace_id, Some(&model.user_id)),
                "ai_integration": summary::integration(model.ai_integration.try_loaded(), false),
            })
        })
        .collect();

    Ok(Json(Value::Array(suggestions)))
}

pub async fn setup_status(CurrentContext { authorization, .. }: CurrentContext) -> laravel::Result<Json<Value>> {
    if !feature_flags::enabled("ai_enabled").await? {
        return Ok(Json(json!({
            "has_ai_integration": false,
            "has_ai_model": false,
        })));
    }

    let integration_ids = usable_integration_ids(&authorization, None).await?;
    let has_ai_model = !integration_ids.is_empty()
        && AiModel::query()
            .filter(AiModel::is_active.eq(true))
            .filter(AiModel::stale.eq(false))
            .filter(AiModel::ai_integration_id.is_in(&integration_ids))
            .filter(shared_use(&authorization, &SharedColumns::of("ai_models")))
            .exists()
            .await?;

    Ok(Json(json!({
        "has_ai_integration": !integration_ids.is_empty(),
        "has_ai_model": has_ai_model,
    })))
}

/// The active AI integrations the user may use, optionally only those of one workspace.
async fn usable_integration_ids(
    authorization: &AuthorizationContext,
    workspace_id: Option<&str>,
) -> laravel::Result<Vec<String>> {
    let mut query = Integration::query()
        .filter(Integration::category.eq(IntegrationCategoryEnum::Ai))
        .filter(Integration::is_active.eq(true))
        .filter(Integration::stale.eq(false))
        .filter(shared_use(authorization, &SharedColumns::of("integrations")));
    if let Some(workspace_id) = workspace_id {
        query = query.filter(Integration::workspace_id.eq(workspace_id));
    }

    query.pluck(Integration::id).await
}

fn visible_models(authorization: &AuthorizationContext) -> db::Builder<AiModel> {
    AiModel::query()
        .filter(AiModel::stale.eq(false))
        .filter(shared_view(authorization, &SharedColumns::of("ai_models")))
}

pub(super) fn ensure_workspace(ai_model: &AiModel, workspace_id: &str) -> laravel::Result<()> {
    laravel::abort_if(ai_model.workspace_id != workspace_id, 404)
}

/// An AI model as the AI models page lists it, with its owner, integration and team.
fn ai_model_json(model: &AiModel, roles: &HashMap<String, String>) -> Value {
    let mut map: Map<String, Value> = summary::attributes(
        model,
        &["user", "workspace", "team", "ai_integration"],
        &[
            ("created_at", model.created_at.as_ref()),
            ("updated_at", model.updated_at.as_ref()),
        ],
    );
    summary::with_owner_role(&mut map, roles, Some(&model.user_id));
    map.insert("user".to_owned(), summary::user(model.user.try_loaded()));
    map.insert(
        "ai_integration".to_owned(),
        summary::integration(model.ai_integration.try_loaded(), false),
    );
    map.insert(
        "team".to_owned(),
        summary::team(model.team.try_loaded().and_then(Option::as_ref)),
    );

    Value::Object(map)
}
