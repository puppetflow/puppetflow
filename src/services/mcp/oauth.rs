use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::cache::{self, LockTimeout};
use laravel::http::client::PendingRequest;
use laravel::http::client::reqwest::Url;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::models::McpCredential;
use crate::services::mcp::credential;
use crate::services::mcp::passport::build_query;
use crate::services::mcp::target_guard;

const CALLBACK_PATH: &str = "/mcp-credentials/oauth/callback";

/// Discovers the server's authorization metadata, registers a client when needed, remembers the
/// PKCE verifier for ten minutes, and returns the URL to send the user to.
pub async fn begin(credential: &McpCredential, endpoint: &str, dynamic_registration: bool) -> laravel::Result<String> {
    let metadata = discover(endpoint).await?;
    let config = credential::config(credential).await?;
    let redirect_uri = callback_url();
    let mut client_id = string(config.get("client_id"));
    let mut client_secret = string(config.get("client_secret"));
    let mut token_auth_method = string(config.get("token_endpoint_auth_method"));

    if client_id.is_none() && dynamic_registration {
        let registration_endpoint = required_url(&metadata, "registration_endpoint").await?;
        let registration = request(&registration_endpoint)
            .await?
            .post(&registration_endpoint)
            .json(json!({
                "client_name": "Puppetflow",
                "redirect_uris": [redirect_uri],
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
                "token_endpoint_auth_method": "none",
            }))
            .await?;
        if registration.failed() {
            return Err(oauth_error(
                "The MCP authorization server rejected dynamic client registration.",
            ));
        }
        let registered = registration.json::<Value>().unwrap_or(Value::Null);
        client_id = string(registered.get("client_id"));
        client_secret = string(registered.get("client_secret"));
        token_auth_method = Some(string(registered.get("token_endpoint_auth_method")).unwrap_or_else(|| "none".into()));
    }

    let Some(client_id) = client_id else {
        return Err(oauth_error("An OAuth client ID is required."));
    };
    if client_secret.is_none() {
        token_auth_method = Some("none".into());
    } else if !matches!(
        token_auth_method.as_deref(),
        Some("client_secret_basic" | "client_secret_post")
    ) {
        token_auth_method = None;
    }
    let token_auth_method = match token_auth_method {
        Some(method) => method,
        None => token_endpoint_auth_method(&metadata, client_secret.as_deref())?,
    };

    let state = laravel::str::random(64);
    let verifier = laravel::str::random(96);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let scopes = requested_scopes(
        config.get("scopes").unwrap_or(&Value::Null),
        metadata.get("scopes_supported").unwrap_or(&json!([])),
    );
    let authorization_endpoint = required_url(&metadata, "authorization_endpoint").await?;
    let token_endpoint = required_url(&metadata, "token_endpoint").await?;

    let mut updated = config.clone();
    for (key, value) in [
        ("client_id", json!(client_id)),
        ("client_secret", json!(client_secret)),
        ("authorization_endpoint", json!(authorization_endpoint)),
        ("token_endpoint", json!(token_endpoint)),
        ("token_endpoint_auth_method", json!(token_auth_method)),
        ("resource", json!(endpoint)),
        ("scopes", json!(scopes)),
    ] {
        updated.insert(key.into(), value);
    }
    save_config(credential, updated).await?;
    cache::put(
        &format!("mcp-oauth-state:{state}"),
        json!({ "credential_id": credential.id, "verifier": verifier }),
        10.minutes(),
    )
    .await?;

    let query = build_query(
        &[
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("scope", scopes.as_str()),
            ("state", state.as_str()),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("resource", endpoint),
        ]
        .map(|(key, value)| (key, (!value.is_empty()).then_some(value))),
    );

    Ok(format!("{authorization_endpoint}?{query}"))
}

/// The credential an OAuth callback's state belongs to, or a 404 when the credential is gone.
pub async fn pending_credential(state: &str) -> laravel::Result<McpCredential> {
    let pending = pending_state(cache::get(&format!("mcp-oauth-state:{state}")).await?)?;

    McpCredential::find(pending.0).await?.or_abort(404)
}

