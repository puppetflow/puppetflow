use laravel::prelude::*;
use serde_json::{Map, Value};

use crate::enums::IntegrationCategoryEnum;
use crate::http::middleware::runner_capability::RunnerCapability;
use crate::models::{AiModel, Flow, FlowRun, Integration, User};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use};
use crate::proprietary::services::feature_flags;
use crate::services::ai;

const MESSAGE_KEYS: [&str; 2] = ["role", "content"];
const CONTENT_KEYS: [&str; 10] = [
    "type",
    "text",
    "data",
    "mime_type",
    "id",
    "name",
    "arguments",
    "arguments_json",
    "tool_call_id",
    "thought_signature",
];

#[laravel::input]
#[validate(anyone)]
pub struct ExecuteAi {
    #[validate(required, max_length(255), regex(r"^[A-Za-z0-9_-]+$"))]
    ai_model_id: String,
    #[validate(required, one_of("text", "vision"))]
    capability: String,
    #[validate(required, max_items(50))]
    messages: Vec<AiMessage>,
    options: Option<AiOptions>,
}

#[laravel::input]
pub struct AiMessage {
    #[validate(required, one_of("user", "assistant", "system", "tool"))]
    role: String,
    #[validate(required, max_items(20))]
    content: Vec<AiContent>,
}

#[laravel::input]
pub struct AiContent {
    #[validate(required, one_of("text", "image", "tool_call", "tool_result"))]
    r#type: String,
    #[validate(max_length(100000))]
    text: Option<String>,
    #[validate(max_length(6990508))]
    data: Option<String>,
    #[validate(one_of("image/jpeg", "image/png", "image/webp", "image/gif"))]
    mime_type: Option<String>,
    #[validate(max_length(255))]
    id: Option<String>,
    #[validate(max_length(255))]
    name: Option<String>,
    arguments: Option<Map<String, Value>>,
    #[validate(json, max_length(1000000))]
    arguments_json: Option<String>,
    #[validate(max_length(255))]
    tool_call_id: Option<String>,
    #[validate(max_length(100000))]
    thought_signature: Option<String>,
}

#[laravel::input]
pub struct AiOptions {
    #[validate(max_items(256))]
    tools: Option<Vec<AiTool>>,
}

#[laravel::input]
pub struct AiTool {
    #[validate(required, max_length(64))]
    name: String,
    #[validate(max_length(4096))]
    description: Option<String>,
    #[allow(non_snake_case)]
    #[validate(required)]
    inputSchema: Map<String, Value>,
}

pub async fn execute(RunnerCapability { run, .. }: RunnerCapability, request: Request) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("ai_enabled").await?;
    let input: ExecuteAi = request.validate().await?;
    let body = request
        .content()
        .and_then(|body| serde_json::from_slice::<Value>(body).ok())
        .unwrap_or(Value::Null);
    // Only tools have rules, so the raw options (system, sampling, response_format, timeout) are forwarded.
    let options = match body.get("options") {
        Some(Value::Object(options)) => options.clone(),
        _ => Map::new(),
    };
    let messages = validated_messages(body.get("messages"));

    let (flow, actor) = runtime_context(&run).await?;
    let context = AuthorizationContext::for_workspace(&actor, &flow.workspace_id).await?;

    let mut candidates = AiModel::query()
        .filter(AiModel::id.eq(input.ai_model_id.as_str()))
        .filter(AiModel::workspace_id.eq(flow.workspace_id.as_str()))
        .filter(AiModel::is_active.eq(true))
        .filter(AiModel::stale.eq(false))
        .filter(shared_use(&context, &SharedColumns::of("ai_models")))
        .get()
        .await?
        .into_iter()
        .filter(|model| model.capabilities.get(&input.capability) == Some(&Value::Bool(true)))
        .collect::<Vec<_>>();
    candidates.sort_by_key(|model| model.user_id != actor.id);
    let Some(ai_model) = candidates.into_iter().next() else {
        return Err(laravel::abort_with(404, "AI model not found or not available."));
    };

    let integration = Integration::query()
        .filter(Integration::id.eq(ai_model.ai_integration_id.as_str()))
        .filter(Integration::workspace_id.eq(flow.workspace_id.as_str()))
        .filter(Integration::category.eq(IntegrationCategoryEnum::Ai))
        .filter(Integration::is_active.eq(true))
        .filter(Integration::stale.eq(false))
        .filter(shared_use(&context, &SharedColumns::of("integrations")))
        .first()
        .await?;
    if integration.is_none() {
        return Err(laravel::abort_with(404, "AI integration not found or not available."));
    }

    let result = ai::execute(&ai_model, &input.capability, &messages, options).await?;

    Ok(Json(Value::Object(result)))
}

/// The active run's flow and the user it acts for.
async fn runtime_context(run: &FlowRun) -> laravel::Result<(Flow, User)> {
    if run.status != "running" {
        return Err(laravel::abort_with(409, "The flow run is not active."));
    }
    let flow = Flow::find(&run.flow_id).await?;
    let actor = match &run.triggered_by {
        Some(user_id) => User::find(user_id.clone()).await?,
        None => None,
    };

    match (flow, actor) {
        (Some(flow), Some(actor)) => Ok((flow, actor)),
        _ => Err(laravel::abort(403)),
    }
}

/// The messages as validated: only the keys that have rules are kept.
fn validated_messages(messages: Option<&Value>) -> Vec<Value> {
    let Some(Value::Array(messages)) = messages else {
        return Vec::new();
    };

    messages
        .iter()
        .map(|message| {
            let mut kept = only(message, &MESSAGE_KEYS);
            if let Some(Value::Array(content)) = kept.get("content") {
                let content = content
                    .iter()
                    .map(|part| Value::Object(only(part, &CONTENT_KEYS)))
                    .collect();
                kept.insert("content".to_owned(), Value::Array(content));
            }
            Value::Object(kept)
        })
        .collect()
}

fn only(value: &Value, keys: &[&str]) -> Map<String, Value> {
    let Value::Object(map) = value else {
        return Map::new();
    };

    map.iter()
        .filter(|(key, _)| keys.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}
