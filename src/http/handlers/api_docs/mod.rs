mod data_tables;
mod media;
mod members;
mod openapi;

use laravel::prelude::*;
use laravel::view::View;
use serde_json::Value;

use crate::models::User;
use crate::services::branding;
use crate::support::coerce;

pub async fn ui(Authenticated(user): Authenticated<User>) -> laravel::Result<View> {
    let versions = user.onboarding_versions.into_inner().unwrap_or_default();
    let onboarding_version = version_of(&versions, "api.docs");
    let onboarding_disabled = version_of(&versions, "onboarding.disabled") >= 1;
    let brand_name = branding::current().await?.name;

    Ok(view(
        "api-docs",
        data! { onboarding_version, onboarding_disabled, brand_name },
    ))
}

pub async fn spec() -> laravel::Result<Json<Value>> {
    Ok(Json(openapi::document().await?))
}

fn version_of(versions: &Value, key: &str) -> i64 {
    coerce::array_get(versions, key).map_or(0, |value| match value {
        Value::Bool(flag) => i64::from(*flag),
        Value::Array(_) | Value::Object(_) => i64::from(!coerce::is_empty_array(value)),
        _ => coerce::to_int(value).unwrap_or(0),
    })
}
