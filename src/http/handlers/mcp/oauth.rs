use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use laravel::auth::Auth;
use laravel::cookie::Cookie;
use laravel::http::client::reqwest::Url;
use laravel::http::{Method, Response, StatusCode};
use laravel::inertia::{self, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::Sha256;

use crate::config::app::AppSettings;
use crate::models::{McpOauthClient, McpOauthWorkspaceGrant, User, Workspace, WorkspaceMcpSetting};
use crate::proprietary::services::feature_flags;
use crate::services::auth::{safe_mode, session as auth_session};
use crate::services::branding;
use crate::services::mcp::passport::{
    self, AuthorizationQuery, AuthorizationRequest, Client, OAuthError, TokenRequest,
};
use crate::services::mcp::{broker, oauth_client};

const AUTH_TOKEN: &str = "authToken";
const AUTH_REQUEST: &str = "authRequest";
const PROMPTED_FOR_LOGIN: &str = "promptedForLogin";

#[derive(Deserialize)]
pub struct WorkspaceParams {
    workspace: String,
}

pub async fn protected_resource(request: Request) -> laravel::Result<Response> {
    protected_resource_for(None, &request).await
}

pub async fn workspace_protected_resource(
    Params(params): Params<WorkspaceParams>,
    request: Request,
) -> laravel::Result<Response> {
    protected_resource_for(Some(&params.workspace), &request).await
}

pub async fn authorization_server(request: Request) -> laravel::Result<Response> {
    authorization_server_for(None, &request).await
}

pub async fn workspace_authorization_server(
    Params(params): Params<WorkspaceParams>,
    request: Request,
) -> laravel::Result<Response> {
    authorization_server_for(Some(&params.workspace), &request).await
}

pub async fn register(request: Request) -> laravel::Result<Response> {
    register_for(None, &request).await
}

pub async fn workspace_register(
    Params(params): Params<WorkspaceParams>,
    request: Request,
) -> laravel::Result<Response> {
    register_for(Some(&params.workspace), &request).await
}

async fn protected_resource_for(workspace: Option<&str>, request: &Request) -> laravel::Result<Response> {
    enabled_workspace(workspace).await?;
    let origin = request.origin();

    Ok(Json(json!({
        "resource": resource_url(&origin, workspace),
        "authorization_servers": [issuer_url(&origin, workspace)],
        "bearer_methods_supported": ["header"],
        "scopes_supported": ["mcp"],
        "resource_name": format!("{} MCP", branding::current().await?.name),
    }))
    .into_response())
}

async fn authorization_server_for(workspace: Option<&str>, request: &Request) -> laravel::Result<Response> {
    enabled_workspace(workspace).await?;
    let origin = request.origin();
    let registration = match workspace {
        Some(workspace) => format!("{origin}/oauth/register/{}", urlencoding::encode(workspace)),
        None => format!("{origin}/oauth/register"),
    };

    Ok(Json(json!({
        "issuer": issuer_url(&origin, workspace),
        "authorization_endpoint": format!("{origin}/oauth/authorize"),
        "token_endpoint": format!("{origin}/oauth/token"),
        "registration_endpoint": registration,
        "scopes_supported": ["mcp"],
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none"],
        "code_challenge_methods_supported": ["S256"],
    }))
    .into_response())
}

async fn register_for(workspace: Option<&str>, request: &Request) -> laravel::Result<Response> {
    let workspace = enabled_workspace(workspace).await?;
    let payload = match request.json::<Value>() {
        Ok(Value::Object(payload)) => payload,
        _ => Map::new(),
    };
    let redirect_uris = redirect_uris(payload.get("redirect_uris"));

    if payload
        .get("token_endpoint_auth_method")
        .is_some_and(|method| !method.is_null() && method != "none")
    {
        return Ok(invalid_metadata(
            "Only public clients using token_endpoint_auth_method \"none\" are supported.",
        ));
    }
    if !contains_only(
        payload.get("grant_types"),
        &json!(["authorization_code", "refresh_token"]),
        &["authorization_code", "refresh_token"],
    ) {
        return Ok(invalid_metadata(
            "Only authorization_code and refresh_token grants are supported.",
        ));
    }
    if !contains_only(payload.get("response_types"), &json!(["code"]), &["code"]) {
        return Ok(invalid_metadata("Only the code response type is supported."));
    }
    let scope = payload.get("scope").and_then(Value::as_str).unwrap_or("mcp").trim();
    if scope != "mcp" {
        return Ok(invalid_metadata("Only the mcp scope is supported."));
    }
    if redirect_uris.is_empty() {
        return Ok(invalid_metadata("At least one valid redirect_uri is required."));
    }

    let name = payload
        .get("client_name")
        .and_then(Value::as_str)
        .unwrap_or("MCP client")
        .trim();
    let name: String = if name.is_empty() { "MCP client" } else { name }
        .chars()
        .take(255)
        .collect();

    let (client, _) = oauth_client::create(workspace.as_ref(), &name, &redirect_uris, None, true).await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "client_id": client.id.to_string(),
            "client_name": name,
            "redirect_uris": redirect_uris,
            "token_endpoint_auth_method": "none",
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "scope": "mcp",
            "client_id_issued_at": laravel::now().timestamp().as_second(),
        })),
    )
        .into_response())
}

