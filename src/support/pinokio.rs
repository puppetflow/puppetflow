use laravel::config::Section;

#[derive(Debug, Clone, Section)]
pub struct PinokioConfig {
    #[env("PINOKIO_ENABLED", default = true)]
    pub enabled: bool,
    #[env("PINOKIO_HOST", default = "localhost")]
    pub host: String,
    #[env("PINOKIO_PORT", default = "3000")]
    pub port: String,
    #[env("PINOKIO_TOKEN", default = "")]
    pub token: String,
    #[env("PINOKIO_SECURE", default = false)]
    pub secure: bool,
    #[env("BROWSER_DISABLE_WEB_SECURITY", default = false)]
    pub disable_web_security: bool,
}

impl PinokioConfig {
    pub fn current() -> Self {
        laravel::config().section::<Self>().clone()
    }

    /// The environment variables handed to the browser runner.
    pub fn to_env(&self) -> [(&'static str, String); 6] {
        let flag = |enabled: bool| if enabled { "true" } else { "false" }.to_owned();

        [
            ("PINOKIO_ENABLED", flag(self.enabled)),
            ("PINOKIO_HOST", self.host.clone()),
            ("PINOKIO_PORT", self.port.clone()),
            ("PINOKIO_TOKEN", self.token.clone()),
            ("PINOKIO_SECURE", flag(self.secure)),
            ("BROWSER_DISABLE_WEB_SECURITY", flag(self.disable_web_security)),
        ]
    }
}
