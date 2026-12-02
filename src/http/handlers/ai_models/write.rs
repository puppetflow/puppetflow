use laravel::db;
use laravel::http::StatusCode;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::{Sometimes, ValidatesRequest, invalid};
use serde_json::{Map, Value, json};

use crate::enums::IntegrationCategoryEnum;
use crate::http::{CurrentContext, FlashMessage};
use crate::models::{AiModel, Integration, User};
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use};
use crate::proprietary::authorization::{AuthorizationContext, assignment};
use crate::proprietary::policies::{AiModelPolicy, IntegrationPolicy};
use crate::proprietary::services::feature_flags;
use crate::rules::{AllowedScope, PhpBoolean, PhpString, php_bool};
use crate::services::ai;
use crate::services::explorer::ownership;
use crate::support::ids;
use crate::support::json_column::{self, JsonText};

use super::pages::ensure_workspace;
use super::summary::BulkIds;

#[laravel::input]
pub struct StoreAiModel {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required)]
    ai_integration_id: String,
    #[validate(required, max_length(255))]
    ai_model_id: String,
    #[validate(PhpBoolean)]
    is_custom_model: Sometimes<Value>,
    #[validate(AllowedScope::user())]
    scope: Sometimes<String>,
    team_id: Option<String>,
    #[validate(max_length(100))]
    group: Option<String>,
    #[validate(exists(User::id))]
    user_id: Option<String>,
    #[validate(PhpBoolean)]
    is_active: Sometimes<Value>,
}

impl ValidatesRequest for StoreAiModel {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }
}

#[laravel::input]
pub struct UpdateAiModel {
    #[validate(PhpString, max_length(255))]
    name: Sometimes<String>,
    #[validate(PhpString)]
    ai_integration_id: Sometimes<String>,
    #[validate(PhpString, max_length(255))]
    ai_model_id: Sometimes<String>,
    #[validate(PhpBoolean)]
    is_custom_model: Sometimes<Value>,
    #[validate(AllowedScope::user())]
    scope: Sometimes<String>,
    team_id: Sometimes<Option<String>>,
    #[validate(max_length(100))]
    group: Sometimes<Option<String>>,
    #[validate(exists(User::id))]
    user_id: Sometimes<Option<String>>,
    #[validate(PhpBoolean)]
    is_active: Sometimes<Value>,
}

impl ValidatesRequest for UpdateAiModel {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }
}

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("ai_enabled").await?;
    let workspace_id = workspace.id.as_str();
    let expects_json = request.expects_json();
    let input: StoreAiModel = request.validate().await?;

    let team_id = ownership::resolve_workspace_team_id(input.team_id.as_deref(), workspace_id).await?;
    let scope = input.scope.present().cloned().unwrap_or_else(|| "user".to_owned());
    let owner_id =
        ownership::resolve_owner_id(&user, workspace_id, &user.id, input.user_id.as_deref(), "user_id").await?;
    let team_id = if scope == "team" { team_id } else { None };
    assignment::validate(workspace_id, &owner_id, &scope, team_id.as_deref(), None, None).await?;

    let integration = usable_integration(&user, &input.ai_integration_id, workspace_id).await?;
    validate_integration_visibility(&integration, &scope, &owner_id, team_id.as_deref(), workspace_id).await?;
    let (ai_model_id, capabilities) = authoritative_model(
        &integration,
        &input.ai_model_id,
        input.is_custom_model.present().is_some_and(php_bool),
    )
    .await?;

    let ai_model = create!(AiModel {
        id: ids::generate(AiModel::ID_PREFIX),
        workspace_id: workspace_id,
        user_id: owner_id,
        team_id: team_id,
        ai_integration_id: &integration.id,
        ai_model_id: ai_model_id,
        capabilities: capabilities.clone(),
        name: input.name,
        scope: scope,
        group: input.group.filter(|group| !group.is_empty()),
        is_active: true,
    })
    .await?;

    if expects_json {
        return Ok((
            StatusCode::CREATED,
            Json(json!({
                "ai_model": {
                    "id": ai_model.id,
                    "name": ai_model.name,
                    "ai_integration_id": integration.id,
                    "ai_model_id": ai_model.ai_model_id,
                    "capabilities": capabilities,
                },
            })),
        )
            .into_response());
    }

    Ok(Redirect::back().with_success("AI model created.").into_response())
}