/// `GET /oauth/authorize`: validates the client's request, then approves it directly when the user
/// already granted the scopes, or shows the consent screen.
pub async fn authorize(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let query: AuthorizationQuery = request.query().await?;
    let authorization = request.header("authorization").map(str::to_owned);
    let (authorization_request, client) =
        match passport::validate_authorization_request(&query, authorization.as_deref()).await? {
            Ok(validated) => validated,
            Err(error) => return Ok(error.into_response()),
        };

    let mut prompt: Vec<String> = query
        .prompt
        .as_deref()
        .unwrap_or_default()
        .split(' ')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect();
    if prompt.iter().any(|value| value == "none") {
        prompt = vec!["none".to_owned()];
    }
    let prompts = |value: &str| prompt.iter().any(|prompted| prompted == value);
    let session = request.session()?.clone();

    let Some(user) = auth.user().await? else {
        if prompts("none") {
            return Ok(OAuthError::login_required(&authorization_request, &client).into_response());
        }
        session.put(PROMPTED_FOR_LOGIN, true);
        return prompt_for_login(&auth, &request).await;
    };

    if prompts("login") && !session.get::<bool>(PROMPTED_FOR_LOGIN).unwrap_or(false) {
        auth.logout().await?;
        session.put(PROMPTED_FOR_LOGIN, true);
        return prompt_for_login(&auth, &request).await;
    }
    session.forget(PROMPTED_FOR_LOGIN);

    if !prompts("consent") && passport::has_granted_scopes(&user.id, &client, &authorization_request.scopes).await? {
        return passport::complete_authorization_request(&authorization_request, &client, &user.id).await;
    }
    if prompts("none") {
        return Ok(OAuthError::consent_required(&authorization_request, &client).into_response());
    }

    let auth_token = laravel::str::random(16);
    session.put(AUTH_TOKEN, auth_token.clone());
    session.put(AUTH_REQUEST, serde_json::to_value(&authorization_request)?);

    consent(&client, &user, &authorization_request, &auth_token).await
}

#[laravel::input]
#[validate(authenticated)]
pub struct AuthorizationDecision {
    auth_token: Option<String>,
}

/// `POST /oauth/authorize`: the user approved the consent screen.
pub async fn approve_authorization(
    Authenticated(user): Authenticated<User>,
    session: Session,
    Valid(input): Valid<AuthorizationDecision>,
) -> laravel::Result<Response> {
    let authorization_request = auth_request_from_session(&session, input.auth_token.as_deref())?;
    let client = passport::find_client(&authorization_request.client_id)
        .await?
        .or_abort(404)?;

    passport::complete_authorization_request(&authorization_request, &client, &user.id).await
}

