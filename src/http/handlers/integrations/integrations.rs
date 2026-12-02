use std::collections::HashMap;

use laravel::db;
use laravel::http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::{Rule, Rules, Sometimes, ValidatesRequest, invalid};
use serde_json::{Map, Value, json};

use crate::enums::{IntegrationCategoryEnum, IntegrationProvider, IntegrationProviderInterface};
use crate::http::handlers::ai_models::summary;
use crate::http::{CurrentContext, FlashMessage};
use crate::models::{AiModel, Integration, User};
use crate::proprietary::authorization::visibility::{SharedColumns, shared_view};
use crate::proprietary::authorization::{assignment, scope};
use crate::proprietary::policies::IntegrationPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::explorer::ownership;
use crate::services::{ai, integration as integrations};
use crate::support::crypt::SafeEncrypted;
use crate::support::ids;

#[laravel::input]
pub struct StoreIntegration {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required)]
    category: String,
    #[validate(required)]
    provider: String,
    config: Option<Map<String, Value>>,
    scope: Sometimes<String>,
    team_id: Option<String>,
}

impl ValidatesRequest for StoreIntegration {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules
            .field("category", [Rule::one_of(IntegrationCategoryEnum::values())])
            .field("scope", [Rule::one_of(feature_flags::allowed_scopes("owner").await?)]))
    }
}

#[laravel::input]
pub struct UpdateIntegration {
    #[validate(max_length(255))]
    name: Sometimes<String>,
    config: Sometimes<Map<String, Value>>,
    is_active: Sometimes<bool>,
    scope: Sometimes<String>,
    team_id: Sometimes<Option<String>>,
    #[validate(exists(User::id))]
    user_id: Sometimes<Option<String>>,
}

impl ValidatesRequest for UpdateIntegration {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("scope", [Rule::one_of(feature_flags::allowed_scopes("owner").await?)]))
    }
}

pub async fn index(
    CurrentContext {
        user,
        workspace,
        authorization,
    }: CurrentContext,
) -> laravel::Result<Page> {
    let workspace_id = workspace.id.as_str();
    let is_admin = scope::is_administrator(&authorization);
    integrations::mailbox::managed::sync_for_workspace(Some(&workspace), Some(&user)).await?;

    let mut query = Integration::query()
        .filter(Integration::stale.eq(false))
        .filter(Integration::category.is_in(enabled_categories().await?))
        .with((Integration::user, Integration::team))
        .order_by(Integration::category)
        .order_by(Integration::provider)
        .order_by(Integration::name)
        .filter(shared_view(&authorization, &SharedColumns::of("integrations")));
    if !feature_flags::enabled("mailbox_enabled").await? {
        query = query.filter(Integration::provider.ne("mailbox"));
    }
    let integrations = query.get().await?;

    let roles = ownership::owner_workspace_roles(
        workspace_id,
        integrations.iter().map(|integration| integration.user_id.clone()),
    )
    .await?;
    let integrations: Vec<Value> = integrations
        .iter()
        .map(|integration| Value::Object(integration_json(integration, &roles)))
        .collect();

    Ok(inertia::render(
        "Integrations/Integrations",
        props! {
            integrations => integrations,
            isWorkspaceAdmin => is_admin,
            teams => summary::teams(workspace_id).await?,
        },
    ))
}

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    let wants_json = request.wants_json();
    let input: StoreIntegration = request.validate().await?;
    let workspace_id = workspace.id.as_str();
    let team_id = ownership::resolve_workspace_team_id(input.team_id.as_deref(), workspace_id).await?;
    let mut config = input.config.unwrap_or_default();

    let category = IntegrationCategoryEnum::try_from_value(&input.category).or_abort(422)?;
    feature_flags::abort_if_disabled(feature_flags::flag_for_integration_category(category.value())).await?;

    let Ok(provider) = category.resolve_provider(&input.provider) else {
        invalid!(provider => "The selected provider is invalid.");
    };
    if let Some(ai_provider) = provider.ai() {
        config = ai::validate_config(ai_provider, config, None, true).await?;
    }
    if input.provider == "mailbox" {
        feature_flags::abort_if_disabled("mailbox_enabled").await?;
    }

    let scope = input.scope.present().cloned().unwrap_or_else(|| "owner".to_owned());
    let team_id = if scope == "team" { team_id } else { None };
    assignment::validate(workspace_id, &user.id, &scope, team_id.as_deref(), None, None).await?;

    let mut integration = Integration::create()
        .id(ids::generate(Integration::ID_PREFIX))
        .workspace_id(workspace_id)
        .user_id(&user.id)
        .category(provider.category())
        .provider(provider.value())
        .name(&input.name)
        .config(SafeEncrypted::new(Value::Object(config))?)
        .scope(&scope)
        .team_id(team_id)
        .await?;

    if let Some(repository) = provider.repository() {
        let config = integration.config.as_deref().cloned().unwrap_or_else(|| json!({}));
        let integration_id = integration.id.clone();
        let initialized = repository.initialize_config(config, |provider| {
            Ok(oauth_authorize_url(provider.value(), &integration_id))
        })?;
        integration.update().config(SafeEncrypted::new(initialized)?).await?;
    }

    if wants_json {
        return Ok((
            StatusCode::CREATED,
            Json(json!({ "integration": integration.to_array() })),
        )
            .into_response());
    }

    Ok(Redirect::back().with_success("Integration created.").into_response())
}

