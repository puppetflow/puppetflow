use hmac::{Hmac, KeyInit, Mac};
use laravel::db;
use laravel::mail;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::InvalidInput;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::config::auth::AuthSettings;
use crate::mail::EmailAuthCode;
use crate::models::EmailAuthChallenge;
use crate::support::identity_email;

pub const EXPIRES_IN_MINUTES: i64 = 10;
pub const MAX_ATTEMPTS: i16 = 5;

/// Emails a sign-in code and link to `email`, retiring every pending challenge for the address.
pub async fn issue(
    email: &str,
    intent: &str,
    context: Map<String, Value>,
    ip_address: Option<&str>,
) -> laravel::Result<EmailAuthChallenge> {
    let email = identity_email::normalize(email);
    let email_rate_key = format!("email-auth:send:{}", sha256_hex(&email));
    let ip_rate_key = format!("email-auth:send-ip:{}", sha256_hex(ip_address.unwrap_or_default()));
    let email_limit = Limit::per(5, 600.seconds());
    let ip_limit = Limit::per(20, 600.seconds());

    let email_check = rate_limit::check(&email_rate_key, email_limit).await?;
    let ip_check = rate_limit::check(&ip_rate_key, ip_limit).await?;
    if email_check.is_err() || ip_check.is_err() {
        let retry_after = [email_check.err(), ip_check.err()]
            .into_iter()
            .flatten()
            .map(|error| error.retry_after().as_secs() as i64)
            .max()
            .unwrap_or(1);

        return Err(invalid("email", retry_message(retry_after)));
    }

    let latest = EmailAuthChallenge::query()
        .filter(EmailAuthChallenge::email.eq(&email))
        .order_by(EmailAuthChallenge::last_sent_at.desc())
        .first()
        .await?;
    let resend_after = resend_after_seconds();
    let now = laravel::now().timestamp().as_second();
    if let Some(latest) = latest
        && latest.last_sent_at.as_second() > now - resend_after
    {
        let retry_after = (latest.last_sent_at.as_second() + resend_after - now).max(1);
        return Err(invalid("email", retry_message(retry_after)));
    }

    rate_limit::hit(&email_rate_key, email_limit).await?;
    rate_limit::hit(&ip_rate_key, ip_limit).await?;

    let pin = random_pin().to_string();
    let token = laravel::str::random(64);
    let challenge = store(&email, intent, context, &pin, &token, ip_address).await?;

    let magic_url = magic_url(&challenge, &token)?;
    let sent = async {
        let mail = EmailAuthCode::new(&pin, magic_url, EXPIRES_IN_MINUTES).await?;
        mail::to(email.as_str()).send(mail).await
    }
    .await;
    if let Err(error) = sent {
        let mut challenge = challenge;
        update!(challenge {
            consumed_at: Some(laravel::now().timestamp())
        })
        .await?;
        return Err(error);
    }

    Ok(challenge)
}

/// A single-use sign-in link that isn't mailed, for handing an already verified user into a
/// session. Returns the challenge and its link.
pub async fn issue_link(email: &str, mut context: Map<String, Value>) -> laravel::Result<(EmailAuthChallenge, String)> {
    let email = identity_email::normalize(email);
    let token = laravel::str::random(64);
    context.insert("remember".into(), Value::Bool(true));

    let challenge = store(&email, "login", context, &laravel::str::random(64), &token, None).await?;
    let url = magic_url(&challenge, &token)?;

    Ok((challenge, url))
}

pub async fn consume_pin(challenge: &EmailAuthChallenge, pin: &str) -> laravel::Result<EmailAuthChallenge> {
    consume(challenge, &digest(pin), |challenge| &challenge.pin_hash).await
}

pub async fn consume_token(challenge: &EmailAuthChallenge, token: &str) -> laravel::Result<EmailAuthChallenge> {
    consume(challenge, &digest(token), |challenge| &challenge.token_hash).await
}

pub fn resend_after_seconds() -> i64 {
    laravel::config().section::<AuthSettings>().resend_after_seconds()
}

