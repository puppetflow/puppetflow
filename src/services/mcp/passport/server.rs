use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use laravel::db::{self, col, values};
use laravel::http::{Response, StatusCode};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{crypto, token};

/// The scopes clients may request, with the description shown on the consent screen.
pub const SCOPES: [(&str, &str); 1] = [("mcp", "Use Puppetflow instance-level MCP tools.")];

const ACCESS_TOKEN_TTL_SECONDS: i64 = 8 * 3600;
const REFRESH_TOKEN_TTL_SECONDS: i64 = 30 * 86_400;
const AUTH_CODE_TTL_SECONDS: i64 = 600;
const AUTHORIZATION_CODE: &str = "authorization_code";
const REFRESH_TOKEN: &str = "refresh_token";

/// A row of `oauth_clients`.
#[derive(Debug, Clone, db::FromRow)]
pub struct Client {
    pub id: Uuid,
    pub name: String,
    pub secret: Option<String>,
    pub redirect_uris: String,
    pub grant_types: String,
    pub revoked: bool,
}

impl Client {
    pub fn redirect_uris(&self) -> Vec<String> {
        serde_json::from_str(&self.redirect_uris).unwrap_or_default()
    }

    fn has_grant_type(&self, grant_type: &str) -> bool {
        match serde_json::from_str::<Value>(&self.grant_types) {
            Ok(Value::Array(grant_types)) => grant_types.iter().any(|granted| granted.as_str() == Some(grant_type)),
            _ => true,
        }
    }

    fn is_confidential(&self) -> bool {
        self.secret.as_deref().is_some_and(|secret| !secret.is_empty())
    }

    fn sole_redirect_uri(&self) -> Option<String> {
        self.redirect_uris().into_iter().next()
    }
}

pub async fn find_client(id: &str) -> laravel::Result<Option<Client>> {
    let Ok(id) = Uuid::parse_str(id) else {
        return Ok(None);
    };

    db::table("oauth_clients").filter(col("id").eq(id)).first().await
}

async fn find_active_client(id: &str) -> laravel::Result<Option<Client>> {
    Ok(find_client(id).await?.filter(|client| !client.revoked))
}

/// Creates a public or confidential client allowed to use the authorization code and refresh token grants.
pub async fn create_authorization_code_client(
    name: &str,
    redirect_uris: &[String],
    confidential: bool,
    owner_id: Option<&str>,
) -> laravel::Result<(Client, Option<String>)> {
    let id = Uuid::new_v4();
    let secret = confidential.then(|| laravel::str::random(40));
    let hashed_secret = match &secret {
        Some(secret) => Some(laravel::hash::make(secret).await?.into_string()),
        None => None,
    };
    let now = laravel::now().timestamp();
    let redirect_uris = serde_json::to_string(redirect_uris)?;
    let grant_types = serde_json::to_string(&[AUTHORIZATION_CODE, REFRESH_TOKEN])?;

    db::table("oauth_clients")
        .insert(values! {
            id: id,
            owner_type: owner_id.map(|_| "App\\Models\\User"),
            owner_id: owner_id,
            name: name,
            secret: hashed_secret.clone(),
            provider: None::<String>,
            redirect_uris: redirect_uris.clone(),
            grant_types: grant_types.clone(),
            revoked: false,
            created_at: now,
            updated_at: now,
        })
        .await?;

    Ok((
        Client {
            id,
            name: name.to_owned(),
            secret: hashed_secret,
            redirect_uris,
            grant_types,
            revoked: false,
        },
        secret,
    ))
}

/// Revokes a client and every token issued to it.
pub async fn revoke_client(id: Uuid) -> laravel::Result<()> {
    db::table("oauth_clients")
        .filter(col("id").eq(id))
        .update(values! { revoked: true })
        .await?;
    db::table("oauth_access_tokens")
        .filter(col("client_id").eq(id))
        .update(values! { revoked: true })
        .await?;

    Ok(())
}

/// Revokes an access token and the refresh tokens issued with it.
pub async fn revoke_access_token(id: &str) -> laravel::Result<()> {
    db::table("oauth_access_tokens")
        .filter(col("id").eq(id))
        .update(values! { revoked: true })
        .await?;
    db::table("oauth_refresh_tokens")
        .filter(col("access_token_id").eq(id))
        .update(values! { revoked: true })
        .await?;

    Ok(())
}

