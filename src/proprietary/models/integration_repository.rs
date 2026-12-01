// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Integration;

#[model(table = "integration_repositories")]
pub struct IntegrationRepository {
    pub id: i64,
    pub integration_id: String,
    pub external_id: String,
    pub name: String,
    pub full_name: String,
    #[default]
    pub default_branch: String,
    pub url: Option<String>,
    pub metadata: Option<serde_json::Value>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub integration: BelongsTo<Integration>,
}