async fn store(
    email: &str,
    intent: &str,
    context: Map<String, Value>,
    pin: &str,
    token: &str,
    ip_address: Option<&str>,
) -> laravel::Result<EmailAuthChallenge> {
    db::transaction(async |_| {
        let now = laravel::now().timestamp();
        update!(EmailAuthChallenge::query().filter(
            EmailAuthChallenge::email.eq(email) & EmailAuthChallenge::consumed_at.is_null()
        ) {
            consumed_at: Some(now),
        })
        .await?;

        create!(EmailAuthChallenge {
            email,
            intent,
            context: Some(Value::Object(context.clone())),
            pin_hash: digest(pin),
            token_hash: digest(token),
            ip_address: ip_address.map(str::to_owned),
            expires_at: now + EXPIRES_IN_MINUTES.minutes(),
            last_sent_at: now,
        })
        .await
    })
    .await
}

fn magic_url(challenge: &EmailAuthChallenge, token: &str) -> laravel::Result<String> {
    Ok(laravel::url::to(&format!(
        "/auth/email/magic/{}/{}",
        challenge.id,
        urlencoding::encode(token)
    )))
}

enum Consumed {
    Expired,
    Invalid,
    Valid(EmailAuthChallenge),
}

async fn consume(
    challenge: &EmailAuthChallenge,
    digest: &str,
    column: fn(&EmailAuthChallenge) -> &String,
) -> laravel::Result<EmailAuthChallenge> {
    let result = db::transaction(async |_| {
        let locked = EmailAuthChallenge::query()
            .filter(EmailAuthChallenge::id.eq(challenge.id))
            .lock_for_update()
            .first()
            .await?;
        let now = laravel::now().timestamp();
        let Some(mut locked) = locked.filter(|locked| locked.consumed_at.is_none() && locked.expires_at > now) else {
            return Ok(Consumed::Expired);
        };

        if locked.attempts >= MAX_ATTEMPTS {
            update!(locked { consumed_at: Some(now) }).await?;
            return Ok(Consumed::Expired);
        }

        if !constant_time_eq(column(&locked), digest) {
            let attempts = locked.attempts + 1;
            update!(locked {
                attempts,
                consumed_at: (attempts >= MAX_ATTEMPTS).then_some(now),
            })
            .await?;
            return Ok(Consumed::Invalid);
        }

        update!(locked { consumed_at: Some(now) }).await?;

        Ok(Consumed::Valid(locked))
    })
    .await?;

    match result {
        Consumed::Expired => Err(invalid("code", "This code has expired. Request a new one.")),
        Consumed::Invalid => Err(invalid("code", "The code is incorrect.")),
        Consumed::Valid(challenge) => Ok(challenge),
    }
}

fn invalid(field: &str, message: impl Into<String>) -> laravel::Error {
    InvalidInput::new().with(field, message.into()).into()
}

fn retry_message(seconds: i64) -> String {
    let seconds = seconds.max(1);
    let unit = if seconds == 1 { "second." } else { "seconds." };

    format!("Too many code requests. Try again in {seconds} {unit}")
}

/// HMAC-SHA256 under the application key as configured, `base64:` prefix included.
fn digest(value: &str) -> String {
    let key = laravel::config().app.key.clone().unwrap_or_default();
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts keys of any length");
    mac.update(value.as_bytes());

    hex::encode(mac.finalize().into_bytes())
}

fn sha256_hex(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

fn constant_time_eq(expected: &str, actual: &str) -> bool {
    expected.len() == actual.len()
        && expected
            .bytes()
            .zip(actual.bytes())
            .fold(0u8, |difference, (left, right)| difference | (left ^ right))
            == 0
}

fn random_pin() -> u32 {
    const LOW: u32 = 100_000;
    const SPAN: u32 = 900_000;
    let zone = u32::MAX - u32::MAX % SPAN;
    loop {
        let mut bytes = [0u8; 4];
        getrandom::fill(&mut bytes).expect("the operating system's random number generator failed");
        let value = u32::from_le_bytes(bytes);
        if value < zone {
            return LOW + value % SPAN;
        }
    }
}
