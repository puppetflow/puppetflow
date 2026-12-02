// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use crate::support::{assoc, coerce};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LicenseFeatureFlagType {
    Bool,
    Int,
    String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LicenseFeatureFlagValue {
    Bool(bool),
    Int(i64),
    String(String),
}

pub type LicenseFeatureFlagMap = IndexMap<String, LicenseFeatureFlagValue>;

pub struct LicenseFeatureFlags;

impl LicenseFeatureFlags {
    pub const DEFINITIONS: [(&str, LicenseFeatureFlagType); 29] = [
        ("snippets_enabled", LicenseFeatureFlagType::Bool),
        ("variables_enabled", LicenseFeatureFlagType::Bool),
        ("run_metadata_search_enabled", LicenseFeatureFlagType::Bool),
        ("mcp_enabled", LicenseFeatureFlagType::Bool),
        ("private_libraries_enabled", LicenseFeatureFlagType::Bool),
        ("vaults_enabled", LicenseFeatureFlagType::Bool),
        ("messenger_enabled", LicenseFeatureFlagType::Bool),
        ("mailbox_enabled", LicenseFeatureFlagType::Bool),
        ("ai_enabled", LicenseFeatureFlagType::Bool),
        ("vcs_enabled", LicenseFeatureFlagType::Bool),
        ("recording_enabled", LicenseFeatureFlagType::Bool),
        ("live_view_enabled", LicenseFeatureFlagType::Bool),
        ("teams_enabled", LicenseFeatureFlagType::Bool),
        ("workspace_sharing_enabled", LicenseFeatureFlagType::Bool),
        ("two_factor_enforcement_enabled", LicenseFeatureFlagType::Bool),
        ("whitelabel_enabled", LicenseFeatureFlagType::Bool),
        ("sso_enabled", LicenseFeatureFlagType::Bool),
        ("github_stargazers", LicenseFeatureFlagType::Bool),
        ("workspace_limit", LicenseFeatureFlagType::Int),
        ("concurrent_runs_limit", LicenseFeatureFlagType::Int),
        ("maximum_retention_limit", LicenseFeatureFlagType::Int),
        ("maximum_timeout_seconds", LicenseFeatureFlagType::Int),
        ("maximum_retries_limit", LicenseFeatureFlagType::Int),
        ("cycle_epoch", LicenseFeatureFlagType::String),
        ("cycle_freq", LicenseFeatureFlagType::Int),
        ("cycle_runs_limit", LicenseFeatureFlagType::Int),
        ("instance_storage_limit_bytes", LicenseFeatureFlagType::Int),
        ("promote_disabled_features", LicenseFeatureFlagType::Bool),
        ("promote_disabled_features_reason", LicenseFeatureFlagType::String),
    ];

