use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::{Sha256, Sha512};

use crate::support::coerce;

/// The `otpauth://` URI the runtime recomputes a fresh code from on every `$totp()` or `$vars()`
/// call; a precomputed code would expire during a run.
pub fn otpauth_uri(seed: &str) -> String {
    let seed = coerce::trim(seed);
    if seed.starts_with("otpauth://") {
        return seed.to_owned();
    }

    format!(
        "otpauth://totp/variable?secret={}",
        urlencoding::encode(&normalize_secret(seed))
    )
}

/// The current code of a base32 seed or an `otpauth://` URI.
pub fn compute_totp(seed: &str) -> Option<String> {
    let mut seed = coerce::trim(seed).to_owned();
    let mut period: i64 = 30;
    let mut digits: u32 = 6;
    let mut algorithm = "sha1".to_owned();

    if seed.starts_with("otpauth://") {
        let params = query_params(&seed);
        let values = |name: &str| -> Vec<&String> {
            params
                .iter()
                .filter(|(key, _)| key == name)
                .map(|(_, value)| value)
                .collect()
        };
        let (secret, period_values, digits_values, algorithm_values) = (
            values("secret"),
            values("period"),
            values("digits"),
            values("algorithm"),
        );
        if secret.len() != 1 || period_values.len() > 1 || digits_values.len() > 1 || algorithm_values.len() > 1 {
            return None;
        }

        let secret = secret[0].clone();
        if let Some(value) = period_values.first().and_then(|value| positive_int(value)) {
            period = value;
        }
        if let Some(value) = digits_values.first().and_then(|value| positive_int(value)) {
            digits = value.min(10) as u32;
        }
        let requested = algorithm_values
            .first()
            .map(|value| value.to_lowercase())
            .unwrap_or_default();
        if matches!(requested.as_str(), "sha1" | "sha256" | "sha512") {
            algorithm = requested;
        }
        seed = secret;
    }

    let key = base32_decode(&normalize_secret(&seed)).filter(|key| !key.is_empty())?;

    let counter = (laravel::now().timestamp().as_second().div_euclid(period) as u64).to_be_bytes();
    let hash = match algorithm.as_str() {
        "sha256" => hmac_bytes::<Hmac<Sha256>>(&key, &counter),
        "sha512" => hmac_bytes::<Hmac<Sha512>>(&key, &counter),
        _ => hmac_bytes::<Hmac<Sha1>>(&key, &counter),
    };
    let offset = usize::from(hash[hash.len() - 1] & 0x0F);
    let binary = (u64::from(hash[offset] & 0x7F) << 24)
        | (u64::from(hash[offset + 1]) << 16)
        | (u64::from(hash[offset + 2]) << 8)
        | u64::from(hash[offset + 3]);
    let code = binary % 10u64.pow(digits);

    Some(format!("{code:0>width$}", width = digits as usize))
}

fn normalize_secret(seed: &str) -> String {
    seed.chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase()
}

fn query_params(uri: &str) -> Vec<(String, String)> {
    let Some((_, rest)) = uri.split_once('?') else {
        return Vec::new();
    };
    let query = rest.split('#').next().unwrap_or_default();

    query
        .split('&')
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (url_decode(key), url_decode(value))
        })
        .collect()
}

fn url_decode(value: &str) -> String {
    let value = value.replace('+', " ");
    let bytes = urlencoding::decode_binary(value.as_bytes());

    String::from_utf8_lossy(&bytes).into_owned()
}

fn positive_int(value: &str) -> Option<i64> {
    let value = value.strip_suffix('\n').unwrap_or(value);
    let mut bytes = value.bytes();
    let valid = matches!(bytes.next(), Some(b'1'..=b'9')) && bytes.all(|byte| byte.is_ascii_digit());

    valid.then(|| value.parse().unwrap_or(i64::MAX))
}

fn base32_decode(input: &str) -> Option<Vec<u8>> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let input = input.trim_end_matches('=').to_ascii_uppercase();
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

fn hmac_bytes<M: Mac + KeyInit>(key: &[u8], message: &[u8]) -> Vec<u8> {
    let mut mac = <M as KeyInit>::new_from_slice(key).expect("HMAC accepts keys of any length");
    mac.update(message);

    mac.finalize().into_bytes().to_vec()
}
