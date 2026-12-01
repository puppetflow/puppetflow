// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::RegistrationRequest;
use crate::proprietary::models::IdentityProvider;
use crate::support::crypt::SafeEncrypted;

#[model(table = "sso_registration_requests")]
pub struct SsoRegistrationRequest {
    pub id: i64,
    pub registration_request_id: i64,
    pub identity_provider_id: i64,
    #[serde(skip)]
    pub external_subject: SafeEncrypted<String, false>,
    pub external_subject_hash: String,
    pub username: Option<String>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub registration_request: BelongsTo<RegistrationRequest>,
    #[belongs_to(foreign_key = "identity_provider_id")]
    pub provider: BelongsTo<IdentityProvider>,
}
