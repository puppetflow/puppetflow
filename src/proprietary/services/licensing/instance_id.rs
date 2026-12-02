// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use crate::models::Setting;
use crate::services::storage::filesystem::random_hex;

const SETTING_KEY: &str = "license.instance_id";

/// The installation identifier, generated on first use and persisted.
#[laravel::once]
pub async fn get() -> laravel::Result<String> {
    if let Some(existing) = Setting::value_of(SETTING_KEY).await?.filter(|value| !value.is_empty()) {
        return Ok(existing);
    }

    let generated = random_hex(32);
    Setting::set(SETTING_KEY, Some(&generated)).await?;

    Ok(generated)
}
