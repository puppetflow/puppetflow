// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::net::{IpAddr, Ipv4Addr};

use laravel::http::client;
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use crate::config::license::License;
use crate::proprietary::services::licensing::errors::LicenseServerError;
use crate::proprietary::services::licensing::{checksum, file_store, instance_id, public_key, system_identity};
use crate::services::storage::filesystem::random_hex;

/// The nonce sent with the request, kept in the response under this key.
pub const REQUEST_NONCE_KEY: &str = "_request_nonce";

pub async fn activate() -> laravel::Result<Map<String, Value>> {
    post("activate", true).await
}

pub async fn ping() -> laravel::Result<Map<String, Value>> {
    post("ping", true).await
}

pub async fn deactivate() -> laravel::Result<Map<String, Value>> {
    post("deactivate", false).await
}

pub async fn community_license_available() -> laravel::Result<bool> {
    let response = client::get(format!("{}/api/licenses/community/availability", server_url()?))
        .timeout(timeout().seconds())
        .accept_json()
        .await?;

    Ok(response.successful()
        && response
            .json::<Value>()
            .ok()
            .and_then(|body| body.get("enabled").cloned())
            == Some(Value::Bool(true)))
}

pub async fn request_community_license(email: &str) -> laravel::Result<()> {
    let response = client::post(format!("{}/api/licenses/community/request", server_url()?))
        .timeout(timeout().seconds())
        .accept_json()
        .json(json!({ "email": email }))
        .await?;

    if !response.successful() {
        return Err(server_error(&response, "The Community license request failed.").into());
    }

    Ok(())
}

pub async fn instance_id() -> laravel::Result<String> {
    instance_id::get().await
}

async fn post(endpoint: &str, include_nonce: bool) -> laravel::Result<Map<String, Value>> {
    let base_url = server_url()?;
    let license_file = file_store::get()
        .await?
        .filter(|file| !file.is_empty())
        .ok_or_else(|| laravel::Error::msg("License file is missing."))?;
    let config = laravel::config();
    let identity = system_identity::get().await?;

    let mut payload = json!({
        "license_file": license_file,
        "instance_id": instance_id::get().await?,
        "app_url": config.app.url,
        "app_version": config.section::<License>().app_version,
        "fingerprint": fingerprint(),
        "private_ip_address": private_ip_address().await,
        "public_ip_address": public_ip_address().await,
        "public_key_fingerprint": public_key::fingerprint(),
        // Computed outside the cache so the server always sees the current files.
        "sfc": checksum::fresh().await?,
        "system_name": identity.system_name,
        "system_id": identity.system_id,
        "network_id": identity.network_id,
        "metadata": {
            "laravel_rust": laravel::VERSION,
        },
    });

    let nonce = include_nonce.then(|| random_hex(24));
    if let Some(nonce) = &nonce {
        payload["nonce"] = json!(nonce);
    }

    let response = client::post(format!("{base_url}/api/licenses/{endpoint}"))
        .timeout(timeout().seconds())
        .accept_json()
        .json(payload)
        .await?;

    if !response.successful() {
        return Err(server_error(&response, &format!("License {endpoint} failed.")).into());
    }

    let Ok(Value::Object(mut data)) = response.json::<Value>() else {
        return Err(LicenseServerError {
            message: "License server returned an invalid response.".to_owned(),
            status_code: Some(response.status().as_u16()),
            error_code: None,
        }
        .into());
    };
    if let Some(nonce) = nonce {
        data.insert(REQUEST_NONCE_KEY.to_owned(), Value::String(nonce));
    }

    Ok(data)
}

fn server_error(response: &client::Response, fallback: &str) -> LicenseServerError {
    let body = response.json::<Value>().unwrap_or(Value::Null);
    let message = body
        .get("message")
        .and_then(Value::as_str)
        .filter(|message| !message.is_empty())
        .unwrap_or(fallback);

    LicenseServerError {
        message: message.to_owned(),
        status_code: Some(response.status().as_u16()),
        error_code: body.get("code").and_then(Value::as_str).map(str::to_owned),
    }
}

fn server_url() -> laravel::Result<String> {
    let url = laravel::config()
        .section::<License>()
        .server_url
        .trim_end_matches('/')
        .to_owned();
    if url.is_empty() {
        return Err(laravel::Error::msg("License server URL is missing."));
    }

    Ok(url)
}

fn timeout() -> i64 {
    i64::try_from(laravel::config().section::<License>().timeout).unwrap_or(10)
}

fn fingerprint() -> String {
    let config = laravel::config();
    let hostname = hostname::get()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();

    [
        hostname,
        config.app.base_path.to_string_lossy().into_owned(),
        config.app.url.clone(),
    ]
    .join("|")
}

async fn public_ip_address() -> Option<String> {
    for url in ["https://4.ident.me", "https://4.tnedi.me"] {
        let Ok(response) = client::get(url).timeout(5.seconds()).await else {
            continue;
        };
        let ip = response.text().trim().to_owned();
        if ip.parse::<Ipv4Addr>().is_ok() {
            return Some(ip);
        }
    }

    None
}

async fn private_ip_address() -> Option<String> {
    let hostname = hostname::get().ok()?.to_string_lossy().into_owned();
    let candidates: Vec<Ipv4Addr> = tokio::net::lookup_host((hostname.as_str(), 0))
        .await
        .map(|addresses| {
            addresses
                .filter_map(|address| match address.ip() {
                    IpAddr::V4(ip) => Some(ip),
                    IpAddr::V6(_) => None,
                })
                .collect()
        })
        .unwrap_or_default();

    candidates
        .iter()
        .find(|ip| is_private(ip))
        .or_else(|| candidates.iter().find(|ip| ip.octets()[0] != 127))
        .map(ToString::to_string)
}

fn is_private(ip: &Ipv4Addr) -> bool {
    let [first, second, ..] = ip.octets();

    first == 10 || (first == 192 && second == 168) || (first == 172 && (16..=31).contains(&second))
}
