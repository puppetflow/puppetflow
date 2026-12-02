use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::InvalidInput;

use crate::models::RegistrationRequest;
use crate::support::identity_email;

pub const ORIGIN_PASSWORD: &str = "password";
pub const ORIGIN_EMAIL: &str = "email";
pub const ORIGIN_SSO: &str = "sso";

pub struct Submission<'a> {
    pub name: &'a str,
    pub email: &'a str,
    pub origin: &'a str,
    pub password: Option<String>,
    pub email_verified_at: Option<Timestamp>,
    pub existing: Option<RegistrationRequest>,
}

/// Records a request to join the instance for an administrator to approve, replacing any pending
/// request from the same address.
pub async fn submit(submission: Submission<'_>) -> laravel::Result<RegistrationRequest> {
    assert!(
        [ORIGIN_PASSWORD, ORIGIN_EMAIL, ORIGIN_SSO].contains(&submission.origin),
        "Unsupported registration request origin [{}].",
        submission.origin
    );

    let email = identity_email::normalize(submission.email);
    let existing = match submission.existing {
        Some(existing) => Some(existing),
        None => RegistrationRequest::first_where(RegistrationRequest::email.eq(&email)).await?,
    };

    if let Some(existing) = &existing
        && existing.origin != submission.origin
        && (existing.origin == ORIGIN_SSO || submission.origin == ORIGIN_SSO)
    {
        return Err(InvalidInput::new()
            .with("email", "A pending registration request already exists for this email.")
            .into());
    }

    let name = submission.name.trim().to_owned();
    let request = match existing {
        Some(mut request) => {
            update!(request {
                name,
                email,
                password: submission.password,
                email_verified_at: submission.email_verified_at,
                origin: submission.origin,
            })
            .await?;
            request
        }
        None => {
            create!(RegistrationRequest {
                name,
                email,
                password: submission.password,
                email_verified_at: submission.email_verified_at,
                origin: submission.origin,
            })
            .await?
        }
    };

    request.fresh().await?.or_abort(404)
}
