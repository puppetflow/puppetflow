use laravel::crypt::Encrypted;
use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::User;
use crate::models::Workspace;
use crate::proprietary::models::WorkspaceTeam;

#[model(table = "workspace_proxies")]
pub struct WorkspaceProxy {
    pub id: i64,
    pub workspace_id: String,
    pub user_id: Option<String>,
    pub team_id: Option<String>,
    pub label: String,
    #[default]
    pub visibility: String,
    pub group: Option<String>,
    pub scheme: String,
    pub host: String,
    pub port: i16,
    #[serde(skip)]
    pub username: Option<Encrypted<String>>,
    #[serde(skip)]
    pub password: Option<Encrypted<String>>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub country_code: Option<String>,
    #[default]
    pub managed_by_env: bool,
    pub managed_key: Option<String>,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to(foreign_key = "user_id")]
    pub owner: BelongsTo<Option<User>>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
}
