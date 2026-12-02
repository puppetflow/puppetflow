mod anthropic;
mod gemini;
mod json;
mod mistral;
mod open_ai;

use laravel::cache;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

pub use json::natural_cmp;

use crate::enums::{IntegrationAiProviderEnum, IntegrationProvider};
use crate::models::{AiModel, Integration};

/// The models a provider offers to an API key, cached for ten minutes.
pub async fn list_models(
    provider: IntegrationAiProviderEnum,
    api_key: &str,
    refresh: bool,
) -> laravel::Result<Vec<Value>> {
    let key = format!(
        "ai-models:v3:{}:{}",
        provider.value(),
        hex::encode(Sha256::digest(api_key.as_bytes()))
    );
    if refresh {
        cache::forget(&key).await?;
    }

    cache::remember(&key, 10.minutes(), async || driver_list_models(provider, api_key).await).await
}

/// Checks an AI integration's config, merged over the existing config when one is given, and
/// returns it with a trimmed API key.
pub async fn validate_config(
    provider: IntegrationAiProviderEnum,
    config: Map<String, Value>,
    existing: Option<&Integration>,
    verify_remote: bool,
) -> laravel::Result<Map<String, Value>> {
    let mut merged = match existing {
        Some(integration) => merge_config_preserving_blank(integration, config),
        None => config,
    };

    let api_key = match merged.get("api_key").and_then(Value::as_str) {
        Some(api_key) if !api_key.trim().is_empty() => api_key.trim().to_owned(),
        _ => {
            return Err(InvalidInput::new()
                .with("config.api_key", "An API key is required.")
                .into());
        }
    };

    if verify_remote {
        list_models(provider, &api_key, true).await?;
    }

    merged.insert("api_key".to_owned(), Value::String(api_key));

    Ok(merged)
}

/// Sends a conversation to the AI model's provider. The result holds `text`, `toolCalls`,
/// `content`, `usage`, `model`, `finishReason`, `raw` and `provider`.
pub async fn execute(
    ai_model: &AiModel,
    capability: &str,
    messages: &[Value],
    mut options: Map<String, Value>,
) -> laravel::Result<Map<String, Value>> {
    let Some(integration) = Integration::find(&ai_model.ai_integration_id).await? else {
        return Err(InvalidInput::new()
            .with("ai_model_id", "The linked AI integration is unavailable.")
            .into());
    };
    let provider = ai_provider(&integration)?;
    let config = config_of(&integration);
    let api_key = match config.get("api_key").and_then(Value::as_str) {
        Some(api_key) if !api_key.is_empty() => api_key.to_owned(),
        _ => {
            return Err(InvalidInput::new()
                .with("ai_model_id", "The linked AI integration has no API key.")
                .into());
        }
    };

    let capabilities = &ai_model.capabilities;
    if capabilities.get(capability) != Some(&Value::Bool(true)) {
        return Err(InvalidInput::new()
            .with(
                "ai_model_id",
                format!("This AI model does not support {capability} input."),
            )
            .into());
    }
    let has_tools = options
        .get("tools")
        .is_some_and(|tools| json::is_array(tools) && !json::is_empty(tools));
    if has_tools && !supports_tools(provider, &ai_model.ai_model_id, capabilities) {
        return Err(InvalidInput::new()
            .with("ai_model_id", "This AI model does not support tool calls.")
            .into());
    }
    if let Some(tools) = options.get_mut("tools") {
        normalize_tools(tools);
    }

    let mut result = driver_message(provider, &api_key, &ai_model.ai_model_id, messages, &options).await?;
    result.insert("provider".to_owned(), Value::String(provider.value().to_owned()));

    Ok(result)
}

/// Deletes the AI models of an AI integration that is being deleted.
pub async fn cleanup(integration: &Integration) -> laravel::Result<()> {
    if integration.category != crate::enums::IntegrationCategoryEnum::Ai {
        return Ok(());
    }

    AiModel::query()
        .filter(AiModel::ai_integration_id.eq(&integration.id))
        .delete()
        .await?;

    Ok(())
}

/// The AI provider of an AI integration.
pub fn ai_provider(integration: &Integration) -> laravel::Result<IntegrationAiProviderEnum> {
    IntegrationProvider::try_from_value(&integration.provider)
        .and_then(IntegrationProvider::ai)
        .ok_or_else(|| laravel::Error::msg("Integration is not configured with an AI provider."))
}

/// The integration's decrypted config as a map, empty when it has none.
pub fn config_of(integration: &Integration) -> Map<String, Value> {
    match integration.config.as_deref() {
        Some(Value::Object(config)) => config.clone(),
        _ => Map::new(),
    }
}

/// The integration's API key, when it has a non-blank one.
pub fn api_key_of(integration: &Integration) -> Option<String> {
    config_of(integration)
        .get("api_key")
        .and_then(Value::as_str)
        .filter(|api_key| !api_key.trim().is_empty())
        .map(str::to_owned)
}

