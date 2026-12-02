use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::SnippetVersion;
use crate::models::User;
use crate::proprietary::models::WorkspaceTeam;
use crate::support::json_column::JsonText;

#[model(table = "snippets")]
pub struct Snippet {
    pub id: String,
    pub workspace_id: String,
    pub user_id: Option<String>,
    pub label: String,
    pub description: Option<String>,
    #[default]
    pub code: String,
    #[default]
    pub scope: String,
    pub team_id: Option<String>,
    #[default]
    pub is_active: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub args: Option<String>,
    pub group: Option<String>,
    pub library_external_id: Option<i64>,
    pub library_external_key: Option<String>,
    pub library_namespace: Option<String>,
    pub library_reference: Option<String>,
    pub library_source_path: Option<String>,
    pub library_source_sha: Option<String>,
    pub library_source_url: Option<String>,
    pub library_imported_at: Option<Timestamp>,
    #[default]
    pub stale: bool,
    #[default]
    pub snippet_type: String,
    #[default]
    pub nodal_graph: JsonText<Option<serde_json::Value>>,
    pub content_updated_at: Option<Timestamp>,
    pub published_version_id: Option<i64>,

    #[belongs_to]
    pub user: BelongsTo<Option<User>>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
    #[belongs_to]
    pub published_version: BelongsTo<Option<SnippetVersion>>,
}

impl Snippet {
    pub const ID_PREFIX: &str = "snip";
}
