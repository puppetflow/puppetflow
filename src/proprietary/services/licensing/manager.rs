// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::config::license::License;
use crate::models::Setting;
use crate::proprietary::dto::licensing::{LicenseFeatureFlagMap, LicenseTokenPayload, SignedLicenseToken};
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::licensing::client::REQUEST_NONCE_KEY;
use crate::proprietary::services::licensing::errors::LicenseServerError;
use crate::proprietary::services::licensing::verifier::{self, ChecksumStatus};
use crate::proprietary::services::licensing::{client, file_store, importer, iso8601};

const TOKEN_SETTING: &str = "license.token";

const SFC_LOCK_SETTING: &str = "license.sfc_lock";

/// What the license page and API report about the current license.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum LicenseStatus {
    Inactive {
        active: bool,
        status: String,
        message: String,
    },
    Token {
        active: bool,
        status: String,
        plan: String,
        expires_at: Option<String>,
        grace_period_hours: Option<i64>,
        grace_expires_at: Option<String>,
        next_check_at: Option<String>,
    },
}

pub async fn activate() -> laravel::Result<LicenseTokenPayload> {
    let result = async {
        let payload = store_server_response(client::activate().await?).await?;
        lock_on_checksum_failure(&payload).await?;

        Ok(payload)
    }
    .await;
    sync_feature_flag_states().await;

    result
}

/// Every ping resynchronizes the flag-dependent resources, whether it succeeded or not.
pub async fn ping() -> laravel::Result<LicenseTokenPayload> {
    let result = async {
        let payload = match client::ping().await {
            Ok(response) => store_server_response(response).await?,
            Err(error) => {
                // A definitive rejection drops the token so the instance locks, whoever carried the ping.
                if error
                    .downcast_ref::<LicenseServerError>()
                    .is_some_and(LicenseServerError::is_definitive_rejection)
                {
                    forget_token().await?;
                }
                return Err(error);
            }
        };
        lock_on_checksum_failure(&payload).await?;

        Ok(payload)
    }
    .await;
    sync_feature_flag_states().await;

    result
}

/// A freshly issued token embeds the latest official checksum, so a failure at this point is definitive.
async fn lock_on_checksum_failure(payload: &LicenseTokenPayload) -> laravel::Result<()> {
    let status = verifier::static_file_checksum_status(payload, false).await?;
    if status.is_failure() {
        purge_for_checksum_failure(status).await?;
    }

    Ok(())
}

pub async fn deactivate() -> laravel::Result<()> {
    client::deactivate().await?;
    forget_token().await
}

pub async fn forget_token() -> laravel::Result<()> {
    Setting::set(TOKEN_SETTING, Some("")).await
}

pub async fn payload() -> laravel::Result<Option<LicenseTokenPayload>> {
    let Some(token) = token().await? else {
        return Ok(None);
    };

    Ok(verifier::verify(&token).await.ok())
}

pub async fn status() -> laravel::Result<LicenseStatus> {
    let Some(payload) = payload().await? else {
        if let Some(lock) = static_file_checksum_lock().await? {
            let message = lock
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("The application files failed the integrity check.");

            return Ok(LicenseStatus::Inactive {
                active: false,
                status: "locked".to_owned(),
                message: message.to_owned(),
            });
        }

        return Ok(LicenseStatus::Inactive {
            active: false,
            status: "missing".to_owned(),
            message: "No valid license token found.".to_owned(),
        });
    };

    Ok(LicenseStatus::Token {
        active: verifier::is_usable(&payload).await?,
        status: payload.status.clone().unwrap_or_else(|| "unknown".to_owned()),
        plan: payload.plan.clone().unwrap_or_else(|| "community".to_owned()),
        expires_at: payload.expires_at,
        grace_period_hours: payload.grace_period_hours,
        grace_expires_at: payload.grace_expires_at,
        next_check_at: payload.next_check_at,
    })
}

pub async fn ensure_usable() -> laravel::Result<bool> {
    let Some(payload) = payload().await? else {
        return Ok(false);
    };

    if verifier::static_file_checksum_status(&payload, false)
        .await?
        .is_failure()
    {
        return handle_static_file_checksum_failure(&payload).await;
    }
    if !verifier::is_usable(&payload).await? {
        return purge_if_grace_expired(&payload).await;
    }
    if !should_ping().await? {
        return Ok(true);
    }

    match ping().await {
        Ok(payload) => verifier::is_usable(&payload).await,
        // ping() already dropped the token on a definitive rejection.
        Err(error)
            if error
                .downcast_ref::<LicenseServerError>()
                .is_some_and(LicenseServerError::is_definitive_rejection) =>
        {
            Ok(false)
        }
        Err(_) => purge_if_grace_expired(&payload).await,
    }
}

/// Drops the token once its grace window is over; the license file stays so the instance
/// reactivates once the server is back.
async fn purge_if_grace_expired(payload: &LicenseTokenPayload) -> laravel::Result<bool> {
    if verifier::grace_expired(payload)? {
        forget_token().await?;
        return Ok(false);
    }

    verifier::is_usable(payload).await
}

