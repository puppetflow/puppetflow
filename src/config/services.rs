use laravel::config::{Env, Section};

#[derive(Debug, Clone, Section)]
pub struct Sentry {
    #[env("SENTRY_DSN")]
    pub dsn: Option<String>,
}

#[derive(Debug, Clone, Section)]
pub struct Postmark {
    #[env("POSTMARK_API_KEY")]
    pub key: Option<String>,
}

#[derive(Debug, Clone, Section)]
pub struct Resend {
    #[env("RESEND_API_KEY")]
    pub key: Option<String>,
}

#[derive(Debug, Clone, Section)]
pub struct Ses {
    #[env("AWS_ACCESS_KEY_ID")]
    pub key: Option<String>,
    #[env("AWS_SECRET_ACCESS_KEY")]
    pub secret: Option<String>,
    #[env("AWS_DEFAULT_REGION", default = "us-east-1")]
    pub region: String,
}

#[derive(Debug, Clone, Section)]
pub struct SocialAuth {
    #[env("SOCIALITE_ENABLED", default = false)]
    pub enabled: bool,
}

#[derive(Debug, Clone, Default)]
pub struct OAuthProvider {
    pub enabled: bool,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub redirect: Option<String>,
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone, Section)]
pub struct Socialite {
    #[env(with = google)]
    pub google: OAuthProvider,
    #[env(with = github)]
    pub github: OAuthProvider,
}

fn google(env: &Env) -> Option<OAuthProvider> {
    Some(oauth_provider(env, "GOOGLE", Vec::new()))
}

fn github(env: &Env) -> Option<OAuthProvider> {
    Some(oauth_provider(
        env,
        "GITHUB",
        vec!["read:user".to_owned(), "user:email".to_owned()],
    ))
}

fn oauth_provider(env: &Env, name: &str, scopes: Vec<String>) -> OAuthProvider {
    OAuthProvider {
        enabled: env.get(&format!("SOCIALITE_{name}_ENABLED")).unwrap_or(true),
        client_id: env.get(&format!("SOCIALITE_{name}_CLIENT_ID")),
        client_secret: env.get(&format!("SOCIALITE_{name}_CLIENT_SECRET")),
        redirect: env.get(&format!("SOCIALITE_{name}_REDIRECT_URI")),
        scopes,
    }
}

#[derive(Debug, Clone, Section)]
pub struct SlackNotifications {
    #[env("SLACK_BOT_USER_OAUTH_TOKEN")]
    pub bot_user_oauth_token: Option<String>,
    #[env("SLACK_BOT_USER_DEFAULT_CHANNEL")]
    pub channel: Option<String>,
}

#[derive(Debug, Clone, Section)]
pub struct Pinokio {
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
}

#[derive(Debug, Clone, Section)]
pub struct Browser {
    #[env("BROWSER_DISABLE_WEB_SECURITY", default = false)]
    pub disable_web_security: bool,
    #[env("BROWSER_USER_AGENT", default = "")]
    pub user_agent: String,
    #[env("BROWSER_LANGUAGE", default = "")]
    pub language: String,
    #[env("BROWSER_TIMEZONE", default = "")]
    pub timezone: String,
    #[env("BROWSER_IDENTITY_LOG", default = true)]
    pub identity_log: bool,
    #[env("BROWSER_HIDE_CDP", default = true)]
    pub hide_cdp: bool,
}

#[derive(Clone, Section)]
pub struct BrowserStream {
    #[env("BROWSER_STREAM_INTERNAL_URL", default = "http://localhost:6080")]
    pub internal_url: String,
    #[env("BROWSER_STREAM_INTERNAL_PORT", default = "6080")]
    pub internal_port: String,
    #[env("BROWSER_STREAM_PUBLIC_URL", default = "http://localhost:6080")]
    pub public_url: String,
    #[env("BROWSER_STREAM_SECRET")]
    pub secret: Option<String>,
    #[env("BROWSER_STREAM_TOKEN_TTL", default = 60)]
    pub token_ttl: i64,
    #[env("BROWSER_STREAM_MAX_TOKEN_TTL", default = 300)]
    pub max_token_ttl: i64,
    #[env("BROWSER_STREAM_PRODUCER_TOKEN_TTL", default = 300)]
    pub producer_token_ttl: i64,
    #[env("BROWSER_STREAM_PRODUCER_MAX_TOKEN_TTL", default = 10_000_029)]
    pub producer_max_token_ttl: i64,
}

impl std::fmt::Debug for BrowserStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserStream")
            .field("internal_url", &self.internal_url)
            .field("public_url", &self.public_url)
            .finish_non_exhaustive()
    }
}
