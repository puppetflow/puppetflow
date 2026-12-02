use laravel::auth::Auth;
use laravel::http::{Response, StatusCode};
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

use crate::models::User;
use crate::services::mcp::broker;
use crate::support::php_input;

#[laravel::query]
pub struct AuthorizationQuery {
    #[validate(required, max_length(2048))]
    redirect_uri: String,
    #[validate(required, max_length(2048))]
    state: String,
    #[validate(required, regex(r"^[A-Za-z0-9_-]{43}$"))]
    code_challenge: String,
    #[validate(required, one_of("S256"))]
    code_challenge_method: String,
    #[validate(max_length(32))]
    workspace_id: Option<String>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct ApproveAuthorization {
    #[validate(required, max_length(2048))]
    redirect_uri: String,
    #[validate(required, max_length(2048))]
    state: String,
    #[validate(required, regex(r"^[A-Za-z0-9_-]{43}$"))]
    code_challenge: String,
    #[validate(required, one_of("S256"))]
    code_challenge_method: String,
    #[validate(required, max_length(32))]
    workspace_id: String,
}

#[laravel::input]
#[validate(anyone)]
pub struct TokenExchange {
    #[validate(required, max_length(255))]
    code: String,
    #[validate(required, min_length(43), max_length(128), regex(r"^[A-Za-z0-9._~-]+$"))]
    code_verifier: String,
}

pub async fn show_authorization(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let query = match request.query::<AuthorizationQuery>().await {
        Ok(query) => query,
        Err(error) => {
            let Some(invalid) = error.downcast_ref::<InvalidInput>() else {
                return Err(error);
            };
            return Err(with_callback_error(invalid, &request).into());
        }
    };
    ensure_callback(&query.redirect_uri)?;
    broker::ensure_available().await?;

    let Some(user) = auth.user().await? else {
        let request_uri = request
            .full_url()
            .strip_prefix(request.origin().as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| request.path().to_owned());
        let login = format!(
            "{}?redirect={}",
            laravel::url::to("/login"),
            urlencoding::encode(&request_uri)
        );

        return Ok(Redirect::to(login).into_response());
    };

    let client_name = laravel::http::client::reqwest::Url::parse(&query.redirect_uri)
        .ok()
        .and_then(|url| url.host_str().filter(|host| !host.is_empty()).map(str::to_owned))
        .unwrap_or_else(|| "The MCP broker".to_owned());

    Ok(inertia::render(
        "Auth/McpBrokerAuthorize/McpBrokerAuthorize",
        props! {
            workspaces => broker::eligible_workspaces(&user).await?,
            parameters => json!({
                "redirect_uri": query.redirect_uri,
                "state": query.state,
                "code_challenge": query.code_challenge,
                "code_challenge_method": query.code_challenge_method,
            }),
            clientName => client_name,
            userEmail => user.email,
            submitUrl => laravel::url::to("/mcp/broker/authorize"),
        },
    )
    .into_response())
}

pub async fn approve(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<ApproveAuthorization>,
) -> laravel::Result<Response> {
    ensure_callback(&input.redirect_uri)?;
    broker::ensure_available().await?;

    let code =
        broker::create_authorization_code(&user, &input.workspace_id, &input.redirect_uri, &input.code_challenge)
            .await?;
    let separator = if input.redirect_uri.contains('?') { '&' } else { '?' };
    let query = format!(
        "code={}&state={}",
        urlencoding::encode(&code),
        urlencoding::encode(&input.state)
    );

    Ok(inertia::location(format!("{}{separator}{query}", input.redirect_uri)).into_response())
}

pub async fn token(Valid(input): Valid<TokenExchange>) -> laravel::Result<Response> {
    let Some(result) = broker::exchange(&input.code, &input.code_verifier).await? else {
        return Ok((
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": "invalid_grant",
                "error_description": "The authorization code is invalid, expired, already used, or does not match the PKCE verifier.",
            })),
        )
            .into_response());
    };

    Ok(Json(result)
        .into_response()
        .with_header("cache-control", "no-store")
        .with_header("pragma", "no-cache"))
}

pub async fn revoke(request: Request) -> laravel::Result<Response> {
    let revoked = match request.bearer_token() {
        Some(token) => broker::revoke_access_token(token).await?,
        None => false,
    };
    if !revoked {
        return Ok(StatusCode::UNAUTHORIZED
            .into_response()
            .with_header("www-authenticate", "Bearer"));
    }

    Ok(StatusCode::NO_CONTENT.into_response())
}

/// The query's rule errors, with the callback check that PHP validates among them.
fn with_callback_error(invalid: &InvalidInput, request: &Request) -> InvalidInput {
    let input = php_input::query(request.uri().query());
    let redirect_uri = input.get("redirect_uri").and_then(Value::as_str);
    let callback = broker::configured_callback_url();
    if invalid.errors().contains_key("redirect_uri")
        || redirect_uri.is_none_or(|uri| Some(uri) == callback.as_deref() && !uri.is_empty())
    {
        return invalid.clone();
    }

    let mut errors = InvalidInput::new().with("redirect_uri", "The selected redirect uri is invalid.");
    for (field, messages) in invalid.errors() {
        for message in messages {
            errors.add(field, message);
        }
    }
    errors
}

fn ensure_callback(redirect_uri: &str) -> laravel::Result<()> {
    if Some(redirect_uri) != broker::configured_callback_url().as_deref() || redirect_uri.is_empty() {
        return Err(InvalidInput::new()
            .with("redirect_uri", "The selected redirect uri is invalid.")
            .into());
    }

    Ok(())
}
