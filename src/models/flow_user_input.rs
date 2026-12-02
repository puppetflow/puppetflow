use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Flow;
use crate::models::User;
use crate::support::json_column::JsonText;

#[model(table = "flow_user_inputs")]
pub struct FlowUserInput {
    pub id: i64,
    pub flow_id: String,
    pub user_id: String,
    #[default]
    pub input: JsonText<Option<serde_json::Value>>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub flow: BelongsTo<Flow>,
    #[belongs_to]
    pub user: BelongsTo<User>,
}