/// Confirms a checksum failure with a fresh computation, then with a fresh token (a checksum may have
/// been registered since). A confirmed failure removes the license and records why.
async fn handle_static_file_checksum_failure(payload: &LicenseTokenPayload) -> laravel::Result<bool> {
    let status = verifier::static_file_checksum_status(payload, true).await?;
    if !status.is_failure() {
        return verifier::is_usable(payload).await;
    }

    match ping().await {
        Ok(payload) => verifier::is_usable(&payload).await,
        Err(_) => {
            purge_for_checksum_failure(status).await?;
            Ok(false)
        }
    }
}

async fn purge_for_checksum_failure(status: ChecksumStatus) -> laravel::Result<()> {
    let version = laravel::config()
        .section::<License>()
        .app_version
        .clone()
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| "unknown".to_owned());
    let message = if status == ChecksumStatus::Missing {
        format!(
            "No official file checksum is registered for version {version}. This build is not recognized by the license server, so the license was removed from this instance."
        )
    } else {
        format!(
            "The application files do not match the official checksum for version {version}. The installation appears to have been modified, so the license was removed from this instance."
        )
    };

    let lock = json!({
        "status": status.as_str(),
        "version": version,
        "message": message,
        "locked_at": iso8601(&laravel::now().timestamp()),
    });
    Setting::set(SFC_LOCK_SETTING, Some(&lock.to_string())).await?;

    // Best effort: local state is purged even when the server is unreachable.
    let _ = client::deactivate().await;

    forget_token().await?;
    file_store::forget().await?;
    importer::forget().await?;
    sync_feature_flag_states().await;

    Ok(())
}

pub async fn static_file_checksum_lock() -> laravel::Result<Option<Map<String, Value>>> {
    let Some(value) = Setting::value_of(SFC_LOCK_SETTING)
        .await?
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };

    Ok(match serde_json::from_str::<Value>(&value) {
        Ok(Value::Object(map)) if !map.is_empty() => Some(map),
        _ => None,
    })
}

pub async fn feature_flags() -> laravel::Result<LicenseFeatureFlagMap> {
    Ok(applicable_feature_flags().await?.unwrap_or_default())
}

/// `None` when no usable signed token applies; an empty map when a usable token grants nothing explicitly.
pub async fn applicable_feature_flags() -> laravel::Result<Option<LicenseFeatureFlagMap>> {
    let Some(payload) = payload().await? else {
        return Ok(None);
    };
    if !verifier::is_usable(&payload).await? {
        return Ok(None);
    }

    Ok(Some(payload.feature_flags))
}

pub async fn should_ping() -> laravel::Result<bool> {
    let Some(payload) = payload().await? else {
        return file_store::has().await;
    };

    Ok(match &payload.next_check_at {
        Some(next_check_at) => verifier::parse_time(next_check_at)? < laravel::now().timestamp(),
        None => true,
    })
}

async fn store_server_response(response: Map<String, Value>) -> laravel::Result<LicenseTokenPayload> {
    let invalid = || laravel::Error::msg("License server returned an invalid response.");
    let token_data = response
        .get("license")
        .filter(|data| matches!(data, Value::Object(map) if !map.is_empty()));
    let token = SignedLicenseToken::from_array(token_data.ok_or_else(invalid)?).map_err(|_| invalid())?;

    let payload = verifier::verify(&token).await?;
    if let Some(nonce) = response.get(REQUEST_NONCE_KEY)
        && payload.nonce.as_deref() != nonce.as_str()
    {
        return Err(laravel::Error::msg("License server returned an invalid nonce."));
    }

    Setting::set(TOKEN_SETTING, Some(&serde_json::to_string(&token)?)).await?;

    // A fresh token passing the integrity check lifts a previous lock; a failing one relocks on the next request.
    if !verifier::fails_static_file_checksum(&payload, false).await? {
        Setting::set(SFC_LOCK_SETTING, Some("")).await?;
    }

    deploy_license_file(&response).await;

    Ok(payload)
}

/// The server pushes a fresh license file when the one used to authenticate became stale. A failed
/// deployment never breaks the ping that carried it; the next ping retries.
async fn deploy_license_file(response: &Map<String, Value>) {
    let Some(content) = response
        .get("deploy_license_file")
        .and_then(Value::as_str)
        .filter(|content| !content.is_empty())
    else {
        return;
    };

    let _ = importer::deploy(content).await;
}

async fn sync_feature_flag_states() {
    if let Err(error) = feature_flags::sync_stale_states().await {
        tracing::warn!(%error, "unable to sync feature flag states");
    }
}

async fn token() -> laravel::Result<Option<SignedLicenseToken>> {
    let Some(value) = Setting::value_of(TOKEN_SETTING)
        .await?
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };

    Ok(match serde_json::from_str::<Value>(&value) {
        Ok(decoded @ Value::Object(_)) => SignedLicenseToken::from_array(&decoded).ok(),
        _ => None,
    })
}
