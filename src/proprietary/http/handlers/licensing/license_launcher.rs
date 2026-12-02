// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::UploadedFile;
use laravel::http::client;
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::config::license::License;
use crate::http::FlashMessage;
use crate::proprietary::services::licensing::manager::{self, LicenseStatus};
use crate::proprietary::services::licensing::{client as license_client, importer};

const UNREACHABLE: &str = "The license server could not be reached. Check your network and try again.";

#[laravel::input]
#[validate(anyone)]
pub struct ImportLicense {
    #[validate(required, max_kilobytes(256))]
    license_file: UploadedFile,
}

#[laravel::input]
#[validate(anyone)]
pub struct RequestCommunityLicense {
    #[validate(required, email, max_length(254))]
    email: String,
}

/// Unauthenticated, so a licensed instance never shows it: anyone could otherwise replace the
/// valid license. An active instance manages its license in the admin settings.
pub async fn show() -> laravel::Result<Response> {
    if manager::ensure_usable().await? {
        return Ok(Redirect::to(laravel::url::to("/")).into_response());
    }

    let status = manager::status().await?;
    let community_license_available = license_client::community_license_available().await.unwrap_or(false);
    let version = laravel::config()
        .section::<License>()
        .app_version
        .clone()
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| "unknown".to_owned());

    let (active, status, message, plan) = match status {
        LicenseStatus::Inactive {
            active,
            status,
            message,
        } => (active, status, Some(message), None),
        LicenseStatus::Token {
            active, status, plan, ..
        } => (active, status, None, Some(plan)),
    };

    Ok(inertia::render(
        "License/Launcher",
        props! {
            version,
            community_license_available,
            license => serde_json::json!({
                "active": active,
                "status": status,
                "message": message,
                "plan": plan,
                "file": importer::metadata().await?,
            }),
        },
    )
    .into_response())
}

pub async fn store(request: Request) -> laravel::Result<Redirect> {
    if manager::ensure_usable().await? {
        return Ok(Redirect::to(laravel::url::to("/")));
    }
    let form: ImportLicense = request.validate().await?;

    let result = async {
        let content = form.license_file.bytes().await?;
        importer::import(&content).await?;
        manager::activate().await?;

        laravel::Result::Ok(())
    }
    .await;
    if let Err(error) = result {
        return Ok(Redirect::back().with_error(failure_message(&error)));
    }

    Ok(Redirect::to(laravel::url::to("/")).with_success("License activated."))
}

pub async fn request_community_license(request: Request) -> laravel::Result<Redirect> {
    if manager::ensure_usable().await? {
        return Ok(Redirect::to(laravel::url::to("/")));
    }
    let form: RequestCommunityLicense = request.validate().await?;

    if let Err(error) = license_client::request_community_license(&form.email).await {
        return Ok(Redirect::back().with_error(failure_message(&error)));
    }

    Ok(Redirect::back().with_success("Check your inbox, download your Community license, then upload it here."))
}

pub fn failure_message(error: &laravel::Error) -> String {
    if matches!(
        error.downcast_ref::<client::Error>(),
        Some(client::Error::Connection(_))
    ) {
        return UNREACHABLE.to_owned();
    }

    error.to_string()
}