    /// Keeps the known flags that have a value, converted to their declared type.
    pub fn normalize(values: &Value) -> LicenseFeatureFlagMap {
        Self::DEFINITIONS
            .iter()
            .filter_map(|(key, kind)| {
                let value = coerce::array_get(values, key)?;
                if value.is_null() || value.as_str() == Some("") {
                    return None;
                }

                let normalized = match kind {
                    LicenseFeatureFlagType::Bool => LicenseFeatureFlagValue::Bool(coerce::to_bool(value)),
                    LicenseFeatureFlagType::Int => LicenseFeatureFlagValue::Int(coerce::to_int(value).unwrap_or(0)),
                    LicenseFeatureFlagType::String => LicenseFeatureFlagValue::String(
                        coerce::scalar_string(value)
                            .map(|text| coerce::trim(&text).to_owned())
                            .unwrap_or_default(),
                    ),
                };

                Some(((*key).to_owned(), normalized))
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LicenseFilePayload {
    #[serde(rename = "type")]
    pub kind: String,
    pub version: i64,
    pub issued_at: Option<String>,
    pub license_id: Option<String>,
    pub customer_id: Option<String>,
    pub plan: Option<String>,
    pub reference: Option<String>,
    pub grace_period_hours: Option<i64>,
    #[serde(rename = "sfc_enabled")]
    pub static_file_checksum_enabled: bool,
    #[serde(serialize_with = "serialize_flags")]
    pub feature_flags: LicenseFeatureFlagMap,
}

impl LicenseFilePayload {
    pub fn from_array(payload: &Value) -> Self {
        Self {
            kind: coerce::get_str(payload, "type").unwrap_or_default().to_owned(),
            version: coerce::get(payload, "version").and_then(coerce::to_int).unwrap_or(0),
            issued_at: string_or_null(payload, "issued_at"),
            license_id: string_or_null(payload, "license_id"),
            customer_id: string_or_null(payload, "customer_id"),
            plan: string_or_null(payload, "plan"),
            reference: string_or_null(payload, "reference"),
            grace_period_hours: coerce::get(payload, "grace_period_hours").and_then(coerce::to_int),
            static_file_checksum_enabled: sfc_enabled(payload),
            feature_flags: feature_flags(payload),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LicenseTokenPayload {
    pub status: Option<String>,
    pub plan: Option<String>,
    pub instance_id: Option<String>,
    pub expires_at: Option<String>,
    pub grace_expires_at: Option<String>,
    pub next_check_at: Option<String>,
    pub grace_period_hours: Option<i64>,
    pub nonce: Option<String>,
    #[serde(rename = "sfc")]
    pub static_file_checksum: Option<String>,
    #[serde(rename = "sfc_version")]
    pub static_file_checksum_version: Option<String>,
    #[serde(rename = "sfc_enabled")]
    pub static_file_checksum_enabled: bool,
    #[serde(serialize_with = "serialize_flags")]
    pub feature_flags: LicenseFeatureFlagMap,
}

impl LicenseTokenPayload {
    pub fn from_array(payload: &Value) -> Self {
        Self {
            status: string_or_null(payload, "status"),
            plan: string_or_null(payload, "plan"),
            instance_id: string_or_null(payload, "instance_id"),
            expires_at: string_or_null(payload, "expires_at"),
            grace_expires_at: string_or_null(payload, "grace_expires_at"),
            next_check_at: string_or_null(payload, "next_check_at"),
            grace_period_hours: coerce::get(payload, "grace_period_hours").and_then(coerce::to_int),
            nonce: string_or_null(payload, "nonce"),
            static_file_checksum: string_or_null(payload, "sfc"),
            static_file_checksum_version: string_or_null(payload, "sfc_version"),
            static_file_checksum_enabled: sfc_enabled(payload),
            feature_flags: feature_flags(payload),
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("Invalid signed license token.")]
pub struct InvalidSignedLicenseToken;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SignedLicenseToken {
    pub payload: String,
    pub signature: String,
}

impl SignedLicenseToken {
    pub fn from_array(value: &Value) -> Result<Self, InvalidSignedLicenseToken> {
        let payload = coerce::get_str(value, "payload").ok_or(InvalidSignedLicenseToken)?;
        let signature = coerce::get_str(value, "signature").ok_or(InvalidSignedLicenseToken)?;

        Ok(Self {
            payload: payload.to_owned(),
            signature: signature.to_owned(),
        })
    }
}

fn string_or_null(payload: &Value, key: &str) -> Option<String> {
    coerce::get_str(payload, key).map(str::to_owned)
}

fn sfc_enabled(payload: &Value) -> bool {
    coerce::array_get(payload, "sfc_enabled") == Some(&Value::Bool(true))
}

fn feature_flags(payload: &Value) -> LicenseFeatureFlagMap {
    coerce::get(payload, "feature_flags")
        .filter(|flags| coerce::is_array(flags))
        .map(LicenseFeatureFlags::normalize)
        .unwrap_or_default()
}

fn serialize_flags<S: Serializer>(flags: &LicenseFeatureFlagMap, serializer: S) -> Result<S::Ok, S::Error> {
    assoc::serialize(flags, serializer)
}
