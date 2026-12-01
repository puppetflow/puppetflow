use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Flow;
use crate::models::User;
use crate::support::crypt::SafeEncrypted;

#[model(table = "flow_user_cookie_jars")]
pub struct FlowUserCookieJar {
    pub id: i64,
    pub flow_id: String,
    pub user_id: String,
    pub jar_name: String,
    #[serde(skip)]
    pub cookies: SafeEncrypted<serde_json::Value, false>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub flow: BelongsTo<Flow>,
    #[belongs_to]
    pub user: BelongsTo<User>,
}
