// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use fancy_regex::Regex;
use laravel::prelude::*;
use laravel::validation::{Rule, Rules, ValidatesRequest, invalid};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::enums::IntegrationCategoryEnum;
use crate::http::CurrentContext;
use crate::http::handlers::integrations::messenger::{
    Ability, authorize_integration, ensure_category, find_workspace_integration,
};
use crate::models::{Flow, FlowTrigger, FlowUserInput, Integration, UserVariable};
use crate::proprietary::dto::integration::VaultConfig;
use crate::proprietary::enums::IntegrationVaultProviderEnum;
use crate::proprietary::policies::IntegrationPolicy;
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::integration::vault;
use crate::services::flow::serialization::icon_url;

#[laravel::input]
pub struct ValidateVault {
    integration_id: Option<String>,
    #[validate(required_without(integration_id))]
    provider: Option<String>,
    #[validate(required_without(integration_id))]
    config: Option<Map<String, Value>>,
}

impl ValidatesRequest for ValidateVault {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("provider", [Rule::one_of(IntegrationVaultProviderEnum::values())]))
    }
}

#[derive(Deserialize)]
pub struct VaultParams {
    #[serde(rename = "vaultId")]
    vault_id: String,
}

#[derive(Deserialize)]
pub struct VaultItemParams {
    #[serde(rename = "vaultId")]
    vault_id: String,
    #[serde(rename = "itemId")]
    item_id: String,
}

pub async fn validate(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("vaults_enabled").await?;
    let input: ValidateVault = request.validate().await?;

    let config = match input.integration_id.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => {
            let Some(integration) = find_workspace_integration(&workspace.id, id).await? else {
                invalid!(integration_id => "The selected integration id is invalid.");
            };
            feature_flags::abort_if_integration_unavailable(&integration).await?;
            user.authorize(IntegrationPolicy::r#use, &integration).await?;
            ensure_category(&integration, IntegrationCategoryEnum::Vault)?;

            let values = match input.config.filter(|config| !config.is_empty()) {
                Some(config) => integration.merge_config_preserving_blank(config),
                None => integration.config_map(),
            };
            VaultConfig::hydrate(integration.vault_provider()?, Value::Object(values))
        }
        None => {
            let provider = input
                .provider
                .as_deref()
                .and_then(IntegrationVaultProviderEnum::try_from_value)
                .or_abort(422)?;

            VaultConfig::hydrate(provider, Value::Object(input.config.unwrap_or_default()))
        }
    };

    Ok(Json(serde_json::to_value(vault::validate(&config).await)?))
}

pub async fn list_vaults(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
) -> laravel::Result<Json<Value>> {
    authorize_vault(&user, &workspace, &integration, Ability::Use).await?;

    let vaults = vault::list_vaults(&integration.vault_config()?).await?;

    Ok(Json(serde_json::to_value(vaults)?))
}

pub async fn list_vault_items(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
    Params(params): Params<VaultParams>,
) -> laravel::Result<Json<Value>> {
    authorize_vault(&user, &workspace, &integration, Ability::Use).await?;

    let items = vault::list_items(&integration.vault_config()?, &params.vault_id).await?;

    Ok(Json(serde_json::to_value(items)?))
}

pub async fn list_vault_item_fields(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
    Params(params): Params<VaultItemParams>,
) -> laravel::Result<Json<Value>> {
    authorize_vault(&user, &workspace, &integration, Ability::Use).await?;

    let fields = vault::list_item_fields(&integration.vault_config()?, &params.vault_id, &params.item_id).await?;

    Ok(Json(serde_json::to_value(fields)?))
}

