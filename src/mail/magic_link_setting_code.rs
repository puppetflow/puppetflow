use laravel::mail::{Mailable, Message};
use laravel::view::{data, view};

use super::MailBranding;

pub struct MagicLinkSettingCode {
    pub pin: String,
    pub expires_in_minutes: i64,
    branding: MailBranding,
}

impl MagicLinkSettingCode {
    pub async fn new(pin: impl Into<String>, expires_in_minutes: i64) -> laravel::Result<Self> {
        Ok(Self {
            pin: pin.into(),
            expires_in_minutes,
            branding: MailBranding::current().await?,
        })
    }
}

impl Mailable for MagicLinkSettingCode {
    fn build(&self) -> laravel::Result<Message> {
        let data = data! {
            branding => self.branding.branding,
            logo_url => self.branding.logo_url,
            pin => self.pin,
            expires_in_minutes => self.expires_in_minutes,
        };

        Ok(Message::new()
            .subject(format!(
                "Confirm passwordless sign-in for {}: {}",
                self.branding.branding.name, self.pin
            ))
            .html(view("emails.magic-link-setting", data.clone()))
            .text(view("emails.magic-link-setting-text", data)))
    }
}
