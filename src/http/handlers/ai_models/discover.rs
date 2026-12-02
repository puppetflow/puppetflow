use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::http::CurrentContext;
use crate::proprietary::services::feature_flags;
use crate::services::ai;

use super::write::usable_integration;

#[laravel::query]
pub struct DiscoverModels {
    #[validate(required)]
    ai_integration_id: String,
    #[validate(max_length(255))]
    q: Option<String>,
    refresh: Option<bool>,
}

pub async fn discover(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("ai_enabled").await?;
    let input: DiscoverModels = request.query().await?;

    let integration = usable_integration(&user, &input.ai_integration_id, &workspace.id).await?;
    let Some(api_key) = ai::api_key_of(&integration) else {
        invalid!(ai_integration_id => "The AI integration has no API key.");
    };

    let mut models = ai::list_models(ai::ai_provider(&integration)?, &api_key, input.refresh.unwrap_or(false)).await?;
    let query = input.q.as_deref().unwrap_or_default().trim().to_lowercase();
    if !query.is_empty() {
        models.retain(|model| {
            let text = |key: &str| {
                model
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_lowercase()
            };

            text("id").contains(&query) || text("label").contains(&query)
        });
    }

    Ok(Json(json!({
        "ai_integration": {
            "id": integration.id,
            "name": integration.name,
            "provider": integration.provider,
        },
        "models": models,
    })))
}
