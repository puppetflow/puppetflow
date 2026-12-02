use laravel::config::mail::{Mail, MailerConfig};
use laravel::config::{self, Env};
use laravel::mail::Address;

use crate::services::mail::SmtpSettings;

#[config::section]
fn mail(env: &Env) -> Mail {
    let mut mail = Mail::from_env(env);
    if env.get::<String>("MAIL_FROM_ADDRESS").is_none() || env.get::<String>("MAIL_FROM_NAME").is_none() {
        let address = env
            .get::<String>("MAIL_FROM_ADDRESS")
            .unwrap_or_else(|| "noreply@puppetflow.com".to_owned());
        let name = env
            .get::<String>("MAIL_FROM_NAME")
            .unwrap_or_else(|| "Puppetflow".to_owned());
        mail.from = Address::new(address).with_name(name);
    }

    mail.add_mailer(
        "smtp",
        MailerConfig::custom("smtp").settings(SmtpSettings::from_env(env)),
    )
    .add_mailer("array", MailerConfig::Log)
    .add_mailer("failover", MailerConfig::failover(["smtp", "log"]))
    .add_mailer("roundrobin", MailerConfig::failover(["ses", "postmark"]));

    mail
}
