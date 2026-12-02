// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::StatusCode;
use laravel::prelude::*;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::dto::integration::IntOrString;
use crate::enums::IntegrationCategoryEnum;
use crate::http::handlers::integrations::integrations::abort_if_readonly;
use crate::http::{CurrentContext, FlashMessage};
use crate::models::{Integration, User};
use crate::proprietary::dto::integration::GithubRepositoryConfig;
use crate::proprietary::policies::IntegrationPolicy;
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::integration::repository::github_app;
use crate::support::crypt::SafeEncrypted;
use crate::support::ids;

const MANIFEST_STATE: &str = "github_app_manifest_state";
const PENDING_NAME: &str = "github_app_pending_name";

#[derive(Serialize, Deserialize)]
struct ManifestState {
    value: String,
    webhook_id: String,
    expires_at: i64,
}

#[laravel::input]
pub struct PendingName {
    #[validate(required, max_length(255))]
    name: String,
}

impl laravel::validation::ValidatesRequest for PendingName {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }
}

#[laravel::query]
pub struct CallbackQuery {
    state: Option<String>,
    code: Option<String>,
}

#[laravel::query]
pub struct SetupQuery {
    installation_id: Option<String>,
    integration_id: Option<String>,
}

#[laravel::query]
pub struct InstallUrlQuery {
    integration_id: Option<String>,
}

pub async fn manifest(request: Request) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("vcs_enabled").await?;

    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| laravel::Error::msg(error.to_string()))?;
    let state = hex::encode(bytes);
    let webhook_id = Integration::new_webhook_id();
    request.session()?.put(
        MANIFEST_STATE,
        ManifestState {
            value: state.clone(),
            webhook_id: webhook_id.clone(),
            expires_at: laravel::now().timestamp().as_second() + 600,
        },
    );

    Ok(Json(json!({
        "manifest": github_app::build_manifest(&webhook_id),
        "action_url": "https://github.com/settings/apps/new",
        "state": state,
    })))
}

pub async fn store_pending_name(request: Request) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("vcs_enabled").await?;
    let input: PendingName = request.validate().await?;
    request.session()?.put(PENDING_NAME, input.name);

    Ok(Json(json!({ "ok": true })))
}

pub async fn callback(
    CurrentContext { user, workspace, .. }: CurrentContext,
    Query(query): Query<CallbackQuery>,
    request: Request,
) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("vcs_enabled").await?;
    let session = request.session()?;
    let stored: Option<ManifestState> = session.pull(MANIFEST_STATE);

    let webhook_pattern = Regex::new(r"\A[a-f0-9]{64}\z").expect("the webhook ID pattern is valid");
    let state = stored.filter(|stored| {
        webhook_pattern.is_match(&stored.webhook_id)
            && stored.expires_at >= laravel::now().timestamp().as_second()
            && query
                .state
                .as_deref()
                .is_some_and(|returned| constant_time_eq(stored.value.as_bytes(), returned.as_bytes()))
    });
    let Some(state) = state else {
        session.forget(PENDING_NAME);
        return Ok(integrations_page().with_error("GitHub returned an invalid or expired manifest state."));
    };

    let Some(code) = query.code.filter(|code| !code.is_empty()) else {
        session.forget(PENDING_NAME);
        return Ok(integrations_page().with_error("GitHub did not return a valid code."));
    };

    let pending_name: Option<Value> = session.pull(PENDING_NAME);
    let pending_name = match pending_name {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) => Some(name),
        Some(_) => return Ok(integrations_page().with_error("The pending GitHub App name is invalid.")),
    };

    match handle_callback(&code, &state.webhook_id, &workspace.id, &user, pending_name).await? {
        Ok(integration_id) => Ok(integrations_page().with("external_app_integration_id", integration_id)),
        Err(error) => Ok(integrations_page().with_error(error)),
    }
}

pub async fn setup(
    CurrentContext { user, workspace, .. }: CurrentContext,
    Query(query): Query<SetupQuery>,
) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("vcs_enabled").await?;
    let Some(installation_id) = query.installation_id.filter(|id| !id.is_empty()) else {
        return Ok(integrations_page().with_error("Missing installation ID."));
    };

    let integration = match query.integration_id.filter(|id| !id.is_empty()) {
        Some(id) => Some(
            Integration::query()
                .filter(Integration::workspace_id.eq(&workspace.id))
                .filter(Integration::id.eq(id))
                .first()
                .await?
                .or_abort(404)?,
        ),
        None => first_updatable_github_app(&user, &workspace.id).await?,
    };
    let Some(integration) = integration else {
        return Err(laravel::abort_with(404, "No GitHub App found. Create one first."));
    };
    user.authorize(IntegrationPolicy::update, &integration).await?;
    abort_if_readonly(&integration)?;

    if let Err(error) = handle_installation(integration, &installation_id).await? {
        return Ok(integrations_page().with_error(error));
    }

    Ok(integrations_page().with_success("GitHub App installed successfully."))
}

