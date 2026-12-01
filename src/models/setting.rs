use laravel::cache;
use laravel::model::{create, model};
use laravel::prelude::*;

#[model(table = "settings")]
pub struct Setting {
    #[key]
    pub key: String,
    pub value: Option<String>,
}

impl Setting {
    pub async fn value_of(key: &str) -> laravel::Result<Option<String>> {
        let key = key.to_owned();

        cache::remember(&format!("settings.{key}"), 3650.days(), async move || {
            Ok(Self::find(key).await?.and_then(|setting| setting.value))
        })
        .await
    }

    pub async fn set(key: &str, value: Option<&str>) -> laravel::Result<()> {
        Self::update_or_create(Self::key.eq(key), create!(Self { value, .. })).await?;
        cache::forget(&format!("settings.{key}")).await?;

        Ok(())
    }

    pub async fn bool(key: &str, default: bool) -> laravel::Result<bool> {
        Ok(Self::value_of(key).await?.map_or(default, |value| is_truthy(&value)))
    }

    pub async fn invitation_requests_enabled() -> laravel::Result<bool> {
        Self::bool("registration_enabled", false).await
    }

    pub async fn magic_link_enabled() -> laravel::Result<bool> {
        Self::bool("magic_link_enabled", false).await
    }
}

fn is_truthy(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes")
}