pub async fn update(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut ai_model: AiModel,
    request: Request,
) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("ai_enabled").await?;
    ensure_workspace(&ai_model, &workspace.id)?;
    feature_flags::abort_if_stale(ai_model.stale)?;
    user.authorize(AiModelPolicy::update, &ai_model).await?;

    let input: UpdateAiModel = request.validate().await?;
    let workspace_id = ai_model.workspace_id.clone();
    let requested_team_id = match input.team_id.present() {
        Some(team_id) => Some(ownership::resolve_workspace_team_id(team_id.as_deref(), &workspace_id).await?),
        None => None,
    };
    let requested_scope = input.scope.present().cloned();

    let scope_changed = requested_scope.as_ref().is_some_and(|scope| *scope != ai_model.scope);
    let team_changed = requested_team_id
        .as_ref()
        .is_some_and(|team_id| *team_id != ai_model.team_id);
    if scope_changed || team_changed {
        user.authorize(AiModelPolicy::manage_scope, &ai_model).await?;
    }

    let owner_id = ownership::resolve_owner_id(
        &user,
        &workspace_id,
        &ai_model.user_id,
        input.user_id.present().and_then(Option::as_deref),
        "user_id",
    )
    .await?;
    let scope = requested_scope.clone().unwrap_or_else(|| ai_model.scope.clone());
    let team_id = if scope == "team" {
        requested_team_id.clone().unwrap_or_else(|| ai_model.team_id.clone())
    } else {
        None
    };
    assignment::validate(&workspace_id, &owner_id, &scope, team_id.as_deref(), None, None).await?;

    let selection_changes =
        !input.ai_integration_id.is_missing() || !input.ai_model_id.is_missing() || !input.is_custom_model.is_missing();
    let visibility_changes =
        selection_changes || requested_scope.is_some() || requested_team_id.is_some() || !input.user_id.is_missing();
    let integration_id = input
        .ai_integration_id
        .present()
        .cloned()
        .unwrap_or_else(|| ai_model.ai_integration_id.clone());

    let mut selection = None;
    if visibility_changes {
        let integration = if selection_changes {
            usable_integration(&user, &integration_id, &workspace_id).await?
        } else {
            ai_integration(&integration_id, &workspace_id)
                .await?
                .ok_or_else(missing_integration)?
        };
        validate_integration_visibility(&integration, &scope, &owner_id, team_id.as_deref(), &workspace_id).await?;

        if selection_changes {
            let model_id = input
                .ai_model_id
                .present()
                .cloned()
                .unwrap_or_else(|| ai_model.ai_model_id.clone());
            let allow_custom = match input.is_custom_model.present() {
                Some(is_custom) => php_bool(is_custom),
                None => ai_model.capabilities.get("custom_model_id") == Some(&Value::Bool(true)),
            };
            let (model_id, capabilities) = authoritative_model(&integration, &model_id, allow_custom).await?;
            selection = Some((integration.id, model_id, capabilities));
        }
    }

    json_column::update(&mut ai_model, |ai_model| {
        if let Sometimes::Present(name) = input.name {
            ai_model.name = name;
        }
        if let Some(scope) = requested_scope {
            ai_model.scope = scope;
        }
        ai_model.team_id = team_id;
        if let Sometimes::Present(group) = input.group {
            ai_model.group = group.filter(|group| !group.is_empty());
        }
        if let Sometimes::Present(Some(_)) = input.user_id {
            ai_model.user_id = owner_id;
        }
        if let Sometimes::Present(is_active) = input.is_active {
            ai_model.is_active = php_bool(&is_active);
        }
        if let Some((integration_id, model_id, capabilities)) = selection {
            ai_model.ai_integration_id = integration_id;
            ai_model.ai_model_id = model_id;
            ai_model.capabilities = JsonText(capabilities);
        }
    })
    .await?;

    Ok(Redirect::back().with_success("AI model updated."))
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    ai_model: AiModel,
) -> laravel::Result<Redirect> {
    ensure_workspace(&ai_model, &workspace.id)?;
    user.authorize(AiModelPolicy::delete, &ai_model).await?;
    ai_model.delete().await?;

    Ok(Redirect::back().with_success("AI model deleted."))
}

