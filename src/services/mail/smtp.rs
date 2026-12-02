use std::time::Duration;

use laravel::config::Env;
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use laravel::mail::{Email, SentMessage, Transport};
use lettre::address::Envelope;
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::transport::smtp::extension::ClientId;
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};

use crate::config::app::app_url_host;

/// Registers the `smtp` mail driver that the `smtp` mailer of the `mail` section uses.
pub struct SmtpServiceProvider;

impl ServiceProvider for SmtpServiceProvider {
    fn register(&self, app: &mut Registrar) {
        app.mail().extend("smtp", async |_, mailer| {
            let settings = mailer.settings::<SmtpSettings>()?.clone();

            SmtpTransport::new(&settings)
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpEncryption {
    /// Upgrades with STARTTLS when the server offers it.
    Opportunistic,
    /// Refuses to send unless the server upgrades with STARTTLS.
    StartTls,
    /// Connects over TLS from the start, as `smtps` does.
    Implicit,
    None,
}

#[derive(Clone)]
pub struct SmtpSettings {
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub encryption: SmtpEncryption,
    pub local_domain: String,
    pub timeout: Option<Duration>,
}

impl std::fmt::Debug for SmtpSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpSettings")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("encryption", &self.encryption)
            .field("local_domain", &self.local_domain)
            .finish_non_exhaustive()
    }
}

impl SmtpSettings {
    pub fn from_env(env: &Env) -> Self {
        let url = env
            .get::<String>("MAIL_URL")
            .filter(|url| !url.is_empty())
            .and_then(|url| MailUrl::parse(&url));
        let url = url.unwrap_or_default();

        let host = url
            .host
            .or_else(|| env.get("MAIL_HOST"))
            .unwrap_or_else(|| "127.0.0.1".to_owned());
        let port = url.port.or_else(|| env.get("MAIL_PORT")).unwrap_or(2525);
        let scheme = url
            .scheme
            .or_else(|| env.get::<String>("MAIL_SCHEME"))
            .filter(|scheme| !scheme.is_empty());
        let encryption = env
            .get::<String>("MAIL_ENCRYPTION")
            .filter(|encryption| !encryption.is_empty());

        Self {
            encryption: encryption_for(scheme.as_deref(), encryption.as_deref(), port),
            host,
            port,
            username: url
                .username
                .or_else(|| env.get("MAIL_USERNAME"))
                .filter(|value| !value.is_empty()),
            password: url
                .password
                .or_else(|| env.get("MAIL_PASSWORD"))
                .filter(|value| !value.is_empty()),
            local_domain: env.get("MAIL_EHLO_DOMAIN").unwrap_or_else(|| app_url_host(env)),
            timeout: env.get::<u64>("MAIL_TIMEOUT").map(Duration::from_secs),
        }
    }
}

fn encryption_for(scheme: Option<&str>, encryption: Option<&str>, port: u16) -> SmtpEncryption {
    match (
        scheme.map(str::to_ascii_lowercase).as_deref(),
        encryption.map(str::to_ascii_lowercase).as_deref(),
    ) {
        (Some("smtps"), _) | (_, Some("ssl" | "smtps")) => SmtpEncryption::Implicit,
        (_, Some("tls" | "starttls")) => SmtpEncryption::StartTls,
        (_, Some("none" | "null" | "false")) => SmtpEncryption::None,
        _ if port == 465 => SmtpEncryption::Implicit,
        _ => SmtpEncryption::Opportunistic,
    }
}

#[derive(Default)]
struct MailUrl {
    scheme: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    username: Option<String>,
    password: Option<String>,
}

impl MailUrl {
    fn parse(url: &str) -> Option<Self> {
        let (scheme, rest) = url.split_once("://")?;
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let (credentials, server) = match authority.rsplit_once('@') {
            Some((credentials, server)) => (Some(credentials), server),
            None => (None, authority),
        };
        let (username, password) = match credentials.map(|credentials| credentials.split_once(':')) {
            Some(Some((username, password))) => (Some(decode(username)), Some(decode(password))),
            Some(None) => (credentials.map(decode), None),
            None => (None, None),
        };
        let (host, port) = match server.rsplit_once(':') {
            Some((host, port)) if !host.ends_with(']') || server.starts_with('[') => (host, port.parse().ok()),
            _ => (server, None),
        };

        Some(Self {
            scheme: Some(scheme.to_owned()),
            host: Some(host.trim_start_matches('[').trim_end_matches(']').to_owned()).filter(|host| !host.is_empty()),
            port,
            username,
            password,
        })
    }
}

fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(byte) = value
                .get(index + 1..index + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            decoded.push(byte);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }

    String::from_utf8_lossy(&decoded).into_owned()
}

/// Delivers email to an SMTP server.
pub struct SmtpTransport {
    transport: AsyncSmtpTransport<Tokio1Executor>,
}

impl SmtpTransport {
    pub fn new(settings: &SmtpSettings) -> laravel::Result<Self> {
        let parameters = || TlsParameters::new(settings.host.clone());
        let tls = match settings.encryption {
            SmtpEncryption::Opportunistic => Tls::Opportunistic(parameters()?),
            SmtpEncryption::StartTls => Tls::Required(parameters()?),
            SmtpEncryption::Implicit => Tls::Wrapper(parameters()?),
            SmtpEncryption::None => Tls::None,
        };

        let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(settings.host.as_str())
            .port(settings.port)
            .tls(tls)
            .hello_name(ClientId::Domain(settings.local_domain.clone()));
        if settings.timeout.is_some() {
            builder = builder.timeout(settings.timeout);
        }
        if let Some(username) = &settings.username {
            builder = builder.credentials(Credentials::new(
                username.clone(),
                settings.password.clone().unwrap_or_default(),
            ));
        }

        Ok(Self {
            transport: builder.build(),
        })
    }
}

impl Transport for SmtpTransport {
    async fn send(&self, email: &Email) -> laravel::Result<SentMessage> {
        let recipients = email
            .to()
            .iter()
            .chain(email.cc())
            .chain(email.bcc())
            .map(|address| address.email().parse())
            .collect::<Result<Vec<lettre::Address>, _>>()?;
        let envelope = Envelope::new(Some(email.from().email().parse()?), recipients)?;
        let mime = email.to_mime().await?;

        self.transport.send_raw(&envelope, &mime).await?;

        Ok(SentMessage::new(email.id()))
    }
}