/// `DELETE /oauth/authorize`: the user cancelled the consent screen.
pub async fn deny_authorization(
    session: Session,
    Valid(input): Valid<AuthorizationDecision>,
) -> laravel::Result<Response> {
    let authorization_request = auth_request_from_session(&session, input.auth_token.as_deref())?;
    let client = passport::find_client(&authorization_request.client_id)
        .await?
        .or_abort(404)?;

    Ok(OAuthError::access_denied(&authorization_request, &client).into_response())
}

/// `POST /oauth/token`: the authorization code and refresh token grants.
pub async fn token(request: Request) -> laravel::Result<Response> {
    let input: TokenRequest = request.parse().unwrap_or_default();
    let authorization = request.header("authorization").map(str::to_owned);

    passport::issue_token(input, authorization.as_deref()).await
}

/// `POST /oauth/token/refresh`: Passport's transient `laravel_token` cookie, an HS256 JWT of the
/// user and the session's CSRF token, signed with the application key.
pub async fn refresh_transient_token(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let user = auth.user().await?.ok_or_else(|| laravel::abort(401))?;
    let config = laravel::config();
    let lifetime = std::time::Duration::try_from(config.session.lifetime).unwrap_or_default();
    let expires = laravel::now().timestamp().as_second() + i64::try_from(lifetime.as_secs()).unwrap_or(i64::MAX);
    let header = json!({ "typ": "JWT", "alg": "HS256" });
    let claims = json!({ "sub": user.id, "csrf": request.session()?.token(), "exp": expires });
    let signing_input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header)?),
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims)?)
    );
    let mut mac = Hmac::<Sha256>::new_from_slice(request.encrypter()?.key()).expect("HMAC accepts keys of any length");
    mac.update(signing_input.as_bytes());
    let jwt = format!(
        "{signing_input}.{}",
        URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
    );

    Ok(Response::new("Refreshed.")
        .with_header("content-type", "text/html; charset=utf-8")
        .with_cookie(
            Cookie::new("laravel_token", jwt)
                .max_age(config.session.lifetime)
                .expires(laravel::time::Timestamp::from_second(expires)?),
        ))
}

#[laravel::input]
#[validate(authenticated)]
pub struct ApproveWorkspace {
    #[validate(required, max_length(32))]
    workspace_id: String,
    #[validate(required)]
    auth_token: String,
}

/// Approves an instance-level authorization with the workspace the user picked.
pub async fn approve(
    Authenticated(user): Authenticated<User>,
    session: Session,
    Valid(input): Valid<ApproveWorkspace>,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;

    let Some(workspace) = broker::eligible_workspace(&user, &input.workspace_id).await? else {
        return Err(InvalidInput::new()
            .with("workspace_id", "This workspace is not available for MCP access.")
            .into());
    };

    let authorization_request = auth_request_from_session(&session, Some(&input.auth_token))?;
    let client = passport::find_client(&authorization_request.client_id).await?;
    let instance_client = match &client {
        Some(client) => {
            McpOauthClient::query()
                .filter(McpOauthClient::oauth_client_id.eq(client.id))
                .filter(McpOauthClient::workspace_id.is_null())
                .filter(McpOauthClient::revoked_at.is_null())
                .exists()
                .await?
        }
        None => false,
    };
    laravel::abort_unless(instance_client, 403)?;
    let client = client.or_abort(403)?;

    McpOauthWorkspaceGrant::update_or_create(
        McpOauthWorkspaceGrant::user_id.eq(&user.id) & McpOauthWorkspaceGrant::oauth_client_id.eq(client.id),
        create!(McpOauthWorkspaceGrant {
            workspace_id: &workspace.id,
            ..
        }),
    )
    .await?;

    let response = passport::complete_authorization_request(&authorization_request, &client, &user.id).await?;
    match response
        .headers()
        .get("location")
        .and_then(|location| location.to_str().ok())
    {
        Some(location) => Ok(inertia::location(location.to_owned()).into_response()),
        None => Ok(response),
    }
}