/// Exchanges the authorization code with the PKCE verifier and stores the tokens on the credential.
pub async fn complete(state: &str, code: &str, expected_credential_id: &str) -> laravel::Result<McpCredential> {
    let cache_key = format!("mcp-oauth-state:{state}");
    let (credential_id, verifier) = pending_state(cache::get(&cache_key).await?)?;
    if !constant_time_eq(expected_credential_id, &credential_id) {
        return Err(oauth_error("The MCP OAuth state does not match this credential."));
    }

    let credential = McpCredential::find(credential_id).await?.or_abort(404)?;
    let config = credential::config(&credential).await?;
    let token_endpoint = required_url(&config, "token_endpoint").await?;
    let callback = callback_url();
    let payload = filled([
        ("grant_type", Some(json!("authorization_code"))),
        ("code", Some(json!(code))),
        ("redirect_uri", Some(json!(callback))),
        ("client_id", config.get("client_id").cloned()),
        ("client_secret", config.get("client_secret").cloned()),
        ("code_verifier", Some(json!(verifier))),
        ("resource", config.get("resource").cloned()),
    ]);
    let response = token_request(&token_endpoint, &config, payload).await?;
    if response.failed() {
        return Err(oauth_error("The MCP OAuth token exchange failed."));
    }

    let tokens = response.json::<Value>().unwrap_or(Value::Null);
    save_config(&credential, merge_tokens(&config, &tokens, false)?).await?;
    cache::forget(&cache_key).await?;

    McpCredential::find(credential.id.clone()).await?.or_abort(404)
}

/// Forgets a pending authorization after checking it belongs to the credential.
pub async fn cancel(state: &str, expected_credential_id: &str) -> laravel::Result<()> {
    let cache_key = format!("mcp-oauth-state:{state}");
    let (credential_id, _) = pending_state(cache::get(&cache_key).await?)?;
    if !constant_time_eq(expected_credential_id, &credential_id) {
        return Err(oauth_error("The MCP OAuth state does not match this credential."));
    }

    cache::forget(&cache_key).await?;

    Ok(())
}

/// A usable access token, refreshing it under a lock when it expires within two minutes or when
/// `force_refresh` asks for a new one.
pub async fn access_token(credential: &McpCredential, force_refresh: bool) -> laravel::Result<String> {
    let config = credential::config(credential).await?;
    let access_token = string(config.get("access_token"));
    let expires_at = numeric(config.get("expires_at"));
    if !force_refresh
        && let Some(token) = &access_token
        && expires_at.is_none_or(|expires_at| expires_at > now() + 120)
    {
        return Ok(token.clone());
    }

    let credential_id = credential.id.clone();
    let result = cache::lock(&format!("mcp-oauth-refresh:{credential_id}"), 45.seconds())?
        .block(35.seconds())
        .get(async || {
            let credential = McpCredential::find(credential_id.clone()).await?.or_abort(404)?;
            let current = credential::config(&credential).await?;
            let current_token = string(current.get("access_token"));
            let current_expiry = numeric(current.get("expires_at"));
            let token_state_changed = current_token != access_token
                || string(current.get("refresh_token")) != string(config.get("refresh_token"))
                || current_expiry != expires_at;
            if let Some(token) = current_token
                && (token_state_changed || (!force_refresh && current_expiry.is_none_or(|expiry| expiry > now() + 120)))
            {
                return Ok(token);
            }

            refresh_access_token(&credential, &current).await
        })
        .await;

    match result {
        Ok(token) => Ok(token),
        Err(error) if error.is::<LockTimeout>() => Err(InvalidInput::new()
            .with("credential", "The MCP OAuth credential refresh is busy. Try again.")
            .into()),
        Err(error) => Err(error),
    }
}

async fn refresh_access_token(credential: &McpCredential, config: &Map<String, Value>) -> laravel::Result<String> {
    let Some(refresh_token) = string(config.get("refresh_token")) else {
        return Err(credential_error("The MCP OAuth credential must be authorized again."));
    };
    let token_endpoint = required_url(config, "token_endpoint").await?;
    let payload = filled([
        ("grant_type", Some(json!("refresh_token"))),
        ("refresh_token", Some(json!(refresh_token))),
        ("client_id", config.get("client_id").cloned()),
        ("client_secret", config.get("client_secret").cloned()),
        ("scope", config.get("scopes").cloned()),
        ("resource", config.get("resource").cloned()),
    ]);
    let response = token_request(&token_endpoint, config, payload).await?;
    if response.failed() {
        return Err(credential_error("The MCP OAuth token refresh failed."));
    }

    let tokens = response.json::<Value>().unwrap_or(Value::Null);
    let merged = merge_tokens(config, &tokens, true)?;
    save_config(credential, merged.clone()).await?;

    string(merged.get("access_token")).ok_or_else(|| credential_error("The MCP OAuth server returned no access token."))
}