pub async fn is_access_token_revoked(id: &str) -> laravel::Result<bool> {
    Ok(!db::table("oauth_access_tokens")
        .filter(col("id").eq(id) & col("revoked").eq(false))
        .exists()
        .await?)
}

/// An OAuth 2 error response, as JSON or as a redirect back to the client.
#[derive(Debug, Clone)]
pub struct OAuthError {
    status: StatusCode,
    error: &'static str,
    description: &'static str,
    hint: Option<String>,
    redirect_uri: Option<String>,
    state: Option<Option<String>>,
    www_authenticate: Option<&'static str>,
}

impl OAuthError {
    fn new(status: StatusCode, error: &'static str, description: &'static str, hint: Option<String>) -> Self {
        Self {
            status,
            error,
            description,
            hint,
            redirect_uri: None,
            state: None,
            www_authenticate: None,
        }
    }

    fn invalid_request(parameter: &str, hint: Option<&str>) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "The request is missing a required parameter, includes an invalid parameter value, includes a parameter more than once, or is otherwise malformed.",
            Some(hint.map_or_else(|| format!("Check the `{parameter}` parameter"), str::to_owned)),
        )
    }

    fn invalid_client(authorization: Option<&str>) -> Self {
        let mut error = Self::new(
            StatusCode::UNAUTHORIZED,
            "invalid_client",
            "Client authentication failed",
            None,
        );
        error.www_authenticate = authorization.map(|header| {
            if header.starts_with("Bearer") {
                "Bearer realm=\"OAuth\""
            } else {
                "Basic realm=\"OAuth\""
            }
        });
        error
    }

    fn invalid_scope(scope: &str, redirect_uri: Option<String>) -> Self {
        let hint = if scope.is_empty() {
            "Specify a scope in the request or set a default scope".to_owned()
        } else {
            format!("Check the `{}` scope", escape_html(scope))
        };
        let mut error = Self::new(
            StatusCode::BAD_REQUEST,
            "invalid_scope",
            "The requested scope is invalid, unknown, or malformed",
            Some(hint),
        );
        error.redirect_uri = redirect_uri;
        error
    }

    fn invalid_grant(hint: &str) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "The provided authorization grant (e.g., authorization code, resource owner credentials) or refresh token is invalid, expired, revoked, does not match the redirection URI used in the authorization request, or was issued to another client.",
            Some(hint.to_owned()),
        )
    }

    fn invalid_refresh_token(hint: &str) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "The refresh token is invalid.",
            Some(hint.to_owned()),
        )
    }

    fn unsupported_grant_type() -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "unsupported_grant_type",
            "The authorization grant type is not supported by the authorization server.",
            Some("Check that all required parameters have been provided".to_owned()),
        )
    }

    fn unauthorized_client() -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "unauthorized_client",
            "The authenticated client is not authorized to use this authorization grant type.",
            None,
        )
    }

    pub fn access_denied(request: &AuthorizationRequest, client: &Client) -> Self {
        let mut error = Self::new(
            StatusCode::UNAUTHORIZED,
            "access_denied",
            "The resource owner or authorization server denied the request.",
            Some("The user denied the request".to_owned()),
        );
        let redirect_uri = request.redirect_uri.clone().or_else(|| client.sole_redirect_uri());
        error.redirect_uri = redirect_uri.map(|uri| {
            let query = build_query(&[("state", request.state.as_deref())]);
            append_query(&uri, &query, '?')
        });
        error
    }

    pub fn login_required(request: &AuthorizationRequest, client: &Client) -> Self {
        Self::prompt_error(
            request,
            client,
            "login_required",
            "The authorization server requires end-user authentication.",
            Some("The user is not authenticated".to_owned()),
        )
    }

    pub fn consent_required(request: &AuthorizationRequest, client: &Client) -> Self {
        Self::prompt_error(
            request,
            client,
            "consent_required",
            "The authorization server requires end-user consent.",
            None,
        )
    }

    fn prompt_error(
        request: &AuthorizationRequest,
        client: &Client,
        error: &'static str,
        description: &'static str,
        hint: Option<String>,
    ) -> Self {
        let mut exception = Self::new(StatusCode::UNAUTHORIZED, error, description, hint);
        exception.redirect_uri = request.redirect_uri.clone().or_else(|| client.sole_redirect_uri());
        exception.state = Some(request.state.clone());
        exception
    }

    fn payload(&self) -> Vec<(&'static str, Option<String>)> {
        let mut payload = Vec::new();
        if let Some(state) = &self.state {
            payload.push(("state", state.clone()));
        }
        payload.push(("error", Some(self.error.to_owned())));
        payload.push(("error_description", Some(self.description.to_owned())));
        if let Some(hint) = &self.hint {
            payload.push(("hint", Some(hint.clone())));
        }
        payload
    }

    pub fn into_response(self) -> Response {
        let payload = self.payload();
        if let Some(redirect_uri) = &self.redirect_uri {
            let pairs: Vec<(&str, Option<&str>)> =
                payload.iter().map(|(key, value)| (*key, value.as_deref())).collect();
            let location = append_query(redirect_uri, &build_query(&pairs), '?');
            return StatusCode::FOUND.into_response().with_header("location", location);
        }

        let body: serde_json::Map<String, Value> = payload
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.map_or(Value::Null, Value::String)))
            .collect();
        let response = (self.status, Json(Value::Object(body))).into_response();
        match self.www_authenticate {
            Some(challenge) => response.with_header("www-authenticate", challenge),
            None => response,
        }
    }
}

