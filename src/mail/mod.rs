mod email_auth_code;
mod magic_link_setting_code;
mod workspace_invitation;

pub use email_auth_code::EmailAuthCode;
pub use magic_link_setting_code::MagicLinkSettingCode;
pub use workspace_invitation::WorkspaceInvitationMail;

use serde::Serialize;

use crate::services::branding::{self, Branding};

/// The branding every email renders with, with the logo as an absolute URL.
#[derive(Clone, Debug, Serialize)]
pub struct MailBranding {
    pub branding: Branding,
    pub logo_url: String,
}

impl MailBranding {
    pub async fn current() -> laravel::Result<Self> {
        let branding = branding::current().await?;
        let logo_url = laravel::url::to(&branding.logo_url);

        Ok(Self { branding, logo_url })
    }
}
