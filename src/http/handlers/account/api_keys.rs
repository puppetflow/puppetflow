use laravel::auth::Authenticated;
use laravel::model::create;
use laravel::prelude::*;
use sha2::{Digest, Sha256};

use crate::http::FlashMessage;
use crate::models::{ApiKey, User};

#[laravel::input]
#[validate(authenticated)]
pub struct StoreApiKey {
    #[validate(required, max_length(255))]
    name: String,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<StoreApiKey>,
) -> laravel::Result<Redirect> {
    let plain_key = format!("pk_{}", laravel::str::random(48));
    let key_preview = format!("{}...{}", &plain_key[..3], &plain_key[plain_key.len() - 3..]);

    create!(ApiKey {
        user_id: &user.id,
        name: form.name,
        key: hex::encode(Sha256::digest(plain_key.as_bytes())),
        key_preview: Some(key_preview),
    })
    .await?;

    Ok(Redirect::back()
        .with_success("API key created.")
        .with("new_api_key", plain_key))
}

pub async fn destroy(Authenticated(user): Authenticated<User>, api_key: ApiKey) -> laravel::Result<Redirect> {
    if api_key.user_id != user.id {
        laravel::abort!(403);
    }

    api_key.delete().await?;

    Ok(Redirect::back().with_success("API key deleted."))
}
