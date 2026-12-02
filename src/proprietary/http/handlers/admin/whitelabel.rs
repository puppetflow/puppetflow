// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::UploadedFile;
use laravel::prelude::*;
use laravel::storage;

use crate::http::FlashMessage;
use crate::models::Setting;
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::whitelabel::{ACCENT_COLOR_KEY, LOGO_PATH_KEY, NAME_KEY};
use crate::services::branding::DEFAULT_ACCENT_COLOR;
use crate::services::storage::uploads;

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateBranding {
    #[validate(required, max_length(80))]
    name: String,
    #[validate(required, regex(r"^#[0-9A-Fa-f]{6}$"))]
    accent_color: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UploadLogo {
    #[validate(required, image, mimes("png", "jpg", "jpeg", "webp"), max_kilobytes(2048))]
    logo: UploadedFile,
}

pub async fn update(Valid(form): Valid<UpdateBranding>) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("whitelabel_enabled").await?;

    Setting::set(NAME_KEY, Some(form.name.trim())).await?;
    Setting::set(ACCENT_COLOR_KEY, Some(&form.accent_color.to_uppercase())).await?;

    Ok(Redirect::back().with_success("Branding updated."))
}

pub async fn upload_logo(Valid(form): Valid<UploadLogo>) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("whitelabel_enabled").await?;

    let path = uploads::store_raster_image(&form.logo, "branding").await?;
    delete_stored_logo().await?;
    Setting::set(LOGO_PATH_KEY, Some(&path)).await?;

    Ok(Redirect::back().with_success("Logo updated."))
}

pub async fn destroy_logo() -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("whitelabel_enabled").await?;
    delete_stored_logo().await?;
    Setting::set(LOGO_PATH_KEY, None).await?;

    Ok(Redirect::back().with_success("Logo removed."))
}

pub async fn reset() -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("whitelabel_enabled").await?;
    delete_stored_logo().await?;

    Setting::set(NAME_KEY, None).await?;
    Setting::set(ACCENT_COLOR_KEY, Some(DEFAULT_ACCENT_COLOR)).await?;
    Setting::set(LOGO_PATH_KEY, None).await?;

    Ok(Redirect::back().with_success("Branding reset to Puppetflow defaults."))
}

async fn delete_stored_logo() -> laravel::Result<()> {
    let path = Setting::value_of(LOGO_PATH_KEY)
        .await?
        .unwrap_or_default()
        .trim()
        .to_owned();
    if path.is_empty() || !path.starts_with("branding/") {
        return Ok(());
    }

    if uploads::find(&path).await?.is_some() {
        return uploads::delete(&path).await;
    }

    // Logos stored before durable upload storage live on the public disk.
    storage::disk("public")?.delete(&path).await?;

    Ok(())
}
