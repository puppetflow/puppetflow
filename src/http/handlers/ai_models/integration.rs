use laravel::prelude::*;
use laravel::validation::{Sometimes, invalid};
use serde_json::{Map, Value, json};

use crate::enums::{IntegrationAiProviderEnum, IntegrationCategoryEnum};
use crate::http::CurrentContext;
use crate::models::{AiModel, Integration};
use crate::proprietary::policies::IntegrationPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::ai;

use super::usages::find_flows_using_ai_model;

#[laravel::input]
#[validate(authenticated)]
pub struct ValidateAiConfig {
    integration_id: Sometimes<String>,
    #[validate(required_without(integration_id), one_of("openai", "gemini", "anthropic", "mistral"))]
    provider: Option<String>,
    #[validate(required_without(integration_id))]
    config: Option<Map<String, Value>>,
}

pub async fn validate(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("ai_enabled").await?;
    let input: ValidateAiConfig = request.validate().await?;

    let mut existing = None;
    if let Sometimes::Present(integration_id) = &input.integration_id {
        let Some(integration) = Integration::query()
            .filter(Integration::workspace_id.eq(&workspace.id))
            .filter(Integration::id.eq(integration_id))
            .first()
            .await?
        else {
            invalid!(integration_id => "The selected integration id is invalid.");
        };
        feature_flags::abort_if_integration_unavailable(&integration).await?;
        user.authorize(IntegrationPolicy::r#use, &integration).await?;
        laravel::abort_if(integration.category != IntegrationCategoryEnum::Ai, 422)?;
        existing = Some(integration);
    }

    let provider = input
        .provider
        .clone()
        .or_else(|| existing.as_ref().map(|integration| integration.provider.clone()));
    let Some(provider) = provider.as_deref().and_then(IntegrationAiProviderEnum::try_from_value) else {
        return Err(laravel::abort(422));
    };
    ai::validate_config(provider, input.config.unwrap_or_default(), existing.as_ref(), true).await?;

    Ok(Json(json!({ "valid": true })))
}

pub async fn usages(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("ai_enabled").await?;
    laravel::abort_if(integration.workspace_id != workspace.id, 404)?;
    feature_flags::abort_if_integration_unavailable(&integration).await?;
    user.authorize(IntegrationPolicy::update, &integration).await?;
    laravel::abort_if(integration.category != IntegrationCategoryEnum::Ai, 422)?;

    let models = AiModel::query()
        .filter(AiModel::ai_integration_id.eq(&integration.id))
        .filter(AiModel::stale.eq(false))
        .order_by(AiModel::name)
        .get()
        .await?;

    let mut flows: Vec<Value> = Vec::new();
    for model in &models {
        for flow in find_flows_using_ai_model(&model.id, &integration.workspace_id, &user).await? {
            if !flows.iter().any(|existing| existing["flow_id"] == flow["flow_id"]) {
                flows.push(flow);
            }
        }
    }

    let models: Vec<Value> = models
        .iter()
        .map(|model| json!({ "id": model.id, "name": model.name, "workspace_id": model.workspace_id }))
        .collect();

    Ok(Json(json!({
        "models": models,
        "flows": flows,
    })))
}
