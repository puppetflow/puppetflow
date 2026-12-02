// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, KeyInit, Mac};
use laravel::http::client;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::values::{decode_vault_id, encode_vault_id, field_type, secret_value};
use super::{Vault, VaultField, VaultItem};
use crate::dto::integration::IntegrationValidationResult;
use crate::proprietary::dto::integration::AwsSecretsManagerConfig;

const SERVICE: &str = "secretsmanager";

pub async fn validate_credentials(config: &AwsSecretsManagerConfig) -> IntegrationValidationResult {
    if is_empty(&config.region()) || is_empty(&config.access_key_id()) || is_empty(&config.secret_access_key()) {
        return IntegrationValidationResult::failure("Region, access key ID and secret access key are required.");
    }

    match call(config, "ListSecrets", json!({ "MaxResults": 1 })).await {
        Ok(_) => IntegrationValidationResult::success(None, None),
        Err(error) => IntegrationValidationResult::failure(error.to_string()),
    }
}

pub fn list_vaults(config: &AwsSecretsManagerConfig) -> Vec<Vault> {
    let region = config.region();

    vec![Vault {
        id: encode_vault_id(&region),
        name: region,
    }]
}

pub async fn list_items(config: &AwsSecretsManagerConfig) -> laravel::Result<Vec<VaultItem>> {
    let mut items = Vec::new();
    let mut next_token: Option<String> = None;

    loop {
        let mut arguments = Map::from_iter([("MaxResults".to_owned(), json!(100))]);
        if let Some(token) = &next_token {
            arguments.insert("NextToken".to_owned(), json!(token));
        }

        let result = call(config, "ListSecrets", Value::Object(arguments)).await?;
        if let Some(secrets) = result["SecretList"].as_array() {
            for name in secrets
                .iter()
                .filter_map(|secret| secret.get("Name")?.as_str())
                .filter(|name| !name.is_empty())
            {
                items.push(VaultItem {
                    id: encode_vault_id(name),
                    title: name.to_owned(),
                    category: "Secret".to_owned(),
                });
            }
        }

        next_token = result["NextToken"]
            .as_str()
            .filter(|token| !token.is_empty())
            .map(str::to_owned);
        if next_token.is_none() {
            return Ok(items);
        }
    }
}

pub async fn list_item_fields(config: &AwsSecretsManagerConfig, item_id: &str) -> Vec<VaultField> {
    let secret = secret_payload(config, &decode_vault_id(item_id)).await;

    match decode_json_object(secret.as_deref()) {
        Some(decoded) => decoded
            .iter()
            .map(|(key, value)| VaultField::new(key, key, field_type(Some(value))))
            .collect(),
        None => vec![VaultField::new(
            "value",
            "value",
            field_type(secret.map(Value::String).as_ref()),
        )],
    }
}

pub async fn get_secret(
    config: &AwsSecretsManagerConfig,
    item_id: &str,
    field_label: &str,
    raw: bool,
) -> Option<String> {
    let secret = secret_payload(config, &decode_vault_id(item_id)).await;

    match decode_json_object(secret.as_deref()) {
        Some(decoded) => decoded.get(field_label).and_then(|value| secret_value(value, raw)),
        None if field_label == "value" => secret_value(&secret.map_or(Value::Null, Value::String), raw),
        None => None,
    }
}

async fn secret_payload(config: &AwsSecretsManagerConfig, secret_id: &str) -> Option<String> {
    let result = call(config, "GetSecretValue", json!({ "SecretId": secret_id }))
        .await
        .ok()?;

    if let Some(secret) = result["SecretString"].as_str() {
        return Some(secret.to_owned());
    }

    let binary = result["SecretBinary"].as_str()?;
    let decoded = STANDARD.decode(binary).ok().filter(|decoded| !decoded.is_empty())?;

    Some(String::from_utf8_lossy(&decoded).into_owned())
}

fn decode_json_object(value: Option<&str>) -> Option<Map<String, Value>> {
    match serde_json::from_str::<Value>(value?).ok()? {
        Value::Object(map) if !map.is_empty() => Some(map),
        _ => None,
    }
}

/// Calls the Secrets Manager JSON API with a SigV4-signed request.
async fn call(config: &AwsSecretsManagerConfig, action: &str, arguments: Value) -> laravel::Result<Value> {
    let region = config.region();
    let host = format!("{SERVICE}.{region}.amazonaws.com");
    let body = serde_json::to_string(&arguments)?;
    let now = laravel::now().timestamp();
    let amz_date = now.strftime("%Y%m%dT%H%M%SZ").to_string();
    let date = now.strftime("%Y%m%d").to_string();
    let target = format!("secretsmanager.{action}");
    let content_type = "application/x-amz-json-1.1";

    let session_token = config.session_token();
    let mut headers = vec![
        ("content-type", content_type.to_owned()),
        ("host", host.clone()),
        ("x-amz-date", amz_date.clone()),
    ];
    if !is_empty(&session_token) {
        headers.push(("x-amz-security-token", session_token.clone()));
    }
    headers.push(("x-amz-target", target.clone()));

    let canonical_headers: String = headers
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect();
    let signed_headers = headers.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(";");
    let canonical_request = format!(
        "POST\n/\n\n{canonical_headers}\n{signed_headers}\n{}",
        hex::encode(Sha256::digest(body.as_bytes()))
    );
    let scope = format!("{date}/{region}/{SERVICE}/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex::encode(Sha256::digest(canonical_request.as_bytes()))
    );
    let mut key = hmac(
        format!("AWS4{}", config.secret_access_key()).as_bytes(),
        date.as_bytes(),
    );
    for part in [region.as_str(), SERVICE, "aws4_request"] {
        key = hmac(&key, part.as_bytes());
    }
    let signature = hex::encode(hmac(&key, string_to_sign.as_bytes()));
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        config.access_key_id()
    );

    let mut request = client::post(format!("https://{host}/"))
        .header("x-amz-date", &amz_date)
        .header("x-amz-target", &target)
        .header("authorization", authorization)
        .body(body, content_type);
    if !is_empty(&session_token) {
        request = request.header("x-amz-security-token", &session_token);
    }

    let response = request.await?;
    let result: Value = response.json().unwrap_or(Value::Null);
    if !response.successful() {
        let message = result["message"]
            .as_str()
            .or_else(|| result["Message"].as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("AWS Secrets Manager returned HTTP {}.", response.status().as_u16()));

        return Err(laravel::Error::msg(message));
    }

    Ok(result)
}

fn hmac(key: &[u8], message: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts keys of any length");
    mac.update(message);

    mac.finalize().into_bytes().to_vec()
}

fn is_empty(value: &str) -> bool {
    value.is_empty() || value == "0"
}
