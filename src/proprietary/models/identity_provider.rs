// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::model::model;
use laravel::time::Timestamp;

use crate::support::crypt::SafeEncrypted;

#[model(table = "identity_providers")]
pub struct IdentityProvider {
    pub id: i64,
    #[column("type")]
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    #[serde(skip)]
    pub config: SafeEncrypted<serde_json::Value, false>,
    #[default]
    pub is_enabled: bool,
    #[default]
    pub jit_enabled: bool,
    pub validated_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}
