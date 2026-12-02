// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::client;
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use crate::enums::IntegrationCategoryEnum;
use crate::http::handlers::integrations::messenger::{Ability, authorize_integration};
use crate::http::{CurrentContext, FlashMessage};
use crate::models::Integration;
use crate::proprietary::dto::integration::{GiteaRepositoryConfig, GitlabRepositoryConfig};
use crate::proprietary::enums::IntegrationRepositoryProviderEnum;
use crate::proprietary::services::feature_flags;
use crate::support::crypt::SafeEncrypted;

#[laravel::query]
pub struct CallbackQuery {
    error: Option<String>,
    error_description: Option<String>,
    state: Option<String>,
    code: Option<String>,
}

pub async fn gitlab_authorize(
    context: CurrentContext,
    integration: Integration,
    request: Request,
) -> laravel::Result<Redirect> {
    redirect_to_provider(Provider::Gitlab, context, integration, &request).await
}

pub async fn gitlab_callback(
    context: CurrentContext,
    Query(query): Query<CallbackQuery>,
    request: Request,
) -> laravel::Result<Redirect> {
    callback(Provider::Gitlab, context, query, &request).await
}

pub async fn gitea_authorize(
    context: CurrentContext,
    integration: Integration,
    request: Request,
) -> laravel::Result<Redirect> {
    redirect_to_provider(Provider::Gitea, context, integration, &request).await
}

pub async fn gitea_callback(
    context: CurrentContext,
    Query(query): Query<CallbackQuery>,
    request: Request,
) -> laravel::Result<Redirect> {
    callback(Provider::Gitea, context, query, &request).await
}

#[derive(Clone, Copy)]
enum Provider {
    Gitlab,
    Gitea,
}

/// The OAuth application settings of a GitLab or Gitea integration.
struct OauthSettings {
    base_url: String,
    internal_url: Option<String>,
    client_id: String,
    client_secret: String,
    redirect_uri: Option<String>,
}

impl Provider {
    fn key(self) -> &'static str {
        match self {
            Self::Gitlab => "gitlab",
            Self::Gitea => "gitea",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Gitlab => "GitLab",
            Self::Gitea => "Gitea",
        }
    }

    fn repository_provider(self) -> IntegrationRepositoryProviderEnum {
        match self {
            Self::Gitlab => IntegrationRepositoryProviderEnum::Gitlab,
            Self::Gitea => IntegrationRepositoryProviderEnum::Gitea,
        }
    }

    fn authorize_path(self) -> &'static str {
        match self {
            Self::Gitlab => "/oauth/authorize",
            Self::Gitea => "/login/oauth/authorize",
        }
    }

    fn token_path(self) -> &'static str {
        match self {
            Self::Gitlab => "/oauth/token",
            Self::Gitea => "/login/oauth/access_token",
        }
    }

    fn state_key(self) -> String {
        format!("{}_oauth_state", self.key())
    }

    fn integration_key(self) -> String {
        format!("{}_oauth_integration_id", self.key())
    }

    fn settings(self, integration: &Integration) -> OauthSettings {
        let values = integration.config.as_deref().cloned();
        match self {
            Self::Gitlab => {
                let config = GitlabRepositoryConfig::from_array(values);
                OauthSettings {
                    base_url: config.base_url(),
                    internal_url: config.internal_url(),
                    client_id: config.application_id(),
                    client_secret: config.application_secret(),
                    redirect_uri: config.redirect_uri(),
                }
            }
            Self::Gitea => {
                let config = GiteaRepositoryConfig::from_array(values);
                OauthSettings {
                    base_url: config.base_url(),
                    internal_url: config.internal_url(),
                    client_id: config.client_id(),
                    client_secret: config.client_secret(),
                    redirect_uri: config.redirect_uri(),
                }
            }
        }
    }

    fn with_tokens(self, integration: &Integration, tokens: Map<String, Value>) -> Value {
        let values = integration.config.as_deref().cloned();
        match self {
            Self::Gitlab => GitlabRepositoryConfig::from_array(values)
                .with_oauth_tokens(tokens)
                .into_value(),
            Self::Gitea => GiteaRepositoryConfig::from_array(values)
                .with_oauth_tokens(tokens)
                .into_value(),
        }
    }

    fn redirect_uri(self, settings: &OauthSettings) -> String {
        settings.redirect_uri.clone().unwrap_or_else(|| {
            format!(
                "{}/integrations/{}/callback",
                laravel::config().app.url.trim_end_matches('/'),
                self.key()
            )
        })
    }
}