pub async fn update(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut integration: Integration,
    request: Request,
) -> laravel::Result<Response> {
    laravel::abort_unless(integration.workspace_id == workspace.id, 404)?;
    feature_flags::abort_if_integration_unavailable(&integration).await?;
    if integration.provider == "mailbox" {
        feature_flags::abort_if_disabled("mailbox_enabled").await?;
    }
    user.authorize(IntegrationPolicy::update, &integration).await?;
    abort_if_readonly(&integration)?;

    let wants_json = request.wants_json();
    let mut input: UpdateIntegration = request.validate().await?;
    if let Sometimes::Present(team_id) = &input.team_id {
        input.team_id = Sometimes::Present(
            ownership::resolve_workspace_team_id(team_id.as_deref(), &integration.workspace_id).await?,
        );
    }

    let scope_changed = input.scope.present().is_some_and(|scope| *scope != integration.scope);
    let team_changed = input
        .team_id
        .present()
        .is_some_and(|team_id| *team_id != integration.team_id);
    if scope_changed || team_changed {
        user.authorize(IntegrationPolicy::manage_scope, &integration).await?;
    }

    let target_scope = input
        .scope
        .present()
        .cloned()
        .unwrap_or_else(|| integration.scope.clone());
    let mut target_team_id = None;
    if target_scope == "team" {
        target_team_id = input
            .team_id
            .present()
            .cloned()
            .flatten()
            .or_else(|| integration.team_id.clone());
        input.team_id = Sometimes::Present(target_team_id.clone());
    } else if !input.scope.is_missing() || !input.team_id.is_missing() {
        input.team_id = Sometimes::Present(None);
    }

    let config = match input.config.present() {
        Some(config) => match integration.provider_enum().and_then(IntegrationProvider::ai) {
            Some(ai_provider) => {
                Some(ai::validate_config(ai_provider, config.clone(), Some(&integration), true).await?)
            }
            None => Some(integration.merge_config_preserving_blank(config.clone())),
        },
        None => None,
    };

    let requested_owner = input.user_id.present().cloned().flatten();
    let owner_id = ownership::resolve_owner_id(
        &user,
        &integration.workspace_id,
        &integration.user_id,
        requested_owner.as_deref(),
        "user_id",
    )
    .await?;
    validate_ai_model_visibility(&integration, &target_scope, &owner_id, target_team_id.as_deref()).await?;
    assignment::validate(
        &integration.workspace_id,
        &owner_id,
        &target_scope,
        target_team_id.as_deref(),
        None,
        None,
    )
    .await?;

    let mut update = integration.update();
    if let Sometimes::Present(name) = input.name {
        update = update.name(name);
    }
    if let Some(config) = config {
        update = update.config(SafeEncrypted::new(Value::Object(config))?);
    }
    if let Sometimes::Present(is_active) = input.is_active {
        update = update.is_active(is_active);
    }
    if let Sometimes::Present(scope) = input.scope {
        update = update.scope(scope);
    }
    if let Sometimes::Present(team_id) = input.team_id {
        update = update.team_id(team_id);
    }
    if requested_owner.is_some() {
        update = update.user_id(owner_id);
    }
    update.await?;

    if wants_json {
        let fresh = Integration::find(&integration.id).await?;
        return Ok(Json(json!({ "integration": fresh.map(|fresh| fresh.to_array()) })).into_response());
    }

    Ok(Redirect::back().with_success("Integration updated.").into_response())
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
) -> laravel::Result<Redirect> {
    laravel::abort_unless(integration.workspace_id == workspace.id, 404)?;
    user.authorize(IntegrationPolicy::delete, &integration).await?;
    abort_if_readonly(&integration)?;

    db::transaction(async move |_| integrations::delete(integration).await).await?;

    Ok(Redirect::back().with_success("Integration deleted."))
}

