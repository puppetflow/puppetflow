// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::User;
use crate::proprietary::models::IdentityProvider;

#[model(table = "user_external_identities")]
pub struct UserExternalIdentity {
    pub id: i64,
    pub user_id: String,
    pub identity_provider_id: i64,
    pub external_subject: String,
    pub external_subject_hash: String,
    pub email_snapshot: Option<String>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to(foreign_key = "identity_provider_id")]
    pub provider: BelongsTo<IdentityProvider>,
}
