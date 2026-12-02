use std::net::IpAddr;
use std::time::{Duration, Instant};

use laravel::db::{self, col};
use serde_json::Value;

use crate::models::{Flow, FlowTrigger};

const CONNECTION_TEST_URL: &str = "https://api.ipify.org?format=json";
const COUNTRY_DETECTION_URL: &str = "https://ipwho.is/";

/// The proxy a user asks to test, before or after saving it.
pub struct ProxyEndpoint {
    pub scheme: String,
    pub host: String,
    pub port: i64,
    pub credentials: Option<(String, String)>,
}

impl ProxyEndpoint {
    pub fn url(&self) -> String {
        let host = self.host.trim_matches(['[', ']']);
        let host = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        let credentials = match &self.credentials {
            Some((username, password)) => format!("{}:{}@", raw_url_encode(username), raw_url_encode(password)),
            None => String::new(),
        };

        format!("{}://{credentials}{host}:{}", self.scheme, self.port)
    }
}

pub enum ConnectionTest {
    Succeeded { ip: Option<String>, latency_ms: i64 },
    Failed(String),
}

pub struct DetectedCountry {
    pub country_code: String,
    pub country: Option<String>,
    pub ip: Option<String>,
}

pub async fn test_connection(endpoint: &ProxyEndpoint) -> ConnectionTest {
    let started_at = Instant::now();
    let response = match get_through(endpoint, CONNECTION_TEST_URL).await {
        Ok(response) => response,
        Err(failure) => {
            return ConnectionTest::Failed(
                match failure {
                    Failure::Connection => "Unable to connect through this proxy.",
                    Failure::Other => "The proxy connection could not be tested.",
                }
                .to_owned(),
            );
        }
    };

    if !response.status.is_success() {
        return ConnectionTest::Failed(if response.status.as_u16() == 407 {
            "Proxy authentication failed.".to_owned()
        } else {
            format!("The connection returned HTTP {}.", response.status.as_u16())
        });
    }

    ConnectionTest::Succeeded {
        ip: valid_ip(response.body.get("ip")),
        latency_ms: (started_at.elapsed().as_secs_f64() * 1000.0).round() as i64,
    }
}

/// The country the proxy's exit IP is in, or the message explaining why it can't be told.
pub async fn detect_country(endpoint: &ProxyEndpoint) -> Result<DetectedCountry, &'static str> {
    let response = get_through(endpoint, COUNTRY_DETECTION_URL)
        .await
        .map_err(|failure| match failure {
            Failure::Connection => "Unable to connect through this proxy.",
            Failure::Other => "The proxy country could not be detected.",
        })?;

    let country_code = response
        .body
        .get("country_code")
        .and_then(Value::as_str)
        .filter(|code| code.len() == 2 && code.chars().all(|c| c.is_ascii_alphabetic()));
    let (true, Some(Value::Bool(true)), Some(country_code)) =
        (response.status.is_success(), response.body.get("success"), country_code)
    else {
        return Err("No country could be detected for this proxy.");
    };

    Ok(DetectedCountry {
        country_code: country_code.to_ascii_uppercase(),
        country: response.body.get("country").and_then(Value::as_str).map(str::to_owned),
        ip: valid_ip(response.body.get("ip")),
    })
}

/// Whether a flow or a trigger of the workspace is pinned to the proxy.
pub async fn is_assigned(proxy_id: i64, workspace_id: &str) -> laravel::Result<bool> {
    let flow_assigned = Flow::query()
        .filter(Flow::workspace_id.eq(workspace_id))
        .filter(Flow::proxy_mode.eq("specific"))
        .filter(Flow::workspace_proxy_id.eq(proxy_id))
        .exists()
        .await?;
    if flow_assigned {
        return Ok(true);
    }

    FlowTrigger::query()
        .filter(FlowTrigger::proxy_mode.eq("specific"))
        .filter(FlowTrigger::workspace_proxy_id.eq(proxy_id))
        .filter(db::exists(
            db::table("flows")
                .filter(col("flows.id").eq(col("flow_triggers.flow_id")))
                .filter(col("flows.workspace_id").eq(workspace_id)),
        ))
        .exists()
        .await
}

enum Failure {
    Connection,
    Other,
}

struct ProxiedResponse {
    status: reqwest::StatusCode,
    body: Value,
}

async fn get_through(endpoint: &ProxyEndpoint, url: &str) -> Result<ProxiedResponse, Failure> {
    let proxy = reqwest::Proxy::all(endpoint.url()).map_err(|_| Failure::Other)?;
    let client = reqwest::Client::builder()
        .proxy(proxy)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| Failure::Other)?;

    let response = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|error| {
            if error.is_builder() {
                Failure::Other
            } else {
                Failure::Connection
            }
        })?;
    let status = response.status();
    let body = response.bytes().await.map_err(|_| Failure::Connection)?;

    Ok(ProxiedResponse {
        status,
        body: serde_json::from_slice(&body).unwrap_or(Value::Null),
    })
}

fn valid_ip(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|ip| ip.parse::<IpAddr>().is_ok())
        .map(str::to_owned)
}

fn raw_url_encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}
