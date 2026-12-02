use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Flow;
use crate::models::User;
use crate::proprietary::models::WorkspaceTeam;
use crate::support::json_column::JsonText;

#[model(table = "flow_triggers")]
pub struct FlowTrigger {
    pub id: String,
    pub flow_id: String,
    pub user_id: String,
    #[column("type")]
    #[serde(rename = "type")]
    pub kind: String,
    pub label: String,
    #[default]
    pub input_template: JsonText<Option<serde_json::Value>>,
    #[serde(skip)]
    #[default]
    pub config: JsonText<Option<serde_json::Value>>,
    #[default]
    pub is_active: bool,
    #[default]
    pub is_public: bool,
    #[serde(skip)]
    pub token: Option<String>,
    pub last_triggered_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub scope: String,
    pub team_id: Option<String>,
    pub group: Option<String>,
    pub proxy_mode: Option<String>,
    pub workspace_proxy_id: Option<i64>,

    #[belongs_to]
    pub flow: BelongsTo<Flow>,
    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
}

impl FlowTrigger {
    pub const ID_PREFIX: &str = "trig";
}
