// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::crypt;

use crate::models::Setting;

const SETTING_KEY: &str = "license.file_content";

/// The signed license file, which is the activation credential sent to the license server.
pub async fn get() -> laravel::Result<Option<String>> {
    let Some(encrypted) = Setting::value_of(SETTING_KEY).await?.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };

    Ok(crypt::decrypt_string(&encrypted).ok())
}

pub async fn set(content: &str) -> laravel::Result<()> {
    Setting::set(SETTING_KEY, Some(&crypt::encrypt_string(content.trim())?)).await
}

pub async fn forget() -> laravel::Result<()> {
    Setting::set(SETTING_KEY, Some("")).await
}

pub async fn has() -> laravel::Result<bool> {
    Ok(get().await?.is_some())
}