async fn discover(endpoint: &str) -> laravel::Result<Map<String, Value>> {
    let parsed = Url::parse(endpoint)
        .ok()
        .filter(|url| url.host_str().is_some())
        .ok_or_else(|| InvalidInput::new().with("endpoint", "The MCP endpoint is invalid."))?;
    let origin = origin(&parsed);
    let resource_url = format!(
        "{origin}/.well-known/oauth-protected-resource{}",
        path_of(endpoint, &parsed)
    );
    let resource_response = request(&resource_url).await?.get(&resource_url).await?;
    let resource = match resource_response.json::<Value>() {
        Ok(Value::Object(resource)) if resource_response.successful() => resource,
        _ => Map::new(),
    };
    let issuer = resource
        .get("authorization_servers")
        .and_then(Value::as_array)
        .and_then(|servers| string(servers.first()))
        .unwrap_or_else(|| origin.clone());
    let metadata_url = authorization_server_metadata_url(&issuer)?;
    let metadata_response = request(&metadata_url).await?.get(&metadata_url).await?;
    let mut metadata = match metadata_response.json::<Value>() {
        Ok(Value::Object(metadata)) if !metadata_response.failed() => metadata,
        _ => return Err(oauth_error("Unable to discover the MCP OAuth authorization server.")),
    };
    metadata.extend(resource);

    Ok(metadata)
}

fn authorization_server_metadata_url(issuer: &str) -> laravel::Result<String> {
    let parsed = Url::parse(issuer)
        .ok()
        .filter(|url| url.host_str().is_some())
        .ok_or_else(|| oauth_error("The MCP OAuth authorization server issuer is invalid."))?;
    let path = path_of(issuer, &parsed);
    let path = path.trim_matches('/');

    Ok(format!(
        "{}/.well-known/oauth-authorization-server{}",
        origin(&parsed),
        if path.is_empty() {
            String::new()
        } else {
            format!("/{path}")
        }
    ))
}

async fn request(url: &str) -> laravel::Result<PendingRequest> {
    Ok(target_guard::request(url).await?.accept_json().timeout(30.seconds()))
}

async fn token_request(
    endpoint: &str,
    config: &Map<String, Value>,
    mut payload: Map<String, Value>,
) -> laravel::Result<laravel::http::client::Response> {
    let request = request(endpoint).await?.post(endpoint);
    if config.get("token_endpoint_auth_method").and_then(Value::as_str) != Some("client_secret_basic") {
        return Ok(request.form(form_pairs(&payload)).await?);
    }

    let (Some(client_id), Some(client_secret)) = (string(config.get("client_id")), string(config.get("client_secret")))
    else {
        return Err(oauth_error("MCP OAuth client credentials are incomplete."));
    };
    payload.remove("client_id");
    payload.remove("client_secret");

    Ok(request
        .basic_auth(client_id, client_secret)
        .form(form_pairs(&payload))
        .await?)
}

fn token_endpoint_auth_method(metadata: &Map<String, Value>, client_secret: Option<&str>) -> laravel::Result<String> {
    if client_secret.is_none() {
        return Ok("none".into());
    }

    let supported = metadata
        .get("token_endpoint_auth_methods_supported")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if supported.is_empty() || supported.contains(&json!("client_secret_basic")) {
        return Ok("client_secret_basic".into());
    }
    if supported.contains(&json!("client_secret_post")) {
        return Ok("client_secret_post".into());
    }

    Err(oauth_error(
        "The MCP OAuth server does not support client secret authentication.",
    ))
}

fn merge_tokens(
    config: &Map<String, Value>,
    tokens: &Value,
    preserve_refresh_token: bool,
) -> laravel::Result<Map<String, Value>> {
    let Some(access_token) = tokens.get("access_token").filter(|token| token.is_string()) else {
        return Err(oauth_error("The MCP OAuth server returned an invalid token response."));
    };

    let refresh_token = match tokens.get("refresh_token") {
        Some(token) if !token.is_null() => token.clone(),
        _ if preserve_refresh_token => config.get("refresh_token").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    };
    let present = |key: &str| tokens.get(key).filter(|value| !value.is_null()).cloned();
    let mut merged = config.clone();
    merged.insert("access_token".into(), access_token.clone());
    merged.insert("refresh_token".into(), refresh_token);
    merged.insert(
        "token_type".into(),
        present("token_type").unwrap_or_else(|| json!("Bearer")),
    );
    merged.insert(
        "expires_at".into(),
        numeric(tokens.get("expires_in")).map_or(Value::Null, |expires_in| json!(now() + expires_in)),
    );
    merged.insert(
        "scopes".into(),
        present("scope")
            .or_else(|| config.get("scopes").filter(|value| !value.is_null()).cloned())
            .unwrap_or_else(|| json!("")),
    );

    Ok(merged)
}

