use hmac::{Hmac, KeyInit, Mac};
use qrcode::QrCode;
use qrcode::render::svg;
use sha1::Sha1;

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const SECRET_LENGTH: usize = 32;
const DIGITS: u32 = 6;
const PERIOD: i64 = 30;
const WINDOW: i64 = 1;
pub const RECOVERY_CODES: usize = 8;

/// A new base32 secret for an authenticator app.
pub fn generate_secret() -> String {
    let mut bytes = [0u8; SECRET_LENGTH];
    getrandom::fill(&mut bytes).expect("the operating system's random number generator failed");

    bytes
        .iter()
        .map(|byte| ALPHABET[usize::from(byte & 31)] as char)
        .collect()
}

/// Whether `code` is the secret's code for the current period, or for the one just before or after.
pub fn verify(secret: &str, code: &str) -> bool {
    let Some(key) = base32_decode(secret).filter(|_| secret.len() >= 8) else {
        return false;
    };
    let counter = laravel::now().timestamp().as_second().div_euclid(PERIOD);

    (counter - WINDOW..=counter + WINDOW)
        .filter(|counter| *counter >= 0)
        .any(|counter| constant_time_eq(&code_at(&key, counter as u64), code))
}

pub fn otpauth_url(issuer: &str, holder: &str, secret: &str) -> String {
    let issuer = urlencoding::encode(issuer);

    format!(
        "otpauth://totp/{issuer}:{holder}?secret={secret}&issuer={issuer}&algorithm=SHA1&digits={DIGITS}&period={PERIOD}",
        holder = urlencoding::encode(holder),
    )
}

pub fn qr_svg(url: &str) -> String {
    match QrCode::new(url.as_bytes()) {
        Ok(code) => code
            .render::<svg::Color<'_>>()
            .min_dimensions(192, 192)
            .quiet_zone(true)
            .build(),
        Err(_) => String::new(),
    }
}

pub fn recovery_codes() -> Vec<String> {
    (0..RECOVERY_CODES).map(|_| laravel::str::random(10)).collect()
}

fn code_at(key: &[u8], counter: u64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(key).expect("HMAC accepts keys of any length");
    mac.update(&counter.to_be_bytes());
    let hash = mac.finalize().into_bytes();

    let offset = usize::from(hash[hash.len() - 1] & 0xF);
    let value = u32::from_be_bytes([hash[offset], hash[offset + 1], hash[offset + 2], hash[offset + 3]]) & 0x7FFF_FFFF;

    format!("{:0width$}", value % 10u32.pow(DIGITS), width = DIGITS as usize)
}

fn base32_decode(secret: &str) -> Option<Vec<u8>> {
    let mut bits = 0u64;
    let mut count = 0u32;
    let mut bytes = Vec::with_capacity(secret.len() * 5 / 8);

    for character in secret.trim_end_matches('=').bytes() {
        let value = ALPHABET
            .iter()
            .position(|candidate| *candidate == character.to_ascii_uppercase())?;
        bits = (bits << 5) | value as u64;
        count += 5;
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }

    Some(bytes)
}

fn constant_time_eq(expected: &str, actual: &str) -> bool {
    expected.len() == actual.len()
        && expected
            .bytes()
            .zip(actual.bytes())
            .fold(0u8, |difference, (left, right)| difference | (left ^ right))
            == 0
}
