// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::model::create;

use crate::models::{RegistrationRequest, User};
use crate::proprietary::models::{SsoRegistrationRequest, UserExternalIdentity};
use crate::proprietary::services::sso::resolver::subject_hash;

/// Links the SSO identity that requested the approved registration to its new account.
pub async fn link_approved(registration: &RegistrationRequest, user: &User) -> laravel::Result<()> {
    let Some(pending) = SsoRegistrationRequest::query()
        .filter(SsoRegistrationRequest::registration_request_id.eq(registration.id))
        .first()
        .await?
    else {
        return Ok(());
    };

    let subject: &str = &pending.external_subject;
    UserExternalIdentity::update_or_create(
        UserExternalIdentity::user_id.eq(&user.id)
            & UserExternalIdentity::identity_provider_id.eq(pending.identity_provider_id),
        create!(UserExternalIdentity {
            external_subject: subject,
            external_subject_hash: subject_hash(subject),
            email_snapshot: Some(user.email.clone()),
            ..
        }),
    )
    .await?;

    Ok(())
}