fn merge_config_preserving_blank(integration: &Integration, incoming: Map<String, Value>) -> Map<String, Value> {
    let mut merged = config_of(integration);
    for (key, value) in incoming {
        if !value.is_null() && value.as_str() != Some("") {
            merged.insert(key, value);
        }
    }

    merged
}

async fn driver_list_models(provider: IntegrationAiProviderEnum, api_key: &str) -> laravel::Result<Vec<Value>> {
    match provider {
        IntegrationAiProviderEnum::Openai => open_ai::list_models(api_key).await,
        IntegrationAiProviderEnum::Gemini => gemini::list_models(api_key).await,
        IntegrationAiProviderEnum::Anthropic => anthropic::list_models(api_key).await,
        IntegrationAiProviderEnum::Mistral => mistral::list_models(api_key).await,
    }
}

async fn driver_message(
    provider: IntegrationAiProviderEnum,
    api_key: &str,
    model: &str,
    messages: &[Value],
    options: &Map<String, Value>,
) -> laravel::Result<Map<String, Value>> {
    match provider {
        IntegrationAiProviderEnum::Openai => open_ai::message(api_key, model, messages, options).await,
        IntegrationAiProviderEnum::Gemini => gemini::message(api_key, model, messages, options).await,
        IntegrationAiProviderEnum::Anthropic => anthropic::message(api_key, model, messages, options).await,
        IntegrationAiProviderEnum::Mistral => mistral::message(api_key, model, messages, options).await,
    }
}

fn supports_tools(provider: IntegrationAiProviderEnum, model: &str, capabilities: &Value) -> bool {
    if let Some(Value::Bool(configured)) = capabilities.get("tools") {
        return *configured;
    }

    provider == IntegrationAiProviderEnum::Anthropic
        || (provider == IntegrationAiProviderEnum::Gemini && model.to_lowercase().starts_with("gemini-"))
}

fn normalize_tools(tools: &mut Value) {
    let tools: Vec<&mut Value> = match tools {
        Value::Array(list) => list.iter_mut().collect(),
        Value::Object(map) => map.values_mut().collect(),
        _ => return,
    };

    for tool in tools {
        if let Value::Object(tool) = tool {
            let schema = normalize_input_schema(tool.get("inputSchema"));
            tool.insert("inputSchema".to_owned(), schema);
        }
    }
}

fn normalize_input_schema(schema: Option<&Value>) -> Value {
    let Some(schema) = schema.filter(|schema| json::is_array(schema) && !json::is_empty(schema)) else {
        return json::default_input_schema();
    };

    let mut schema = match schema {
        Value::Object(map) => map.clone(),
        Value::Array(list) => list
            .iter()
            .enumerate()
            .map(|(index, value)| (index.to_string(), value.clone()))
            .collect(),
        _ => Map::new(),
    };
    schema.insert("type".to_owned(), json!("object"));
    let properties = normalize_schema_map(schema.get("properties"));
    schema.insert("properties".to_owned(), properties);

    normalize_schema_node(schema)
}

fn normalize_schema_node(mut schema: Map<String, Value>) -> Value {
    if schema.is_empty() {
        return json!({});
    }

    if schema.contains_key("properties") {
        let properties = normalize_schema_map(schema.get("properties"));
        schema.insert("properties".to_owned(), properties);
    }
    for keyword in ["allOf", "anyOf", "oneOf", "prefixItems"] {
        match schema.get_mut(keyword) {
            Some(Value::Array(children)) => {
                for child in children {
                    *child = normalize_unknown_schema(child.take());
                }
            }
            Some(Value::Object(children)) => {
                for child in children.values_mut() {
                    *child = normalize_unknown_schema(child.take());
                }
            }
            _ => {}
        }
    }
    for keyword in [
        "items",
        "additionalProperties",
        "unevaluatedProperties",
        "contains",
        "not",
        "if",
        "then",
        "else",
        "propertyNames",
    ] {
        if let Some(child) = schema.get_mut(keyword)
            && json::is_array(child)
        {
            *child = normalize_unknown_schema(child.take());
        }
    }

    Value::Object(schema)
}

fn normalize_schema_map(schemas: Option<&Value>) -> Value {
    match schemas {
        Some(Value::Object(map)) if !map.is_empty() => Value::Object(
            map.iter()
                .map(|(key, schema)| (key.clone(), normalize_unknown_schema(schema.clone())))
                .collect(),
        ),
        Some(Value::Array(list)) if !list.is_empty() => {
            Value::Array(list.iter().cloned().map(normalize_unknown_schema).collect())
        }
        _ => json!({}),
    }
}

fn normalize_unknown_schema(schema: Value) -> Value {
    match schema {
        Value::Object(map) => normalize_schema_node(map),
        Value::Array(list) if list.is_empty() => json!({}),
        Value::Array(list) => Value::Array(list),
        other => other,
    }
}