pub async fn destroy_batch(
    CurrentContext { user, workspace, .. }: CurrentContext,
    Valid(input): Valid<BulkIds>,
) -> laravel::Result<Redirect> {
    input.ensure_exist("ai_models", &workspace.id).await?;

    let models = AiModel::query()
        .filter(AiModel::id.is_in(&input.ids))
        .order_by(AiModel::id)
        .get()
        .await?;
    for model in &models {
        user.authorize(AiModelPolicy::delete, model).await?;
    }

    let count = models.len();
    db::transaction_with_attempts(3, async |_| {
        for model in models.clone() {
            model.delete().await?;
        }

        Ok(())
    })
    .await?;

    let message = if count == 1 {
        "AI model deleted.".to_owned()
    } else {
        format!("{count} AI models deleted.")
    };

    Ok(Redirect::back().with_success(message))
}

pub(super) async fn usable_integration(user: &User, id: &str, workspace_id: &str) -> laravel::Result<Integration> {
    let integration = ai_integration_query(id, workspace_id)
        .filter(Integration::is_active.eq(true))
        .filter(Integration::stale.eq(false))
        .first()
        .await?
        .ok_or_else(missing_integration)?;
    user.authorize(IntegrationPolicy::r#use, &integration).await?;

    Ok(integration)
}

fn missing_integration() -> laravel::Error {
    laravel::abort_with(404, "No query results for model [App\\Models\\Integration].")
}

async fn ai_integration(id: &str, workspace_id: &str) -> laravel::Result<Option<Integration>> {
    ai_integration_query(id, workspace_id).first().await
}

fn ai_integration_query(id: &str, workspace_id: &str) -> db::Builder<Integration> {
    Integration::query()
        .filter(Integration::id.eq(id))
        .filter(Integration::workspace_id.eq(workspace_id))
        .filter(Integration::category.eq(IntegrationCategoryEnum::Ai))
}

async fn validate_integration_visibility(
    integration: &Integration,
    scope: &str,
    owner_id: &str,
    team_id: Option<&str>,
    workspace_id: &str,
) -> laravel::Result<()> {
    let is_visible = match scope {
        "workspace" => integration.scope == "workspace",
        "team" => {
            integration.scope == "workspace"
                || (integration.scope == "team" && integration.team_id.as_deref() == team_id)
        }
        _ => integration_is_visible_to_owner(&integration.id, owner_id, workspace_id).await?,
    };

    if !is_visible {
        invalid!(scope => "The AI model cannot be shared more broadly than its AI integration.");
    }

    Ok(())
}

async fn integration_is_visible_to_owner(
    integration_id: &str,
    owner_id: &str,
    workspace_id: &str,
) -> laravel::Result<bool> {
    let Some(owner) = User::find(owner_id).await? else {
        return Ok(false);
    };
    let context = AuthorizationContext::for_workspace(&owner, workspace_id).await?;

    Integration::query()
        .filter(Integration::id.eq(integration_id))
        .filter(shared_use(&context, &SharedColumns::of("integrations")))
        .exists()
        .await
}

/// The model ID and capabilities to store, as the provider reports them unless the model is custom.
async fn authoritative_model(
    integration: &Integration,
    ai_model_id: &str,
    allow_custom: bool,
) -> laravel::Result<(String, Value)> {
    let Some(api_key) = ai::api_key_of(integration) else {
        invalid!(ai_integration_id => "The AI integration has no API key.");
    };

    if allow_custom {
        return Ok((
            ai_model_id.to_owned(),
            json!({
                "text": true,
                "vision": true,
                "structured_output": false,
                "tools": false,
                "custom_model_id": true,
            }),
        ));
    }

    let models = ai::list_models(ai::ai_provider(integration)?, &api_key, false).await?;
    let Some(model) = models
        .iter()
        .rev()
        .find(|model| model.get("id").and_then(Value::as_str) == Some(ai_model_id))
    else {
        invalid!(ai_model_id => "The selected model is not available from the provider.");
    };

    let capabilities: Map<String, Value> = match model.get("capabilities") {
        Some(Value::Object(capabilities)) => capabilities
            .iter()
            .filter(|(_, value)| value.is_boolean())
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
        _ => Map::new(),
    };
    let supports = |key: &str| capabilities.get(key) == Some(&Value::Bool(true));
    if !supports("text") && !supports("vision") {
        invalid!(ai_model_id => "The selected model does not support text or vision requests.");
    }

    Ok((ai_model_id.to_owned(), Value::Object(capabilities)))
}
