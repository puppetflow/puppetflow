// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Flow;
use crate::models::Integration;

#[model(table = "flow_repository_links")]
pub struct FlowRepositoryLink {
    pub id: i64,
    pub flow_id: String,
    pub integration_id: Option<String>,
    #[default]
    pub repo_full_name: String,
    #[default]
    pub branch: String,
    #[default]
    pub file_path: String,
    #[default]
    pub sync_trigger: String,
    pub last_synced_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub flow: BelongsTo<Flow>,
    #[belongs_to]
    pub integration: BelongsTo<Option<Integration>>,
}
