use std::sync::OnceLock;

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{RSA_PKCS1_2048_8192_SHA256, RSA_PKCS1_SHA256, RsaKeyPair, UnparsedPublicKey};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use laravel::config::Section;
use serde_json::{Value, json};
use x509_parser::prelude::FromDer;
use x509_parser::x509::SubjectPublicKeyInfo;

/// The key pair that signs OAuth access tokens, shared with every server of the instance.
#[derive(Debug, Clone, Section)]
pub struct PassportKeys {
    #[env("PASSPORT_PRIVATE_KEY")]
    pub private_key: Option<String>,
    #[env("PASSPORT_PUBLIC_KEY")]
    pub public_key: Option<String>,
}

/// The claims of a verified access token.
#[derive(Debug, Clone)]
pub struct AccessTokenClaims {
    pub id: String,
    pub client_id: String,
    pub user_id: String,
    pub scopes: Vec<String>,
}

impl AccessTokenClaims {
    pub fn can(&self, scope: &str) -> bool {
        self.scopes.iter().any(|granted| granted == "*" || granted == scope)
    }
}

/// Signs an RS256 access token with the claims of an OAuth 2 server access token.
pub fn sign(id: &str, client_id: &str, user_id: &str, scopes: &[String], expires_at: i64) -> laravel::Result<String> {
    let now = laravel::now().timestamp().as_second();
    let header = URL_SAFE_NO_PAD.encode(json!({ "typ": "JWT", "alg": "RS256" }).to_string());
    let claims = URL_SAFE_NO_PAD.encode(
        json!({
            "aud": client_id,
            "jti": id,
            "iat": now,
            "nbf": now,
            "exp": expires_at,
            "sub": user_id,
            "scopes": scopes,
        })
        .to_string(),
    );
    let message = format!("{header}.{claims}");

    let key = signing_key()?;
    let mut signature = vec![0; key.public_modulus_len()];
    key.sign(
        &RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        message.as_bytes(),
        &mut signature,
    )
    .map_err(|_| laravel::Error::msg("Unable to sign the OAuth access token."))?;

    Ok(format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature)))
}

/// The claims of a well-formed, correctly signed and currently valid token, or `None`.
pub fn verify(jwt: &str) -> laravel::Result<Option<AccessTokenClaims>> {
    let mut parts = jwt.split('.');
    let (Some(header), Some(payload), Some(signature), None) = (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Ok(None);
    };
    let (Some(header), Some(claims), Some(signature)) = (
        decode_json(header),
        decode_json(payload),
        URL_SAFE_NO_PAD.decode(signature).ok(),
    ) else {
        return Ok(None);
    };
    if header.get("alg").and_then(Value::as_str) != Some("RS256") {
        return Ok(None);
    }

    let message = jwt.rsplit_once('.').map_or("", |(message, _)| message);
    let public_key = verifying_key()?;
    if UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, public_key)
        .verify(message.as_bytes(), &signature)
        .is_err()
    {
        return Ok(None);
    }

    let now = laravel::now().timestamp().as_second() as f64;
    let date = |name: &str| claims.get(name).and_then(Value::as_f64);
    if date("iat").is_some_and(|issued| issued > now)
        || date("nbf").is_some_and(|not_before| not_before > now)
        || date("exp").is_some_and(|expires| now >= expires)
    {
        return Ok(None);
    }

    let client_id = match claims.get("aud") {
        Some(Value::String(audience)) => Some(audience.clone()),
        Some(Value::Array(audiences)) => audiences.first().and_then(Value::as_str).map(str::to_owned),
        _ => None,
    };
    let (Some(id), Some(client_id)) = (claims.get("jti").and_then(Value::as_str), client_id) else {
        return Ok(None);
    };
    let user_id = match claims.get("sub") {
        Some(Value::String(subject)) => subject.clone(),
        Some(Value::Number(subject)) => subject.to_string(),
        _ => String::new(),
    };
    let scopes = claims
        .get("scopes")
        .and_then(Value::as_array)
        .map(|scopes| scopes.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();

    Ok(Some(AccessTokenClaims {
        id: id.to_owned(),
        client_id,
        user_id,
        scopes,
    }))
}

fn decode_json(part: &str) -> Option<Value> {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).ok()?).ok()
}

fn signing_key() -> laravel::Result<&'static RsaKeyPair> {
    static KEY: OnceLock<RsaKeyPair> = OnceLock::new();
    if let Some(key) = KEY.get() {
        return Ok(key);
    }

    let configured = laravel::config().section::<PassportKeys>().private_key.clone();
    let der = pem_body(&key_contents(configured.as_deref(), "mcp-oauth-private.key")?)?;
    let key = RsaKeyPair::from_pkcs8(&der)
        .or_else(|_| RsaKeyPair::from_der(&der))
        .map_err(|_| laravel::Error::msg("Invalid key supplied"))?;

    Ok(KEY.get_or_init(|| key))
}

fn verifying_key() -> laravel::Result<&'static [u8]> {
    static KEY: OnceLock<Vec<u8>> = OnceLock::new();
    if let Some(key) = KEY.get() {
        return Ok(key);
    }

    let configured = laravel::config().section::<PassportKeys>().public_key.clone();
    let der = pem_body(&key_contents(configured.as_deref(), "mcp-oauth-public.key")?)?;
    let key = match SubjectPublicKeyInfo::from_der(&der) {
        Ok((_, info)) => info.subject_public_key.data.to_vec(),
        Err(_) => der,
    };

    Ok(KEY.get_or_init(|| key))
}

fn key_contents(configured: Option<&str>, file: &str) -> laravel::Result<String> {
    let configured = configured
        .map(|key| key.replace("\\n", "\n"))
        .filter(|key| !key.is_empty());
    let path: std::path::PathBuf = match configured {
        Some(key) if key.contains("-----BEGIN") => return Ok(key),
        Some(path) => path.strip_prefix("file://").unwrap_or(&path).into(),
        None => laravel::config().app.storage_path(file),
    };

    std::fs::read_to_string(&path).map_err(|_| {
        laravel::Error::msg(format!(
            "Key path \"file://{}\" does not exist or is not readable",
            path.display()
        ))
    })
}

fn pem_body(pem: &str) -> laravel::Result<Vec<u8>> {
    let body: String = pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .flat_map(str::split_whitespace)
        .collect();

    STANDARD
        .decode(body)
        .map_err(|_| laravel::Error::msg("Invalid key supplied"))
}