/// A validated authorization request, kept in the session while the user decides.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthorizationRequest {
    pub client_id: String,
    pub redirect_uri: Option<String>,
    pub state: Option<String>,
    pub scopes: Vec<String>,
    pub code_challenge: Option<String>,
    pub code_challenge_method: Option<String>,
}

/// The query string of an authorization request.
#[laravel::query]
#[derive(Debug, Clone, Serialize)]
pub struct AuthorizationQuery {
    pub response_type: Option<String>,
    pub client_id: Option<String>,
    pub redirect_uri: Option<String>,
    pub state: Option<String>,
    pub scope: Option<String>,
    pub code_challenge: Option<String>,
    pub code_challenge_method: Option<String>,
    pub prompt: Option<String>,
}

pub async fn validate_authorization_request(
    query: &AuthorizationQuery,
    authorization: Option<&str>,
) -> laravel::Result<Result<(AuthorizationRequest, Client), OAuthError>> {
    if query.response_type.is_none() {
        return Ok(Err(OAuthError::invalid_request("response_type", None)));
    }
    let (Some("code"), Some(client_id)) = (query.response_type.as_deref(), query.client_id.as_deref()) else {
        return Ok(Err(OAuthError::unsupported_grant_type()));
    };
    let Some(client) = find_active_client(client_id).await? else {
        return Ok(Err(OAuthError::invalid_client(authorization)));
    };
    if !client.has_grant_type(AUTHORIZATION_CODE) {
        return Ok(Err(OAuthError::unauthorized_client()));
    }

    let allowed = client.redirect_uris();
    match &query.redirect_uri {
        Some(redirect_uri) if !redirect_uri_allowed(redirect_uri, &allowed) => {
            return Ok(Err(OAuthError::invalid_client(authorization)));
        }
        None if allowed.len() != 1 => return Ok(Err(OAuthError::invalid_client(authorization))),
        _ => {}
    }

    let scope_redirect = {
        let base = query
            .redirect_uri
            .clone()
            .or_else(|| client.sole_redirect_uri())
            .unwrap_or_default();
        match &query.state {
            Some(state) => append_query(&base, &build_query(&[("state", Some(state))]), '?'),
            None => append_query(&base, "", '?'),
        }
    };
    let scopes = match validate_scopes(query.scope.as_deref().unwrap_or_default(), Some(scope_redirect)) {
        Ok(scopes) => scopes,
        Err(error) => return Ok(Err(error)),
    };

    let mut request = AuthorizationRequest {
        client_id: client.id.to_string(),
        redirect_uri: query.redirect_uri.clone(),
        state: query.state.clone(),
        scopes,
        code_challenge: None,
        code_challenge_method: None,
    };

    if let Some(challenge) = &query.code_challenge {
        let method = query
            .code_challenge_method
            .clone()
            .unwrap_or_else(|| "plain".to_owned());
        if method != "S256" && method != "plain" {
            return Ok(Err(OAuthError::invalid_request(
                "code_challenge_method",
                Some("Code challenge method must be one of `S256`, `plain`"),
            )));
        }
        if !is_pkce_value(challenge) {
            return Ok(Err(OAuthError::invalid_request(
                "code_challenge",
                Some("Code challenge must follow the specifications of RFC-7636."),
            )));
        }
        request.code_challenge = Some(challenge.clone());
        request.code_challenge_method = Some(method);
    } else if !client.is_confidential() {
        return Ok(Err(OAuthError::invalid_request(
            "code_challenge",
            Some("Code challenge must be provided for public clients"),
        )));
    }

    Ok(Ok((request, client)))
}

