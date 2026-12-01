use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::User;

#[model(table = "api_keys")]
pub struct ApiKey {
    pub id: i64,
    pub user_id: String,
    pub name: String,
    pub key: String,
    pub last_used_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub key_preview: Option<String>,

    #[belongs_to]
    pub user: BelongsTo<User>,
}
