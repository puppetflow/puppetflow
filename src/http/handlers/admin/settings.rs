use std::path::Path;

use laravel::auth::Authenticated;
use laravel::http::UploadedFile;
use laravel::inertia::{self, Page, props};
use laravel::mail;
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Sometimes};
use serde_json::{Value, json};

use crate::config::license::License;
use crate::http::FlashMessage;
use crate::mail::MagicLinkSettingCode;
use crate::models::{Setting, User, Workspace};
use crate::proprietary::http::handlers::licensing::license_launcher::failure_message;
use crate::proprietary::services::feature_flags::{self, cycle};
use crate::proprietary::services::licensing::{file_store, importer, iso8601, manager};
use crate::proprietary::services::sso::provider;
use crate::services::admin::magic_link_setting_challenge as challenges;
use crate::services::storage::quota;

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateSettings {
    invitation_requests_enabled: Sometimes<bool>,
    magic_link_enabled: Sometimes<bool>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct ConfirmMagicLink {
    #[validate(required, uuid)]
    challenge_id: String,
    #[validate(required, digits(6))]
    code: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UploadLicense {
    #[validate(required, max_kilobytes(256))]
    license_file: UploadedFile,
}

pub async fn index() -> laravel::Result<Page> {
    let config = laravel::config();
    let license_config = config.section::<License>();
    let managed_license = license_config.managed_license;
    let version = license_config
        .app_version
        .clone()
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| "unknown".to_owned());

    let mut license = match serde_json::to_value(manager::status().await?)? {
        Value::Object(status) => status,
        _ => serde_json::Map::new(),
    };
    let feature_flags = manager::feature_flags().await?;
    let limit_bytes = quota::limit_bytes().await?;
    license.insert("managed_license".to_owned(), managed_license.into());
    license.insert("file_configured".to_owned(), file_store::has().await?.into());
    license.insert(
        "file".to_owned(),
        if managed_license {
            Value::Null
        } else {
            json!(importer::metadata().await?)
        },
    );
    license.insert(
        "feature_flags".to_owned(),
        if feature_flags.is_empty() {
            json!([])
        } else {
            json!(feature_flags)
        },
    );
    license.insert("cycle".to_owned(), json!(cycle::current().await?));
    license.insert(
        "storage".to_owned(),
        json!({
            "used_bytes": quota::used_bytes().await?,
            "limit_bytes": (limit_bytes > 0).then_some(limit_bytes),
        }),
    );

    let sso_enabled = feature_flags::enabled("sso_enabled").await?;
    let sso_workspaces: Vec<Value> = if sso_enabled {
        Workspace::query()
            .order_by(Workspace::name.asc())
            .get()
            .await?
            .iter()
            .map(|workspace| json!({ "id": workspace.id, "name": workspace.name, "icon_url": null }))
            .collect()
    } else {
        Vec::new()
    };

    Ok(inertia::render(
        "Admin/Server/Server",
        props! {
            serverSettings => json!({
                "invitation_requests_enabled": Setting::invitation_requests_enabled().await?,
                "magic_link_enabled": Setting::magic_link_enabled().await?,
            }),
            license,
            about => json!({
                "name": config.app.name,
                "version": version,
            }),
            storage => data_storage().await,
            sso => if sso_enabled { Value::Object(provider::sanitized().await?) } else { Value::Null },
            ssoWorkspaces => sso_workspaces,
        },
    ))
}

pub async fn update(Valid(form): Valid<UpdateSettings>) -> laravel::Result<Redirect> {
    if let Some(enabled) = form.invitation_requests_enabled.present() {
        Setting::set("registration_enabled", Some(if *enabled { "1" } else { "0" })).await?;
    }

    if let Some(enabled) = form.magic_link_enabled.present() {
        if *enabled && !Setting::magic_link_enabled().await? {
            return Err(InvalidInput::new()
                .with(
                    "magic_link_enabled",
                    "Verify email delivery before enabling passwordless sign-in.",
                )
                .into());
        }

        Setting::set("magic_link_enabled", Some(if *enabled { "1" } else { "0" })).await?;
    }

    Ok(Redirect::back().with_success("Settings saved."))
}

pub async fn request_magic_link_challenge(
    Authenticated(admin): Authenticated<User>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    if Setting::magic_link_enabled().await? {
        return Err(InvalidInput::new()
            .with("code", "Passwordless sign-in is already enabled.")
            .into());
    }

    let ip = request.ip().to_string();
    let issued = challenges::issue(&admin, Some(&ip), async |email: &str, pin: &str, minutes: i64| {
        let mail = MagicLinkSettingCode::new(pin, minutes).await?;
        mail::to(email).send(mail).await.map(|_| ())
    })
    .await;
    let challenge = match issued {
        Ok(challenge) => challenge,
        Err(error) if error.downcast_ref::<InvalidInput>().is_some() => return Err(error),
        Err(error) => {
            tracing::error!(
                user_id = %admin.id,
                %error,
                "Unable to send the passwordless sign-in confirmation code."
            );
            return Err(InvalidInput::new()
                .with(
                    "code",
                    "The confirmation email could not be sent. Check your mail configuration and try again.",
                )
                .into());
        }
    };

    Ok(Json(json!({
        "challenge_id": challenge.id,
        "email": challenge.email,
        "expires_at": iso8601(&challenge.expires_at),
        "resend_after_seconds": challenges::resend_after_seconds(),
    })))
}

pub async fn confirm_magic_link_challenge(
    Authenticated(admin): Authenticated<User>,
    Valid(form): Valid<ConfirmMagicLink>,
) -> laravel::Result<Json<Value>> {
    challenges::consume(&form.challenge_id, &form.code, &admin).await?;
    Setting::set("magic_link_enabled", Some("1")).await?;

    Ok(Json(json!({
        "magic_link_enabled": true,
        "message": "Passwordless email sign-in enabled.",
    })))
}

pub async fn upload_license(Valid(form): Valid<UploadLicense>) -> laravel::Result<Redirect> {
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

    Ok(Redirect::back().with_success("License activated."))
}

pub async fn ping_license() -> laravel::Result<Redirect> {
    if !file_store::has().await? {
        return Ok(Redirect::back().with_error("No license file is configured on this instance."));
    }

    let payload = match manager::ping().await {
        Ok(payload) => payload,
        Err(error) => return Ok(Redirect::back().with_error(failure_message(&error))),
    };

    if manager::static_file_checksum_lock().await?.is_some() && manager::payload().await?.is_none() {
        return Ok(Redirect::to(laravel::url::to("/license")));
    }

    Ok(Redirect::back().with_success(match payload.next_check_at {
        Some(next_check_at) => format!("License refreshed. Next check at {next_check_at}."),
        None => "License refreshed.".to_owned(),
    }))
}

pub async fn download_license() -> laravel::Result<Response> {
    let content = file_store::get().await?.or_abort(404)?;

    Ok(content.into_response().with_headers([
        ("content-type", "application/octet-stream"),
        ("content-disposition", "attachment; filename=\"puppetflow.license\""),
    ]))
}

pub async fn delete_license() -> laravel::Result<Redirect> {
    let _ = manager::deactivate().await;

    manager::forget_token().await?;
    file_store::forget().await?;
    importer::forget().await?;
    feature_flags::sync_stale_states().await?;

    Ok(Redirect::back().with_success("License removed."))
}

async fn data_storage() -> Value {
    let base = laravel::config().app.base_path.join("data");
    let path = std::fs::canonicalize(&base).unwrap_or(base);

    let (total_bytes, used_bytes) = tokio::task::spawn_blocking(move || {
        let total = fs4::total_space(&path).unwrap_or(0) as f64;
        (total, directory_size(&path))
    })
    .await
    .unwrap_or((0.0, 0));

    let used = used_bytes as f64;
    json!({
        "used_bytes": used_bytes,
        "total_bytes": php_float(total_bytes),
        "free_bytes": (total_bytes > 0.0).then(|| php_float((total_bytes - used).max(0.0))),
        "percentage": if total_bytes > 0.0 {
            php_float(((used / total_bytes) * 10_000.0).round().min(10_000.0) / 100.0)
        } else {
            json!(0)
        },
    })
}

/// A float as `json_encode` writes it, without a zero fraction.
fn php_float(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

fn directory_size(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };

    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => directory_size(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |metadata| metadata.len()),
            _ => 0,
        })
        .sum()
}