pub async fn usages(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_stale(integration.stale)?;
    authorize_integration(&user, &workspace, &integration, Ability::Update).await?;
    ensure_category(&integration, IntegrationCategoryEnum::Vault)?;

    let variables = UserVariable::query()
        .filter(UserVariable::vault_integration_id.eq(&integration.id))
        .get()
        .await?;
    if variables.is_empty() {
        return Ok(Json(json!({ "variables": [], "flows": [] })));
    }

    let mut flows: Vec<Value> = Vec::new();
    let mut add = |flow: &Flow| {
        if !flows.iter().any(|existing| existing["flow_id"] == flow.id.as_str()) {
            flows.push(json!({
                "flow_id": flow.id,
                "flow_name": flow.name,
                "icon_type": flow.icon_type,
                "icon_value": flow.icon_value,
                "icon_color": flow.icon_color,
                "icon_url": icon_url(flow),
            }));
        }
    };

    for variable in &variables {
        let pattern = format!("${{vars.{}", variable.id);
        let escaped = fancy_regex::escape(&variable.id);
        let code_patterns = [
            Regex::new(&format!(r#"\$vars\s*\(\s*(["']){escaped}(?=\1|\.)"#))?,
            Regex::new(&format!(r#"\$totp\s*\(\s*(["']){escaped}(?=\1)"#))?,
        ];
        let matches = |text: &str| {
            code_patterns
                .iter()
                .any(|pattern| pattern.is_match(text).unwrap_or(false))
        };
        let workspace_id = variable.workspace_id.as_str();
        let in_workspace = laravel::db::raw!("flow_id in (select id from flows where workspace_id = {workspace_id})");

        let candidates = Flow::query()
            .filter(Flow::workspace_id.eq(&variable.workspace_id))
            .filter(
                Flow::default_inputs.expr().is_not_null()
                    | Flow::code.is_not_null()
                    | Flow::nodal_graph.expr().is_not_null(),
            )
            .get()
            .await?;
        for flow in &candidates {
            let default_inputs = php_json(flow.default_inputs.as_ref())?;
            let graph = php_json(flow.nodal_graph.as_ref())?;
            let code = flow.code.as_deref().unwrap_or_default();
            if default_inputs.contains(&pattern) || graph.contains(&pattern) || matches(code) || matches(&graph) {
                add(flow);
            }
        }

        let triggers = FlowTrigger::query()
            .filter(in_workspace.clone())
            .with(FlowTrigger::flow)
            .get()
            .await?;
        for trigger in &triggers {
            if php_json(trigger.input_template.as_ref())?.contains(&pattern)
                && let Some(flow) = trigger.flow.try_loaded()
            {
                add(flow);
            }
        }

        let inputs = FlowUserInput::query()
            .filter(in_workspace)
            .with(FlowUserInput::flow)
            .get()
            .await?;
        for input in &inputs {
            let encoded = match input.input.as_ref() {
                Some(Value::String(input)) => input.clone(),
                Some(input @ (Value::Object(_) | Value::Array(_))) => serde_json::to_string(input)?,
                _ => String::new(),
            };
            if encoded.contains(&pattern)
                && let Some(flow) = input.flow.try_loaded()
            {
                add(flow);
            }
        }
    }

    let variables: Vec<Value> = variables
        .iter()
        .map(|variable| json!({ "id": variable.id, "key": variable.key }))
        .collect();

    Ok(Json(json!({ "variables": variables, "flows": flows })))
}

async fn authorize_vault(
    user: &crate::models::User,
    workspace: &crate::models::Workspace,
    integration: &Integration,
    ability: Ability,
) -> laravel::Result<()> {
    feature_flags::abort_if_integration_unavailable(integration).await?;
    authorize_integration(user, workspace, integration, ability).await?;
    ensure_category(integration, IntegrationCategoryEnum::Vault)
}

/// A JSON column encoded as PHP's `json_encode($value ?? [])` would.
fn php_json(value: Option<&Value>) -> laravel::Result<String> {
    Ok(match value {
        None | Some(Value::Null) => "[]".to_owned(),
        Some(value) => serde_json::to_string(value)?,
    })
}
