use hmac::{Hmac, KeyInit, Mac};
use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::InvalidInput;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::config::auth::AuthSettings;
use crate::models::{EmailAuthChallenge, User};
use crate::support::identity_email;

pub const INTENT: &str = "server_setting";
pub const EXPIRES_IN_MINUTES: i64 = 10;
pub const MAX_ATTEMPTS: i16 = 5;

const SETTING: &str = "magic_link_enabled";

/// Issues the code that confirms enabling passwordless sign-in, or returns the pending one.
/// `send` mails the code: it receives the address, the code, and its lifetime in minutes.
pub async fn issue(
    admin: &User,
    ip_address: Option<&str>,
    send: impl AsyncFnOnce(&str, &str, i64) -> laravel::Result<()>,
) -> laravel::Result<EmailAuthChallenge> {
    let email = identity_email::normalize(&admin.email);
    let email_rate_key = format!("magic-link-setting:send:{}", sha256_hex(&email));
    let ip_rate_key = format!(
        "magic-link-setting:send-ip:{}",
        sha256_hex(ip_address.unwrap_or_default())
    );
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

        return Err(invalid_code(retry_message(retry_after)));
    }

    let latest = EmailAuthChallenge::query()
        .filter(EmailAuthChallenge::email.eq(&email) & EmailAuthChallenge::intent.eq(INTENT))
        .order_by(EmailAuthChallenge::last_sent_at.desc())
        .first()
        .await?;
    let resend_after = resend_after_seconds();
    let now = laravel::now().timestamp().as_second();

    if let Some(latest) = latest
        && latest.last_sent_at.as_second() > now - resend_after
    {
        if latest.consumed_at.is_none()
            && latest.expires_at.as_second() > now
            && context_value(&latest, "user_id") == Some(admin.id.as_str())
        {
            return Ok(latest);
        }

        let retry_after = (latest.last_sent_at.as_second() + resend_after - now).max(1);
        return Err(invalid_code(retry_message(retry_after)));
    }

    rate_limit::hit(&email_rate_key, email_limit).await?;
    rate_limit::hit(&ip_rate_key, ip_limit).await?;

    let pin = random_pin().to_string();
    let challenge = db::transaction(async |_| {
        let now = laravel::now().timestamp();
        update!(EmailAuthChallenge::query().filter(
            EmailAuthChallenge::email.eq(&email)
                & EmailAuthChallenge::intent.eq(INTENT)
                & EmailAuthChallenge::consumed_at.is_null()
        ) {
            consumed_at: Some(now),
        })
        .await?;

        create!(EmailAuthChallenge {
            email: &email,
            intent: INTENT,
            context: Some(json!({ "user_id": admin.id, "setting": SETTING })),
            pin_hash: digest(&pin),
            token_hash: digest(&laravel::str::random(64)),
            ip_address: ip_address.map(str::to_owned),
            expires_at: now + EXPIRES_IN_MINUTES.minutes(),
            last_sent_at: now,
        })
        .await
    })
    .await?;

    if let Err(error) = send(&email, &pin, EXPIRES_IN_MINUTES).await {
        let mut challenge = challenge;
        update!(challenge {
            consumed_at: Some(laravel::now().timestamp())
        })
        .await?;
        return Err(error);
    }

    Ok(challenge)
}

pub async fn consume(challenge_id: &str, pin: &str, admin: &User) -> laravel::Result<EmailAuthChallenge> {
    let challenge = match challenge_id.parse::<laravel::str::Uuid>() {
        Ok(id) => {
            EmailAuthChallenge::query()
                .filter(
                    EmailAuthChallenge::id.eq(id)
                        & EmailAuthChallenge::intent.eq(INTENT)
                        & EmailAuthChallenge::email.eq(identity_email::normalize(&admin.email)),
                )
                .first()
                .await?
        }
        Err(_) => None,
    };

    let Some(challenge) = challenge.filter(|challenge| {
        context_value(challenge, "user_id") == Some(admin.id.as_str())
            && context_value(challenge, "setting") == Some(SETTING)
    }) else {
        return Err(invalid_code("This code is invalid or has expired."));
    };

    consume_pin(&challenge, pin).await
}

pub fn resend_after_seconds() -> i64 {
    laravel::config().section::<AuthSettings>().resend_after_seconds()
}

enum Consumed {
    Expired,
    Invalid,
    Valid(EmailAuthChallenge),
}

async fn consume_pin(challenge: &EmailAuthChallenge, pin: &str) -> laravel::Result<EmailAuthChallenge> {
    let digest = digest(pin);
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

        if !constant_time_eq(&locked.pin_hash, &digest) {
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
        Consumed::Expired => Err(invalid_code("This code has expired. Request a new one.")),
        Consumed::Invalid => Err(invalid_code("The code is incorrect.")),
        Consumed::Valid(challenge) => Ok(challenge),
    }
}

fn context_value<'a>(challenge: &'a EmailAuthChallenge, key: &str) -> Option<&'a str> {
    challenge.context.as_ref()?.get(key)?.as_str()
}

fn invalid_code(message: impl Into<String>) -> laravel::Error {
    InvalidInput::new().with("code", message.into()).into()
}

fn retry_message(seconds: i64) -> String {
    let seconds = seconds.max(1);
    let unit = if seconds == 1 { "second" } else { "seconds" };

    format!("Please wait {seconds} {unit} before requesting another code.")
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
