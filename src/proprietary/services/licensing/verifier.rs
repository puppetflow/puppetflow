// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

use crate::config::license::License;
use crate::proprietary::dto::licensing::{LicenseTokenPayload, SignedLicenseToken};
use crate::proprietary::services::licensing::{checksum, instance_id, public_key};
use crate::services::storage::filesystem::constant_time_eq;
use crate::support::coerce;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChecksumStatus {
    Ok,
    /// The token was issued for another version, typically right after an upgrade.
    StaleToken,
    /// No official checksum is registered for the version this instance reported.
    Missing,
    /// The local files diverge from the official release checksum.
    Mismatch,
}

impl ChecksumStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::StaleToken => "stale_token",
            Self::Missing => "missing",
            Self::Mismatch => "mismatch",
        }
    }

    pub fn is_failure(self) -> bool {
        matches!(self, Self::Missing | Self::Mismatch)
    }
}

pub async fn verify(token: &SignedLicenseToken) -> laravel::Result<LicenseTokenPayload> {
    match public_key::verify_detached(&token.signature, &token.payload)? {
        None => return Err(laravel::Error::msg("Invalid license signature format.")),
        Some(false) => return Err(laravel::Error::msg("Invalid license signature.")),
        Some(true) => {}
    }

    let decoded: Value = serde_json::from_str(&token.payload)?;
    if !coerce::is_array(&decoded) || coerce::is_list(&decoded) {
        return Err(laravel::Error::msg("Invalid license payload."));
    }

    let payload = LicenseTokenPayload::from_array(&decoded);
    if payload.instance_id.as_deref() != Some(instance_id::get().await?.as_str()) {
        return Err(laravel::Error::msg("License is not valid for this instance."));
    }

    Ok(payload)
}

pub async fn is_usable(payload: &LicenseTokenPayload) -> laravel::Result<bool> {
    if payload.status.as_deref() != Some("active") || fails_static_file_checksum(payload, false).await? {
        return Ok(false);
    }

    let now = laravel::now().timestamp();
    Ok(grace_deadline(payload)?.is_some_and(|deadline| deadline > now))
}

/// Whether the token expired and its grace window is over, as opposed to being unusable for another reason.
pub fn grace_expired(payload: &LicenseTokenPayload) -> laravel::Result<bool> {
    let now = laravel::now().timestamp();

    Ok(grace_deadline(payload)?.is_none_or(|deadline| deadline < now))
}

fn grace_deadline(payload: &LicenseTokenPayload) -> laravel::Result<Option<Timestamp>> {
    if let Some(grace_expires_at) = &payload.grace_expires_at {
        return Ok(Some(parse_time(grace_expires_at)?));
    }
    let Some(expires_at) = &payload.expires_at else {
        return Ok(None);
    };

    Ok(Some(
        parse_time(expires_at)? + payload.grace_period_hours.unwrap_or(0).hours(),
    ))
}

/// Parses an ISO 8601 date, reading a date or date-time without offset as UTC.
pub(crate) fn parse_time(value: &str) -> laravel::Result<Timestamp> {
    let value = value.trim();
    let candidates = [
        value.to_owned(),
        format!("{}Z", value.replacen(' ', "T", 1)),
        format!("{value}T00:00:00Z"),
    ];

    candidates
        .iter()
        .find_map(|candidate| candidate.parse::<Timestamp>().ok())
        .ok_or_else(|| laravel::Error::msg(format!("Invalid license date {value}.")))
}

/// The token embeds the official checksum of the version reported at activation. Fail-closed: a missing
/// checksum or a divergence makes the license unusable, except for a token issued for another version.
pub async fn static_file_checksum_status(
    payload: &LicenseTokenPayload,
    fresh: bool,
) -> laravel::Result<ChecksumStatus> {
    if !payload.static_file_checksum_enabled {
        return Ok(ChecksumStatus::Ok);
    }

    let (Some(expected), Some(version)) = (
        payload
            .static_file_checksum
            .as_deref()
            .filter(|value| !value.is_empty()),
        payload
            .static_file_checksum_version
            .as_deref()
            .filter(|value| !value.is_empty()),
    ) else {
        return Ok(ChecksumStatus::Missing);
    };

    let current_version = laravel::config()
        .section::<License>()
        .app_version
        .clone()
        .unwrap_or_default();
    if current_version.is_empty() || version != current_version {
        return Ok(ChecksumStatus::StaleToken);
    }

    let actual = if fresh {
        checksum::fresh().await?
    } else {
        checksum::cached().await?
    };

    Ok(if constant_time_eq(expected, &actual) {
        ChecksumStatus::Ok
    } else {
        ChecksumStatus::Mismatch
    })
}

pub async fn fails_static_file_checksum(payload: &LicenseTokenPayload, fresh: bool) -> laravel::Result<bool> {
    Ok(static_file_checksum_status(payload, fresh).await?.is_failure())
}
