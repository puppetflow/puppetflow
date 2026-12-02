use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Snippet;
use crate::models::User;
use crate::support::json_column::JsonText;

#[model(table = "snippet_versions")]
pub struct SnippetVersion {
    pub id: i64,
    pub snippet_id: String,
    pub version: i32,
    pub args: Option<String>,
    pub code: Option<String>,
    #[default]
    pub snippet_type: String,
    #[default]
    pub nodal_graph: JsonText<Option<serde_json::Value>>,
    pub published_by: Option<String>,
    pub published_at: Timestamp,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub snippet: BelongsTo<Snippet>,
    #[belongs_to(foreign_key = "published_by")]
    pub publisher: BelongsTo<Option<User>>,
}