pub(crate) fn abort_if_readonly(integration: &Integration) -> laravel::Result<()> {
    if integration.is_readonly() {
        return Err(laravel::abort_with(
            403,
            "This integration is managed by the instance and is read-only.",
        ));
    }

    Ok(())
}

/// The `integrations.{gitlab,gitea}.authorize` URL of the integration.
pub(crate) fn oauth_authorize_url(provider: &str, integration_id: &str) -> String {
    format!(
        "{}/integrations/{provider}/{integration_id}/authorize",
        laravel::config().app.url.trim_end_matches('/')
    )
}

/// The integration as the integrations page lists it, with its owner and team.
fn integration_json(integration: &Integration, roles: &HashMap<String, String>) -> Map<String, Value> {
    let mut map = integration.to_array();
    let role = ownership::role_of(roles, Some(&integration.user_id));
    crate::support::json::insert_after(&mut map, "stale", "owner_workspace_role", Value::String(role));
    map.insert("user".to_owned(), summary::user(integration.user.try_loaded()));
    map.insert(
        "team".to_owned(),
        summary::team(integration.team.try_loaded().and_then(Option::as_ref)),
    );

    map
}

async fn enabled_categories() -> laravel::Result<Vec<IntegrationCategoryEnum>> {
    let mut categories = Vec::new();
    for category in IntegrationCategoryEnum::values() {
        let Some(category) = IntegrationCategoryEnum::try_from_value(category) else {
            continue;
        };
        if feature_flags::enabled(feature_flags::flag_for_integration_category(category.value())).await? {
            categories.push(category);
        }
    }

    Ok(categories)
}

/// Refuses to restrict an AI integration while AI models using it are shared more broadly.
async fn validate_ai_model_visibility(
    integration: &Integration,
    scope: &str,
    owner_id: &str,
    team_id: Option<&str>,
) -> laravel::Result<()> {
    if integration.category != IntegrationCategoryEnum::Ai || scope == "workspace" {
        return Ok(());
    }

    let workspace_id = integration.workspace_id.as_str();
    let query = AiModel::query().filter(AiModel::ai_integration_id.eq(&integration.id));
    let query = if scope == "team" {
        query.filter(db::raw!(
            "(scope = 'workspace'
                or (scope = 'team' and team_id != {team_id})
                or (scope = 'user' and (
                    not exists (select 1 from users where users.id = ai_models.user_id)
                    or exists (
                        select 1 from users
                        where users.id = ai_models.user_id
                            and users.role != 'admin'
                            and not exists (
                                select 1 from team_user
                                where team_user.user_id = users.id and team_user.team_id = {team_id}
                            )
                            and not exists (
                                select 1 from user_workspace
                                where user_workspace.user_id = users.id
                                    and user_workspace.workspace_id = {workspace_id}
                                    and user_workspace.role in ('admin', 'manager')
                            )
                    )
                )))"
        ))
    } else {
        query.filter(AiModel::scope.ne("user") | AiModel::user_id.ne(owner_id))
    };

    if query.exists().await? {
        invalid!(scope => "Update or delete AI models that are shared more broadly before restricting this AI integration.");
    }

    Ok(())
}