/// The consent screen: a confirmation page for workspace-bound clients, the workspace picker for
/// instance-level clients.
async fn consent(
    client: &Client,
    user: &User,
    authorization_request: &AuthorizationRequest,
    auth_token: &str,
) -> laravel::Result<Response> {
    let mcp_client = McpOauthClient::first_where(McpOauthClient::oauth_client_id.eq(client.id)).await?;

    if mcp_client
        .as_ref()
        .is_some_and(|mcp_client| mcp_client.workspace_id.is_none())
    {
        return Ok(inertia::render(
            "Auth/McpBrokerAuthorize/McpBrokerAuthorize",
            props! {
                workspaces => broker::eligible_workspaces(user).await?,
                parameters => json!({ "auth_token": auth_token }),
                clientName => client.name.clone(),
                userEmail => user.email.clone(),
                submitUrl => laravel::url::to("/oauth/authorize/workspace"),
            },
        )
        .into_response());
    }

    let workspace_name = match mcp_client.and_then(|mcp_client| mcp_client.workspace_id) {
        Some(workspace_id) => Workspace::find(workspace_id).await?.map(|workspace| workspace.name),
        None => None,
    };
    let redirect_hosts: Vec<String> = client
        .redirect_uris()
        .into_iter()
        .map(|uri| {
            Url::parse(&uri)
                .ok()
                .and_then(|url| url.host_str().map(str::to_owned))
                .unwrap_or(uri)
        })
        .collect();
    let scopes: Vec<&str> = authorization_request
        .scopes
        .iter()
        .filter_map(|scope| {
            passport::SCOPES
                .iter()
                .find(|(id, _)| id == scope)
                .map(|(_, description)| *description)
        })
        .collect();
    let locale = laravel::config().section::<AppSettings>().locale.replace('_', "-");

    Ok(view(
        "oauth.authorize",
        data! {
            locale,
            brand => branding::current().await?,
            client_name => client.name.clone(),
            workspace_name => workspace_name.unwrap_or_else(|| "Puppetflow workspace".to_owned()),
            redirect_hosts,
            scopes,
            auth_token,
            authorize_url => laravel::url::to("/oauth/authorize"),
            user_email => user.email.clone(),
        },
    )
    .into_response())
}

fn auth_request_from_session(session: &Session, auth_token: Option<&str>) -> laravel::Result<AuthorizationRequest> {
    let filled = auth_token.filter(|token| !token.trim().is_empty());
    let stored = filled.and_then(|_| session.pull::<String>(AUTH_TOKEN));
    if filled.is_none() || stored.as_deref() != filled {
        session.forget(AUTH_TOKEN);
        session.forget(AUTH_REQUEST);
        return Err(laravel::abort_with(
            403,
            "The provided auth token for the request is different from the session auth token.",
        ));
    }

    session
        .pull::<AuthorizationRequest>(AUTH_REQUEST)
        .ok_or_else(|| laravel::Error::msg("Authorization request was not present in the session."))
}

