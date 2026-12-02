use serde::Serialize;

use crate::proprietary::services::whitelabel;

pub const DEFAULT_ACCENT_COLOR: &str = "#48C591";

pub const DEFAULT_LOGO_URL: &str = "/img/logo/logo.png";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Branding {
    pub name: String,
    pub logo_url: String,
    pub accent_color: String,
    pub customized: bool,
}

/// The instance branding, customized by the whitelabel settings when the feature is enabled.
pub async fn current() -> laravel::Result<Branding> {
    whitelabel::current(defaults()).await
}

pub fn defaults() -> Branding {
    Branding {
        name: laravel::config().app.name.clone(),
        logo_url: DEFAULT_LOGO_URL.to_owned(),
        accent_color: DEFAULT_ACCENT_COLOR.to_owned(),
        customized: false,
    }
}
