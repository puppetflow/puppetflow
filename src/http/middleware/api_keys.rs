use laravel::http::{Next, Request, Response, StatusCode, middleware};
use laravel::model::update;
use laravel::prelude::*;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::bearer_user;
use crate::models::{ApiKey, User};

/// Authenticates the public API with an `Authorization: Bearer` API key. Handlers take the key's
/// owner as `Authenticated<User>`.
#[middleware]
pub async fn authenticate_api_key(request: Request, next: Next) -> laravel::Result<Response> {
    let Some(token) = request.bearer_token().filter(|token| !token.is_empty()) else {
        return Ok(rejection("API key required."));
    };

    let Some(mut api_key) = ApiKey::first_where(ApiKey::key.eq(hex::encode(Sha256::digest(token)))).await? else {
        return Ok(rejection("Invalid API key."));
    };
    let Some(user) = User::find(api_key.user_id.clone()).await? else {
        return Ok(rejection("Invalid API key."));
    };

    update!(api_key {
        last_used_at: Some(laravel::now().timestamp()),
    })
    .await?;

    bearer_user::authenticate_as(user, request, next).await
}

fn rejection(message: &str) -> Response {
    (StatusCode::UNAUTHORIZED, Json(json!({ "error": message }))).into_response()
}
