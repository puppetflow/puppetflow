// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::storage;

use crate::models::Setting;
use crate::proprietary::services::feature_flags;
use crate::services::branding::Branding;
use crate::services::storage::uploads;

pub const NAME_KEY: &str = "whitelabel_name";

pub const ACCENT_COLOR_KEY: &str = "whitelabel_accent_color";

pub const LOGO_PATH_KEY: &str = "whitelabel_logo_path";

/// The whitelabel settings applied over `defaults` when the feature is enabled.
pub async fn current(defaults: Branding) -> laravel::Result<Branding> {
    if !feature_flags::enabled("whitelabel_enabled").await? {
        return Ok(defaults);
    }

    let name = Setting::value_of(NAME_KEY).await?.unwrap_or_default().trim().to_owned();
    let mut accent_color = Setting::value_of(ACCENT_COLOR_KEY).await?.unwrap_or_default();
    let logo_path = Setting::value_of(LOGO_PATH_KEY)
        .await?
        .unwrap_or_default()
        .trim()
        .to_owned();

    if !is_hex_color(&accent_color) {
        accent_color.clone_from(&defaults.accent_color);
    }

    let mut logo_url = defaults.logo_url.clone();
    if !logo_path.is_empty() {
        if uploads::exists(&logo_path).await? {
            logo_url = uploads::url(&logo_path, None)?;
        } else {
            // Logos stored before durable upload storage stay visible.
            let public = storage::disk("public")?;
            if public.exists(&logo_path).await.unwrap_or(false) {
                logo_url = public.url(&logo_path).await?;
            }
        }
    }

    let customized = !name.is_empty() || accent_color != defaults.accent_color || logo_url != defaults.logo_url;

    Ok(Branding {
        name: if name.is_empty() { defaults.name } else { name },
        logo_url,
        accent_color: accent_color.to_uppercase(),
        customized,
    })
}

fn is_hex_color(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].chars().all(|c| c.is_ascii_hexdigit())
}
