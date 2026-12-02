use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::MediaFolder;
use crate::models::StoredUpload;
use crate::models::User;
use crate::models::Workspace;
use crate::proprietary::models::WorkspaceTeam;
use crate::support::json_column::JsonText;

#[model(table = "media_assets")]
pub struct MediaAsset {
    pub id: String,
    pub workspace_id: String,
    pub user_id: String,
    pub team_id: Option<String>,
    pub folder_id: Option<String>,
    pub stored_upload_id: i64,
    pub name: String,
    pub original_filename: String,
    pub description: Option<String>,
    pub alt_text: Option<String>,
    #[default]
    pub tags: JsonText<Option<serde_json::Value>>,
    #[default]
    pub visibility: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub thumbnail_stored_upload_id: Option<i64>,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
    #[belongs_to]
    pub folder: BelongsTo<Option<MediaFolder>>,
    #[belongs_to]
    pub stored_upload: BelongsTo<StoredUpload>,
    #[belongs_to]
    pub thumbnail_stored_upload: BelongsTo<Option<StoredUpload>>,
}

impl MediaAsset {
    pub const ID_PREFIX: &str = "media";
}
