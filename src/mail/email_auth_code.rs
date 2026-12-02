use laravel::mail::{Mailable, Message};
use laravel::view::{data, view};

use super::MailBranding;

pub struct EmailAuthCode {
    pub pin: String,
    pub magic_url: String,
    pub expires_in_minutes: i64,
    branding: MailBranding,
}

impl EmailAuthCode {
    pub async fn new(
        pin: impl Into<String>,
        magic_url: impl Into<String>,
        expires_in_minutes: i64,
    ) -> laravel::Result<Self> {
        Ok(Self {
            pin: pin.into(),
            magic_url: magic_url.into(),
            expires_in_minutes,
            branding: MailBranding::current().await?,
        })
    }
}

impl Mailable for EmailAuthCode {
    fn build(&self) -> laravel::Result<Message> {
        let data = data! {
            branding => self.branding.branding,
            logo_url => self.branding.logo_url,
            pin => self.pin,
            magic_url => self.magic_url,
            expires_in_minutes => self.expires_in_minutes,
        };

        Ok(Message::new()
            .subject(format!("Pin-Code {} from {}", self.pin, self.branding.branding.name))
            .html(view("emails.email-auth", data.clone()))
            .text(view("emails.email-auth-text", data)))
    }
}