/// Whether the user already holds an active token for the client covering the requested scopes.
pub async fn has_granted_scopes(user_id: &str, client: &Client, scopes: &[String]) -> laravel::Result<bool> {
    let granted: Vec<Option<String>> = db::table("oauth_access_tokens")
        .filter(
            col("client_id").eq(client.id)
                & col("user_id").eq(user_id)
                & col("revoked").eq(false)
                & col("expires_at").gt(laravel::now().timestamp()),
        )
        .pluck("scopes")
        .await?;
    if scopes.is_empty() {
        return Ok(!granted.is_empty());
    }

    let granted: Vec<String> = granted
        .iter()
        .flatten()
        .flat_map(|scopes| serde_json::from_str::<Vec<String>>(scopes).unwrap_or_default())
        .collect();

    Ok(scopes.iter().all(|scope| granted.contains(scope)))
}

/// Issues an authorization code for an approved request and returns the redirect to the client.
pub async fn complete_authorization_request(
    request: &AuthorizationRequest,
    client: &Client,
    user_id: &str,
) -> laravel::Result<Response> {
    let id = identifier();
    let expires_at = laravel::now().timestamp().as_second() + AUTH_CODE_TTL_SECONDS;
    db::table("oauth_auth_codes")
        .insert(values! {
            id: id.clone(),
            user_id: user_id,
            client_id: client.id,
            scopes: serde_json::to_string(&request.scopes)?,
            revoked: false,
            expires_at: Timestamp::from_second(expires_at)?,
        })
        .await?;

    let payload = json!({
        "client_id": request.client_id,
        "redirect_uri": request.redirect_uri,
        "auth_code_id": id,
        "scopes": request.scopes,
        "user_id": user_id,
        "expire_time": expires_at,
        "code_challenge": request.code_challenge,
        "code_challenge_method": request.code_challenge_method,
    });
    let code = crypto::encrypt(payload.to_string().as_bytes())?;
    let redirect_uri = request
        .redirect_uri
        .clone()
        .or_else(|| client.sole_redirect_uri())
        .unwrap_or_default();
    let query = build_query(&[("code", Some(&code)), ("state", request.state.as_deref())]);

    Ok(StatusCode::FOUND
        .into_response()
        .with_header("location", append_query(&redirect_uri, &query, '?')))
}

/// The parameters of a token request.
#[laravel::input]
#[derive(Debug, Default)]
pub struct TokenRequest {
    pub grant_type: Option<String>,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub code: Option<String>,
    pub redirect_uri: Option<String>,
    pub code_verifier: Option<String>,
    pub refresh_token: Option<String>,
    pub scope: Option<String>,
}

/// Answers a token request with the authorization code or refresh token grant.
pub async fn issue_token(input: TokenRequest, authorization: Option<&str>) -> laravel::Result<Response> {
    let response = match input.grant_type.as_deref() {
        Some(AUTHORIZATION_CODE) => authorization_code_grant(&input, authorization).await?,
        Some(REFRESH_TOKEN) => refresh_token_grant(&input, authorization).await?,
        _ => Err(OAuthError::unsupported_grant_type()),
    };

    Ok(match response {
        Ok(body) => (StatusCode::OK, Json(body))
            .into_response()
            .with_header("pragma", "no-cache")
            .with_header("cache-control", "no-store"),
        Err(error) => error.into_response(),
    })
}