/// Sends a guest to the login page, then back to the authorization request.
async fn prompt_for_login(auth: &Auth<User>, request: &Request) -> laravel::Result<Response> {
    if request.expects_json() {
        return Ok((StatusCode::UNAUTHORIZED, Json(json!({ "message": "Unauthenticated." }))).into_response());
    }

    let session = request.session()?.clone();
    if safe_mode::authenticate(auth, &session).await?.is_some() {
        let intended = session
            .pull::<String>(auth_session::INTENDED)
            .unwrap_or_else(|| crate::support::php_input::full_url(&request.full_url()));
        return Ok(Redirect::to(intended).into_response());
    }
    let intended = if *request.method() == Method::GET && request.current_route().is_some() {
        Some(crate::support::php_input::full_url(&request.full_url()))
    } else {
        session.previous_url()
    };
    if let Some(intended) = intended {
        session.put(auth_session::INTENDED, intended);
    }

    Ok(Redirect::to(auth_session::login_url())
        .with_query([("redirect", crate::support::php_input::full_url(&request.full_url()))])
        .into_response())
}

async fn enabled_workspace(reference: Option<&str>) -> laravel::Result<Option<Workspace>> {
    laravel::abort_unless(feature_flags::enabled("mcp_enabled").await?, 404)?;
    let Some(reference) = reference else {
        return Ok(None);
    };

    let workspace = Workspace::query()
        .filter(Workspace::id.eq(reference) | Workspace::lookup_key.eq(reference))
        .first()
        .await?
        .ok_or_else(|| laravel::abort_with(404, "No query results for model [App\\Models\\Workspace]."))?;
    let setting = WorkspaceMcpSetting::first_where(WorkspaceMcpSetting::workspace_id.eq(&workspace.id)).await?;
    laravel::abort_unless(setting.is_some_and(|setting| !setting.stale && setting.enabled), 404)?;

    Ok(Some(workspace))
}

fn redirect_uris(value: Option<&Value>) -> Vec<String> {
    let items: Vec<&Value> = match value {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(Value::Object(items)) => items.values().collect(),
        _ => return Vec::new(),
    };
    if items.is_empty() || items.len() > 10 {
        return Vec::new();
    }

    let mut uris: Vec<String> = Vec::new();
    for item in items {
        let Some(uri) = item.as_str().filter(|uri| uri.len() <= 2048 && valid_redirect_uri(uri)) else {
            return Vec::new();
        };
        if !uris.iter().any(|existing| existing == uri) {
            uris.push(uri.to_owned());
        }
    }

    uris
}

fn valid_redirect_uri(uri: &str) -> bool {
    if uri.bytes().any(|byte| byte <= 0x20 || byte == 0x7f) {
        return false;
    }
    let Ok(parsed) = Url::parse(uri) else {
        return false;
    };
    let Some(host) = parsed.host_str().filter(|host| !host.is_empty()) else {
        return false;
    };
    if parsed.fragment().is_some() && !parsed.username().is_empty() && parsed.password().is_some() {
        return false;
    }

    let scheme = parsed.scheme().to_lowercase();
    let host = host.trim_matches(['[', ']']).to_lowercase();

    scheme == "https" || (scheme == "http" && matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1"))
}

fn contains_only(value: Option<&Value>, default: &Value, allowed: &[&str]) -> bool {
    let value = match value {
        None | Some(Value::Null) => default,
        Some(value) => value,
    };
    let items: Vec<&Value> = match value {
        Value::Array(items) => items.iter().collect(),
        Value::Object(items) => items.values().collect(),
        _ => return false,
    };

    !items.is_empty()
        && items
            .iter()
            .all(|item| item.as_str().is_some_and(|item| allowed.contains(&item)))
}

fn invalid_metadata(description: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({
            "error": "invalid_client_metadata",
            "error_description": description,
        })),
    )
        .into_response()
}

fn resource_url(origin: &str, workspace: Option<&str>) -> String {
    match workspace {
        Some(workspace) => format!(
            "{origin}/api/workspaces/{}/mcp-server/http",
            urlencoding::encode(workspace)
        ),
        None => format!("{origin}/mcp"),
    }
}

fn issuer_url(origin: &str, workspace: Option<&str>) -> String {
    match workspace {
        Some(workspace) => format!("{origin}/workspaces/{}", urlencoding::encode(workspace)),
        None => origin.to_owned(),
    }
}
