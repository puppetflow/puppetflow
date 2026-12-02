// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use laravel::http::client::reqwest::Url;
use serde_json::Value;
use sha1::Sha1;
use sha2::{Sha256, Sha512};

pub fn encode_vault_id(value: &str) -> String {
    URL_SAFE_NO_PAD.encode(value)
}

pub fn decode_vault_id(value: &str) -> String {
    let mut padded = value.replace('-', "+").replace('_', "/");
    while !padded.len().is_multiple_of(4) {
        padded.push('=');
    }

    match STANDARD.decode(padded.as_bytes()) {
        Ok(decoded) if !decoded.is_empty() && decoded != b"0" => String::from_utf8_lossy(&decoded).into_owned(),
        _ => value.to_owned(),
    }
}

pub fn field_type(value: Option<&Value>) -> &'static str {
    match value {
        Some(Value::String(text)) if text.starts_with("otpauth://") => "OTP",
        Some(Value::Array(_) | Value::Object(_)) => "JSON",
        Some(Value::Bool(_)) => "BOOLEAN",
        Some(Value::Number(_)) => "NUMBER",
        _ => "STRING",
    }
}

pub fn secret_value(value: &Value, raw: bool) -> Option<String> {
    let text = match value {
        Value::Null => return None,
        Value::Array(_) | Value::Object(_) => php_json(value),
        Value::Bool(true) => "1".to_owned(),
        Value::Bool(false) => String::new(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
    };

    if !raw && text.starts_with("otpauth://") {
        return compute_totp(&text);
    }

    Some(text)
}

pub fn compute_totp(otpauth_uri: &str) -> Option<String> {
    let params = query_params(otpauth_uri)?;

    totp_from_params(&params)
}

/// A TOTP code from an `otpauth://` URI or a bare base32 secret.
pub fn compute_totp_from_seed(seed: &str) -> Option<String> {
    if seed.starts_with("otpauth://") {
        return compute_totp(seed);
    }

    let secret: String = seed.chars().filter(|character| !character.is_whitespace()).collect();

    totp_from_params(&[("secret".to_owned(), secret)])
}

fn totp_from_params(params: &[(String, String)]) -> Option<String> {
    let param = |name: &str| {
        params
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    let secret = param("secret").filter(|secret| !secret.is_empty())?;
    let key = base32_decode(secret)?;
    let digits = param("digits").map_or(6, php_int).clamp(0, 9) as u32;
    let period = param("period").map_or(30, php_int);
    if period <= 0 {
        return None;
    }

    let counter = (laravel::now().timestamp().as_second().div_euclid(period) as u64).to_be_bytes();
    let hash = match param("algorithm").unwrap_or("sha1").to_lowercase().as_str() {
        "sha256" => hmac_bytes::<Hmac<Sha256>>(&key, &counter),
        "sha512" => hmac_bytes::<Hmac<Sha512>>(&key, &counter),
        _ => hmac_bytes::<Hmac<Sha1>>(&key, &counter),
    };
    let offset = usize::from(hash[hash.len() - 1] & 0x0F);
    let binary = (u32::from(hash[offset] & 0x7F) << 24)
        | (u32::from(hash[offset + 1]) << 16)
        | (u32::from(hash[offset + 2]) << 8)
        | u32::from(hash[offset + 3]);
    let code = binary % 10u32.pow(digits);

    Some(format!("{code:0>width$}", width = digits as usize))
}

fn hmac_bytes<M: Mac + KeyInit>(key: &[u8], message: &[u8]) -> Vec<u8> {
    let mut mac = <M as KeyInit>::new_from_slice(key).expect("HMAC accepts keys of any length");
    mac.update(message);

    mac.finalize().into_bytes().to_vec()
}

fn query_params(uri: &str) -> Option<Vec<(String, String)>> {
    let url = Url::parse(uri).ok()?;
    url.query().filter(|query| !query.is_empty())?;

    Some(
        url.query_pairs()
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect(),
    )
}

fn base32_decode(input: &str) -> Option<Vec<u8>> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let input = input.trim_end_matches('=').to_uppercase();
    let mut buffer: u64 = 0;
    let mut bits_left = 0;
    let mut output = Vec::new();

    for byte in input.bytes() {
        let value = ALPHABET.iter().position(|candidate| *candidate == byte)? as u64;
        buffer = buffer.wrapping_shl(5) | value;
        bits_left += 5;
        if bits_left >= 8 {
            bits_left -= 8;
            output.push(((buffer >> bits_left) & 0xFF) as u8);
        }
    }

    Some(output)
}

fn php_int(value: &str) -> i64 {
    let value = value.trim_start();
    let end = value
        .char_indices()
        .take_while(|(index, character)| character.is_ascii_digit() || (*index == 0 && matches!(character, '-' | '+')))
        .last()
        .map_or(0, |(index, character)| index + character.len_utf8());

    value[..end].parse().unwrap_or(0)
}

/// JSON as PHP's `json_encode` writes it, with escaped slashes and non-ASCII characters.
pub fn php_json(value: &Value) -> String {
    let encoded = serde_json::to_string(value).unwrap_or_default();
    let mut output = String::with_capacity(encoded.len());
    for character in encoded.chars() {
        match character {
            '/' => output.push_str("\\/"),
            character if character.is_ascii() => output.push(character),
            character => {
                let mut units = [0u16; 2];
                for unit in character.encode_utf16(&mut units) {
                    output.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }

    output
}