async fn authorization_code_grant(
    input: &TokenRequest,
    authorization: Option<&str>,
) -> laravel::Result<Result<Value, OAuthError>> {
    let client = match validate_client(input, authorization, AUTHORIZATION_CODE).await? {
        Ok(client) => client,
        Err(error) => return Ok(Err(error)),
    };
    let Some(code) = &input.code else {
        return Ok(Err(OAuthError::invalid_request("code", None)));
    };
    let Some(payload) = crypto::decrypt(code)?.and_then(|plain| serde_json::from_slice::<Value>(&plain).ok()) else {
        return Ok(Err(OAuthError::invalid_request(
            "code",
            Some("Issue decrypting the authorization code"),
        )));
    };

    let Some(auth_code_id) = payload.get("auth_code_id").and_then(Value::as_str) else {
        return Ok(Err(OAuthError::invalid_request(
            "code",
            Some("Authorization code malformed"),
        )));
    };
    if laravel::now().timestamp().as_second() > payload.get("expire_time").and_then(Value::as_i64).unwrap_or(0) {
        return Ok(Err(OAuthError::invalid_grant("Authorization code has expired")));
    }
    let revoked = !db::table("oauth_auth_codes")
        .filter(col("id").eq(auth_code_id) & col("revoked").eq(false))
        .exists()
        .await?;
    if revoked {
        return Ok(Err(OAuthError::invalid_grant("Authorization code has been revoked")));
    }
    if payload.get("client_id").and_then(Value::as_str) != Some(client.id.to_string().as_str()) {
        return Ok(Err(OAuthError::invalid_request(
            "code",
            Some("Authorization code was not issued to this client"),
        )));
    }
    let issued_redirect_uri = payload.get("redirect_uri").and_then(Value::as_str);
    match (&input.redirect_uri, issued_redirect_uri) {
        (None, Some(_)) => return Ok(Err(OAuthError::invalid_request("redirect_uri", None))),
        (Some(redirect_uri), issued) if issued != Some(redirect_uri.as_str()) => {
            return Ok(Err(OAuthError::invalid_request(
                "redirect_uri",
                Some("Invalid redirect URI"),
            )));
        }
        _ => {}
    }

    let requested: Vec<String> = payload
        .get("scopes")
        .and_then(Value::as_array)
        .map(|scopes| scopes.iter().filter_map(scope_identifier).collect())
        .unwrap_or_default();
    let scopes = match validate_scope_list(&requested, None) {
        Ok(scopes) => scopes,
        Err(error) => return Ok(Err(error)),
    };

    let challenge = payload.get("code_challenge").and_then(Value::as_str);
    match (challenge, &input.code_verifier) {
        (None, Some(_)) => {
            return Ok(Err(OAuthError::invalid_request(
                "code_challenge",
                Some("code_verifier received when no code_challenge is present"),
            )));
        }
        (Some(challenge), verifier) => {
            let Some(verifier) = verifier else {
                return Ok(Err(OAuthError::invalid_request("code_verifier", None)));
            };
            if !is_pkce_value(verifier) {
                return Ok(Err(OAuthError::invalid_request(
                    "code_verifier",
                    Some("Code Verifier must follow the specifications of RFC-7636."),
                )));
            }
            let method = payload
                .get("code_challenge_method")
                .and_then(Value::as_str)
                .unwrap_or("plain");
            let expected = match method {
                "S256" => URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
                _ => verifier.clone(),
            };
            if expected != challenge {
                return Ok(Err(OAuthError::invalid_grant("Failed to verify `code_verifier`.")));
            }
        }
        (None, None) => {}
    }

    let user_id = match payload.get("user_id") {
        Some(Value::String(user_id)) => user_id.clone(),
        Some(Value::Number(user_id)) => user_id.to_string(),
        _ => String::new(),
    };
    let body = issue_tokens(&client, &user_id, &scopes).await?;
    db::table("oauth_auth_codes")
        .filter(col("id").eq(auth_code_id))
        .update(values! { revoked: true })
        .await?;

    Ok(Ok(body))
}