async fn redirect_to_provider(
    provider: Provider,
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
    request: &Request,
) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("vcs_enabled").await?;
    feature_flags::abort_if_stale(integration.stale)?;
    authorize_integration(&user, &workspace, &integration, Ability::Update).await?;
    laravel::abort_unless(integration.category == IntegrationCategoryEnum::Repository, 422)?;
    laravel::abort_unless(integration.provider == provider.repository_provider().value(), 422)?;

    let settings = provider.settings(&integration);
    let state = laravel::str::random(40);
    let session = request.session()?;
    session.put(&provider.state_key(), &state);
    session.put(&provider.integration_key(), &integration.id);

    let mut parameters = vec![
        ("client_id", settings.client_id.clone()),
        ("redirect_uri", provider.redirect_uri(&settings)),
        ("response_type", "code".to_owned()),
    ];
    if let Provider::Gitlab = provider {
        parameters.push(("scope", "read_api read_user read_repository".to_owned()));
    }
    parameters.push(("state", state));
    let query = parameters
        .iter()
        .map(|(key, value)| format!("{key}={}", urlencoding::encode(value)))
        .collect::<Vec<_>>()
        .join("&");

    Ok(Redirect::to(format!(
        "{}{}?{query}",
        settings.base_url.trim_end_matches('/'),
        provider.authorize_path()
    )))
}

async fn callback(
    provider: Provider,
    CurrentContext { user, workspace, .. }: CurrentContext,
    query: CallbackQuery,
    request: &Request,
) -> laravel::Result<Redirect> {
    if query.error.as_deref().is_some_and(|error| !error.is_empty()) {
        let message = query
            .error_description
            .filter(|description| !description.is_empty())
            .unwrap_or_else(|| format!("{} authorization was cancelled.", provider.label()));
        return Ok(integrations_page().with_error(message));
    }

    let session = request.session()?;
    let expected_state: Option<String> = session.pull(&provider.state_key());
    let integration_id: Option<String> = session.pull(&provider.integration_key());
    let (Some(expected_state), Some(integration_id)) = (
        expected_state.filter(|state| !state.is_empty()),
        integration_id.filter(|id| !id.is_empty()),
    ) else {
        return Ok(integrations_page().with_error(format!("{} returned an invalid OAuth state.", provider.label())));
    };
    if query.state.as_deref() != Some(expected_state.as_str()) {
        return Ok(integrations_page().with_error(format!("{} returned an invalid OAuth state.", provider.label())));
    }

    let mut integration = Integration::query()
        .filter(Integration::workspace_id.eq(&workspace.id))
        .filter(Integration::id.eq(&integration_id))
        .first()
        .await?
        .or_abort(404)?;
    feature_flags::abort_if_disabled("vcs_enabled").await?;
    feature_flags::abort_if_stale(integration.stale)?;
    authorize_integration(&user, &workspace, &integration, Ability::Update).await?;

    let settings = provider.settings(&integration);
    let token_base_url = settings
        .internal_url
        .clone()
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| settings.base_url.clone());
    let response = client::post(format!(
        "{}{}",
        token_base_url.trim_end_matches('/'),
        provider.token_path()
    ))
    .form(json!({
        "client_id": settings.client_id,
        "client_secret": settings.client_secret,
        "code": query.code,
        "grant_type": "authorization_code",
        "redirect_uri": provider.redirect_uri(&settings),
    }))
    .await?;
    if !response.successful() {
        return Ok(integrations_page().with_error(format!(
            "Failed to connect {}: the server returned HTTP {}.",
            provider.label(),
            response.status().as_u16()
        )));
    }

    let data: Value = response.json().unwrap_or(Value::Null);
    let expires_at = match data.get("expires_in") {
        Some(Value::Number(seconds)) => seconds.as_i64(),
        Some(Value::String(seconds)) => Some(seconds.trim().parse::<i64>().unwrap_or_default()),
        _ => None,
    }
    .map(|seconds| iso8601(laravel::now().timestamp().as_second() + seconds));
    let mut tokens = Map::new();
    tokens.insert(
        "access_token".to_owned(),
        data.get("access_token").cloned().unwrap_or(Value::Null),
    );
    tokens.insert(
        "refresh_token".to_owned(),
        data.get("refresh_token").cloned().unwrap_or(Value::Null),
    );
    tokens.insert(
        "token_type".to_owned(),
        data.get("token_type")
            .filter(|value| !value.is_null())
            .cloned()
            .unwrap_or_else(|| json!("Bearer")),
    );
    tokens.insert("expires_at".to_owned(), json!(expires_at));

    let config = provider.with_tokens(&integration, tokens);
    integration.update().config(SafeEncrypted::new(config)?).await?;

    Ok(integrations_page().with_success(format!("{} connected successfully.", provider.label())))
}

fn iso8601(epoch_seconds: i64) -> String {
    laravel::time::Timestamp::from_second(epoch_seconds)
        .map(|timestamp| timestamp.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string())
        .unwrap_or_default()
}

fn integrations_page() -> Redirect {
    Redirect::to("/integrations")
}
