use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Flow;
use crate::models::User;

#[model(table = "flow_versions")]
pub struct FlowVersion {
    pub id: i64,
    pub flow_id: String,
    pub version: i32,
    pub code: Option<String>,
    pub nodal_graph: Option<serde_json::Value>,
    #[default]
    pub flow_type: String,
    pub published_by: Option<String>,
    pub published_at: Timestamp,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub flow: BelongsTo<Flow>,
    #[belongs_to(foreign_key = "published_by")]
    pub publisher: BelongsTo<Option<User>>,
}