async fn refresh_token_grant(
    input: &TokenRequest,
    authorization: Option<&str>,
) -> laravel::Result<Result<Value, OAuthError>> {
    let client = match validate_client(input, authorization, REFRESH_TOKEN).await? {
        Ok(client) => client,
        Err(error) => return Ok(Err(error)),
    };
    let Some(encrypted) = &input.refresh_token else {
        return Ok(Err(OAuthError::invalid_request("refresh_token", None)));
    };
    let Some(payload) = crypto::decrypt(encrypted)? else {
        return Ok(Err(OAuthError::invalid_refresh_token(
            "Cannot decrypt the refresh token",
        )));
    };
    let Ok(payload) = serde_json::from_slice::<Value>(&payload) else {
        return Ok(Err(OAuthError::invalid_refresh_token(
            "Cannot decrypt the refresh token",
        )));
    };

    if payload.get("client_id").and_then(Value::as_str) != Some(client.id.to_string().as_str()) {
        return Ok(Err(OAuthError::invalid_refresh_token("Token is not linked to client")));
    }
    if payload.get("expire_time").and_then(Value::as_i64).unwrap_or(0) < laravel::now().timestamp().as_second() {
        return Ok(Err(OAuthError::invalid_refresh_token("Token has expired")));
    }
    let refresh_token_id = payload
        .get("refresh_token_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let revoked = !db::table("oauth_refresh_tokens")
        .filter(col("id").eq(refresh_token_id) & col("revoked").eq(false))
        .exists()
        .await?;
    if revoked {
        return Ok(Err(OAuthError::invalid_refresh_token("Token has been revoked")));
    }

    let original: Vec<String> = payload
        .get("scopes")
        .and_then(Value::as_array)
        .map(|scopes| scopes.iter().filter_map(scope_identifier).collect())
        .unwrap_or_default();
    let requested = input.scope.clone().unwrap_or_else(|| original.join(" "));
    let scopes = match validate_scopes(&requested, None) {
        Ok(scopes) => scopes,
        Err(error) => return Ok(Err(error)),
    };
    if let Some(scope) = scopes.iter().find(|scope| !original.contains(scope)) {
        return Ok(Err(OAuthError::invalid_scope(scope, None)));
    }

    let access_token_id = payload
        .get("access_token_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    db::table("oauth_access_tokens")
        .filter(col("id").eq(access_token_id))
        .update(values! { revoked: true })
        .await?;
    db::table("oauth_refresh_tokens")
        .filter(col("id").eq(refresh_token_id))
        .update(values! { revoked: true })
        .await?;

    let user_id = match payload.get("user_id") {
        Some(Value::String(user_id)) => user_id.clone(),
        Some(Value::Number(user_id)) => user_id.to_string(),
        _ => String::new(),
    };

    Ok(Ok(issue_tokens(&client, &user_id, &scopes).await?))
}

async fn validate_client(
    input: &TokenRequest,
    authorization: Option<&str>,
    grant_type: &str,
) -> laravel::Result<Result<Client, OAuthError>> {
    let (basic_id, basic_secret) = basic_credentials(authorization);
    let Some(client_id) = input.client_id.clone().or(basic_id) else {
        return Ok(Err(OAuthError::invalid_request("client_id", None)));
    };
    let client_secret = input.client_secret.clone().or(basic_secret).unwrap_or_default();

    let Some(client) = find_active_client(&client_id).await? else {
        return Ok(Err(OAuthError::invalid_client(authorization)));
    };
    if !client.has_grant_type(grant_type) {
        return Ok(Err(OAuthError::unauthorized_client()));
    }
    if client.is_confidential() {
        if client_secret.is_empty() {
            return Ok(Err(OAuthError::invalid_request("client_secret", None)));
        }
        let hashed = client.secret.clone().unwrap_or_default();
        if !laravel::hash::check(&client_secret, &hashed).await {
            return Ok(Err(OAuthError::invalid_client(authorization)));
        }
    }

    Ok(Ok(client))
}

async fn issue_tokens(client: &Client, user_id: &str, scopes: &[String]) -> laravel::Result<Value> {
    let now = laravel::now().timestamp();
    let access_token_id = identifier();
    let access_expires_at = now.as_second() + ACCESS_TOKEN_TTL_SECONDS;
    db::table("oauth_access_tokens")
        .insert(values! {
            id: access_token_id.clone(),
            user_id: Some(user_id).filter(|user_id| !user_id.is_empty()),
            client_id: client.id,
            name: None::<String>,
            scopes: serde_json::to_string(scopes)?,
            revoked: false,
            created_at: now,
            updated_at: now,
            expires_at: Timestamp::from_second(access_expires_at)?,
        })
        .await?;
    let access_token = token::sign(
        &access_token_id,
        &client.id.to_string(),
        user_id,
        scopes,
        access_expires_at,
    )?;

    let refresh_token_id = identifier();
    let refresh_expires_at = now.as_second() + REFRESH_TOKEN_TTL_SECONDS;
    db::table("oauth_refresh_tokens")
        .insert(values! {
            id: refresh_token_id.clone(),
            access_token_id: access_token_id.clone(),
            revoked: false,
            expires_at: Timestamp::from_second(refresh_expires_at)?,
        })
        .await?;
    let refresh_payload = json!({
        "client_id": client.id.to_string(),
        "refresh_token_id": refresh_token_id,
        "access_token_id": access_token_id,
        "scopes": scopes,
        "user_id": user_id,
        "expire_time": refresh_expires_at,
    });

    Ok(json!({
        "token_type": "Bearer",
        "expires_in": access_expires_at - laravel::now().timestamp().as_second(),
        "access_token": access_token,
        "refresh_token": crypto::encrypt(refresh_payload.to_string().as_bytes())?,
    }))
}

fn validate_scopes(scopes: &str, redirect_uri: Option<String>) -> Result<Vec<String>, OAuthError> {
    let scopes: Vec<String> = scopes
        .trim()
        .split(' ')
        .filter(|scope| !scope.is_empty())
        .map(str::to_owned)
        .collect();

    validate_scope_list(&scopes, redirect_uri)
}

fn validate_scope_list(scopes: &[String], redirect_uri: Option<String>) -> Result<Vec<String>, OAuthError> {
    for scope in scopes {
        if scope != "*" && !SCOPES.iter().any(|(id, _)| id == scope) {
            return Err(OAuthError::invalid_scope(scope, redirect_uri));
        }
    }

    Ok(scopes.to_vec())
}

fn scope_identifier(scope: &Value) -> Option<String> {
    match scope {
        Value::String(scope) => Some(scope.clone()),
        Value::Object(scope) => scope.get("id").and_then(Value::as_str).map(str::to_owned),
        _ => None,
    }
}

fn redirect_uri_allowed(redirect_uri: &str, allowed: &[String]) -> bool {
    if is_loopback(redirect_uri) {
        let requested = without_port(redirect_uri);
        return allowed.iter().any(|uri| without_port(uri) == requested);
    }

    allowed.iter().any(|uri| uri == redirect_uri)
}

fn is_loopback(uri: &str) -> bool {
    let Some(rest) = uri.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = if host.starts_with('[') {
        host.split_inclusive(']').next().unwrap_or(host)
    } else {
        host.split(':').next().unwrap_or(host)
    };

    host == "127.0.0.1" || host == "[::1]"
}

fn without_port(uri: &str) -> String {
    let Some((scheme, rest)) = uri.split_once("://") else {
        return uri.to_owned();
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let host = if authority.starts_with('[') {
        authority.split_inclusive(']').next().unwrap_or(authority)
    } else {
        authority.split(':').next().unwrap_or(authority)
    };

    format!("{scheme}://{host}{tail}")
}

fn basic_credentials(authorization: Option<&str>) -> (Option<String>, Option<String>) {
    let Some(encoded) = authorization.and_then(|header| header.strip_prefix("Basic ")) else {
        return (None, None);
    };
    let Ok(decoded) = STANDARD.decode(encoded.trim()) else {
        return (None, None);
    };
    let decoded = String::from_utf8_lossy(&decoded);
    match decoded.split_once(':') {
        Some((id, secret)) => (Some(id.to_owned()), Some(secret.to_owned())),
        None => (None, None),
    }
}

fn is_pkce_value(value: &str) -> bool {
    (43..=128).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~'))
}

fn identifier() -> String {
    let mut bytes = [0_u8; 40];
    aws_lc_rs::rand::fill(&mut bytes).expect("the system random generator is available");
    hex::encode(bytes)
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('\'', "&#039;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A query string encoded like PHP's `http_build_query`, leaving out missing values.
pub fn build_query(pairs: &[(&str, Option<&str>)]) -> String {
    pairs
        .iter()
        .filter_map(|(key, value)| value.map(|value| format!("{}={}", form_encode(key), form_encode(value))))
        .collect::<Vec<_>>()
        .join("&")
}

fn form_encode(value: &str) -> String {
    urlencoding::encode(value).replace("%20", "+")
}

fn append_query(uri: &str, query: &str, delimiter: char) -> String {
    let separator = if uri.contains(delimiter) { '&' } else { delimiter };

    format!("{uri}{separator}{query}")
}