async fn required_url(values: &Map<String, Value>, key: &str) -> laravel::Result<String> {
    let Some(value) = string(values.get(key)).filter(|value| is_valid_url(value)) else {
        return Err(oauth_error(format!("MCP OAuth metadata is missing {key}.")));
    };
    let _ = target_guard::request(&value).await?;

    Ok(value)
}

fn requested_scopes(configured: &Value, supported: &Value) -> String {
    let supported = split_scopes(supported);
    let configured = split_scopes(configured);
    if supported.is_empty() {
        return configured.join(" ");
    }
    if configured.is_empty() {
        return supported.join(" ");
    }

    configured
        .into_iter()
        .filter(|scope| supported.contains(scope))
        .collect::<Vec<_>>()
        .join(" ")
}

fn split_scopes(value: &Value) -> Vec<String> {
    let joined = match value {
        Value::Array(items) => items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
        Value::String(value) => value.trim().to_owned(),
        _ => String::new(),
    };

    joined.split_whitespace().map(str::to_owned).collect()
}

fn pending_state(pending: Option<Value>) -> laravel::Result<(String, String)> {
    let pending = pending.unwrap_or(Value::Null);
    match (
        pending.get("credential_id").and_then(Value::as_str),
        pending.get("verifier").and_then(Value::as_str),
    ) {
        (Some(credential_id), Some(verifier)) => Ok((credential_id.to_owned(), verifier.to_owned())),
        _ => Err(oauth_error("The MCP OAuth state is invalid or expired.")),
    }
}

async fn save_config(credential: &McpCredential, config: Map<String, Value>) -> laravel::Result<()> {
    credential::store_config(credential, config).await
}

fn filled<const N: usize>(pairs: [(&str, Option<Value>); N]) -> Map<String, Value> {
    pairs
        .into_iter()
        .filter_map(|(key, value)| {
            let value = value?;
            (!value.is_null() && value != json!("")).then(|| (key.to_owned(), value))
        })
        .collect()
}

fn form_pairs(payload: &Map<String, Value>) -> Vec<(String, String)> {
    payload
        .iter()
        .map(|(key, value)| {
            let value = match value {
                Value::String(value) => value.clone(),
                Value::Bool(true) => "1".into(),
                Value::Bool(false) => String::new(),
                other => other.to_string(),
            };
            (key.clone(), value)
        })
        .collect()
}

fn origin(url: &Url) -> String {
    format!(
        "{}://{}{}",
        url.scheme(),
        url.host_str().unwrap_or_default(),
        url.port().map(|port| format!(":{port}")).unwrap_or_default()
    )
}

/// The URL's path as written, without the `/` a parser adds to a bare origin.
fn path_of(raw: &str, url: &Url) -> String {
    let after_scheme = raw.split_once("://").map_or(raw, |(_, rest)| rest);
    if !after_scheme.contains('/') {
        return String::new();
    }

    url.path().to_owned()
}

/// Whether PHP's `FILTER_VALIDATE_URL` would accept the value: a scheme and, for web URLs, a host.
pub fn is_valid_url(value: &str) -> bool {
    value.is_ascii()
        && !value.contains(char::is_whitespace)
        && Url::parse(value).is_ok_and(|url| !matches!(url.scheme(), "http" | "https") || url.host_str().is_some())
}

fn callback_url() -> String {
    laravel::url::to(CALLBACK_PATH)
}

fn string(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn numeric(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(number) => number.as_i64().or_else(|| number.as_f64().map(|value| value as i64)),
        Value::String(value) => {
            let value = value.trim();
            value
                .parse::<i64>()
                .ok()
                .or_else(|| value.parse::<f64>().ok().map(|value| value as i64))
        }
        _ => None,
    }
}

fn now() -> i64 {
    laravel::now().timestamp().as_second()
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    left.len() == right.len() && left.bytes().zip(right.bytes()).fold(0, |acc, (a, b)| acc | (a ^ b)) == 0
}

fn oauth_error(message: impl Into<String>) -> laravel::Error {
    InvalidInput::new().with("oauth", message).into()
}

fn credential_error(message: impl Into<String>) -> laravel::Error {
    InvalidInput::new().with("credential", message).into()
}