pub async fn install_url(
    CurrentContext { user, workspace, .. }: CurrentContext,
    Query(query): Query<InstallUrlQuery>,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("vcs_enabled").await?;

    let integration = match query.integration_id.filter(|id| !id.is_empty()) {
        Some(id) => {
            Integration::query()
                .filter(Integration::workspace_id.eq(&workspace.id))
                .filter(Integration::id.eq(id))
                .first()
                .await?
        }
        None => first_updatable_github_app(&user, &workspace.id).await?,
    };
    if let Some(integration) = &integration {
        feature_flags::abort_if_stale(integration.stale)?;
        user.authorize(IntegrationPolicy::update, integration).await?;
        abort_if_readonly(integration)?;
    }

    let config = GithubRepositoryConfig::from_array(
        integration
            .as_ref()
            .and_then(|integration| integration.config.as_deref().cloned()),
    );
    let slug = config.slug();
    if slug.is_empty() {
        return Ok((StatusCode::NOT_FOUND, Json(json!({ "error": "No GitHub App found." }))).into_response());
    }

    Ok(Json(json!({ "url": github_app::install_url(&slug) })).into_response())
}

/// Creates the integration of a GitHub App that GitHub created from the manifest, or explains why
/// it couldn't.
async fn handle_callback(
    code: &str,
    webhook_id: &str,
    workspace_id: &str,
    user: &User,
    pending_name: Option<String>,
) -> laravel::Result<Result<String, String>> {
    if !feature_flags::enabled("vcs_enabled").await? {
        return Ok(Err("Repository integrations are disabled.".to_owned()));
    }

    let data = match github_app::exchange_code(code).await {
        Ok(data) => data,
        Err(error) => return Ok(Err(error.to_string())),
    };
    let config = github_app::extract_config(&data)?;
    if config.webhook_secret().is_empty() {
        return Ok(Err(
            "GitHub did not return a webhook secret. The app was not connected.".to_owned(),
        ));
    }

    let is_organization = data
        .get("owner")
        .and_then(|owner| owner.get("type"))
        .and_then(Value::as_str)
        == Some("Organization");
    let name = pending_name.filter(|name| !name.is_empty()).unwrap_or_else(|| {
        data.get("name")
            .and_then(Value::as_str)
            .map_or_else(|| "GitHub".to_owned(), str::to_owned)
    });

    let integration = Integration::create()
        .id(ids::generate(Integration::ID_PREFIX))
        .workspace_id(workspace_id)
        .user_id(&user.id)
        .provider("github")
        .category(IntegrationCategoryEnum::Repository)
        .name(name)
        .config(SafeEncrypted::new(config.clone().into_value())?)
        .scope(if is_organization { "workspace" } else { "owner" })
        .webhook_id(Some(webhook_id.to_owned()))
        .await?;

    if let Err(error) = github_app::configure_setup_url(&config, &integration.id, webhook_id).await {
        tracing::debug!(%error, "GitHub App setup URL must be configured manually.");
    }

    Ok(Ok(integration.id))
}

async fn handle_installation(
    mut integration: Integration,
    installation_id: &str,
) -> laravel::Result<Result<(), String>> {
    if integration.stale || !feature_flags::enabled("vcs_enabled").await? {
        return Ok(Err("No GitHub App found. Create one first.".to_owned()));
    }

    let config = GithubRepositoryConfig::from_array(integration.config.as_deref().cloned())
        .with_installation_id(IntOrString::String(installation_id.to_owned()));
    integration
        .update()
        .config(SafeEncrypted::new(config.into_value())?)
        .await?;

    Ok(Ok(()))
}

async fn first_updatable_github_app(user: &User, workspace_id: &str) -> laravel::Result<Option<Integration>> {
    let candidates = Integration::query()
        .filter(Integration::workspace_id.eq(workspace_id))
        .filter(Integration::provider.eq("github"))
        .filter(Integration::category.eq(IntegrationCategoryEnum::Repository))
        .filter(Integration::stale.eq(false))
        .get()
        .await?;
    for candidate in candidates {
        if user.can(IntegrationPolicy::update, &candidate).await? {
            return Ok(Some(candidate));
        }
    }

    Ok(None)
}

fn integrations_page() -> Redirect {
    Redirect::to("/integrations")
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len() && left.iter().zip(right).fold(0_u8, |diff, (a, b)| diff | (a ^ b)) == 0
}
