// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::io::{Cursor, Read};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::models::Setting;
use crate::proprietary::dto::licensing::{LicenseFeatureFlagMap, LicenseFilePayload, SignedLicenseToken};
use crate::proprietary::services::licensing::{file_store, iso8601, public_key, verifier};
use crate::support::{assoc, coerce};

const FILE_SETTING: &str = "license.file";

// Operators commonly use either spelling.
const DEFAULT_FILENAMES: [&str; 2] = ["puppetflow.license", "puppetflow.licence"];

// A license file is a few hundred bytes; anything larger inside an archive is not one.
const MAX_LICENSE_FILE_BYTES: u64 = 64 * 1024;

pub async fn forget() -> laravel::Result<()> {
    Setting::set(FILE_SETTING, Some("")).await
}

/// Imports a license file, or the zip archive the license server hands out with it.
pub async fn import(content: &[u8]) -> laravel::Result<LicenseFilePayload> {
    let content = extract_from_archive_if_needed(content)?;
    let payload = verify(&content)?;

    file_store::set(&content).await?;
    Setting::set(FILE_SETTING, Some(&serde_json::to_string(&stored_metadata(&payload))?)).await?;

    Ok(payload)
}

/// Installs a license file pushed by the license server, refusing files that aren't strictly newer
/// so neither a forged file nor a downgrade can be deployed.
pub async fn deploy(content: &str) -> laravel::Result<Option<LicenseFilePayload>> {
    let payload = verify(content)?;

    let Some(new_issued_at) = payload.issued_at.as_deref().filter(|issued_at| !issued_at.is_empty()) else {
        return Ok(None);
    };
    let current_issued_at = metadata()
        .await?
        .and_then(|metadata| metadata.get("issued_at").and_then(Value::as_str).map(str::to_owned))
        .filter(|issued_at| !issued_at.is_empty());
    if let Some(current_issued_at) = current_issued_at
        && verifier::parse_time(new_issued_at)? <= verifier::parse_time(&current_issued_at)?
    {
        return Ok(None);
    }

    import(content.as_bytes()).await?;

    Ok(Some(payload))
}

pub async fn metadata() -> laravel::Result<Option<Map<String, Value>>> {
    let Some(value) = Setting::value_of(FILE_SETTING).await?.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };

    Ok(match serde_json::from_str::<Value>(&value) {
        Ok(Value::Object(map)) if !map.is_empty() => Some(map),
        _ => None,
    })
}

fn extract_from_archive_if_needed(content: &[u8]) -> laravel::Result<String> {
    if !content.starts_with(b"PK\x03\x04") {
        return Ok(String::from_utf8_lossy(content).into_owned());
    }

    let mut archive = zip::ZipArchive::new(Cursor::new(content))
        .map_err(|_| laravel::Error::msg("The uploaded archive could not be opened."))?;
    let index = find_license_entry(&mut archive)
        .ok_or_else(|| laravel::Error::msg("The uploaded archive does not contain a puppetflow.license file."))?;

    let mut extracted = Vec::new();
    archive
        .by_index(index)
        .ok()
        .and_then(|entry| entry.take(MAX_LICENSE_FILE_BYTES).read_to_end(&mut extracted).ok())
        .filter(|_| !extracted.is_empty())
        .ok_or_else(|| laravel::Error::msg("The license file inside the archive could not be read."))?;

    Ok(String::from_utf8_lossy(&extracted).into_owned())
}

fn find_license_entry(archive: &mut zip::ZipArchive<Cursor<&[u8]>>) -> Option<usize> {
    let mut fallback = None;

    for index in 0..archive.len() {
        let Some(name) = archive
            .name_for_index(index)
            .and_then(Result::ok)
            .map(|name| name.into_owned())
        else {
            continue;
        };
        if name.is_empty() || name.ends_with('/') || name.contains("__MACOSX") {
            continue;
        }

        let basename = name.rsplit('/').next().unwrap_or(&name).to_lowercase();
        if DEFAULT_FILENAMES.contains(&basename.as_str()) {
            return Some(index);
        }
        if fallback.is_none() && (basename.ends_with(".license") || basename.ends_with(".licence")) {
            fallback = Some(index);
        }
    }

    fallback
}

fn verify(content: &str) -> laravel::Result<LicenseFilePayload> {
    let decoded = STANDARD
        .decode(content.trim())
        .map_err(|_| laravel::Error::msg("License file is not valid base64."))?;

    let envelope: Value = serde_json::from_slice(&decoded)?;
    if !coerce::is_array(&envelope)
        || coerce::is_list(&envelope)
        || coerce::get(&envelope, "payload").is_none()
        || coerce::get(&envelope, "signature").is_none()
    {
        return Err(laravel::Error::msg("License file has an invalid format."));
    }

    let token = SignedLicenseToken::from_array(&envelope)?;
    match public_key::verify_detached(&token.signature, &token.payload)? {
        None => return Err(laravel::Error::msg("License file signature has an invalid format.")),
        Some(false) => return Err(laravel::Error::msg("License file signature is invalid.")),
        Some(true) => {}
    }

    let decoded_payload: Value = serde_json::from_str(&token.payload)?;
    if !coerce::is_array(&decoded_payload) || coerce::is_list(&decoded_payload) {
        return Err(laravel::Error::msg("License file payload is not supported."));
    }

    let payload = LicenseFilePayload::from_array(&decoded_payload);
    if payload.kind != "puppetflow-license" || payload.version != 1 {
        return Err(laravel::Error::msg("License file payload is not supported."));
    }

    Ok(payload)
}

#[derive(Serialize)]
struct StoredMetadata<'a> {
    imported_at: String,
    issued_at: &'a Option<String>,
    license_id: &'a Option<String>,
    customer_id: &'a Option<String>,
    plan: &'a Option<String>,
    reference: &'a Option<String>,
    grace_period_hours: Option<i64>,
    sfc_enabled: bool,
    #[serde(serialize_with = "assoc::serialize")]
    feature_flags: LicenseFeatureFlagMap,
}

fn stored_metadata(payload: &LicenseFilePayload) -> StoredMetadata<'_> {
    StoredMetadata {
        imported_at: iso8601(&laravel::now().timestamp()),
        issued_at: &payload.issued_at,
        license_id: &payload.license_id,
        customer_id: &payload.customer_id,
        plan: &payload.plan,
        reference: &payload.reference,
        grace_period_hours: payload.grace_period_hours,
        sfc_enabled: payload.static_file_checksum_enabled,
        feature_flags: payload.feature_flags.clone(),
    }
}
