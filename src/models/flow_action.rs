use laravel::crypt::Encrypted;
use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Flow;
use crate::models::User;
use crate::proprietary::models::WorkspaceTeam;

#[model(table = "flow_actions")]
pub struct FlowAction {
    pub id: String,
    pub flow_id: String,
    pub user_id: String,
    #[column("type")]
    #[serde(rename = "type")]
    pub kind: String,
    pub label: String,
    #[serde(skip)]
    pub config: Option<Encrypted<serde_json::Value>>,
    #[default]
    pub is_active: bool,
    #[default]
    pub is_public: bool,
    #[default]
    pub fire_on_error: bool,
    pub last_triggered_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub export_artifacts_screenshots: Option<bool>,
    pub export_artifacts_downloads: Option<bool>,
    pub export_artifacts_recording: Option<bool>,
    #[default]
    pub scope: String,
    pub team_id: Option<String>,
    pub group: Option<String>,

    #[belongs_to]
    pub flow: BelongsTo<Flow>,
    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
}

impl FlowAction {
    pub const ID_PREFIX: &str = "act";
}
