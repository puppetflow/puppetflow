use std::collections::HashSet;
use std::time::{Duration, Instant};

use laravel::cache;
use laravel::http::client::reqwest::Url;
use laravel::http::client::{self, PendingRequest, Response};
use laravel::prelude::*;
use laravel::stream::StreamExt;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::models::McpCredential;
use crate::services::mcp::{credential, header_validator, oauth, target_guard};

const PROTOCOL_VERSION: &str = "2025-06-18";
const MAX_TOOL_PAGES: usize = 100;
const MAX_TOOLS: usize = 5000;
const SESSION_TTL_MINUTES: i64 = 30;

/// The tools an external MCP server offers, each with `name`, `description` and `inputSchema`.
///
/// A session that expires between pages restarts the listing once from the first page.
pub async fn list_tools(
    endpoint: &str,
    transport: &str,
    credential: Option<&McpCredential>,
    timeout: i64,
    session_key: Option<&str>,
) -> laravel::Result<Vec<Value>> {
    match list_tools_from_first_page(endpoint, transport, credential, timeout, session_key).await {
        Err(error) if has_error(&error, "pagination") => {
            list_tools_from_first_page(endpoint, transport, credential, timeout, session_key).await
        }
        result => result,
    }
}

async fn list_tools_from_first_page(
    endpoint: &str,
    transport: &str,
    credential: Option<&McpCredential>,
    timeout: i64,
    session_key: Option<&str>,
) -> laravel::Result<Vec<Value>> {
    let mut cursor: Option<String> = None;
    let mut tools = Vec::new();
    let mut seen_cursors = HashSet::new();
    let mut page = 0;
    loop {
        page += 1;
        if page > MAX_TOOL_PAGES {
            return Err(endpoint_error("MCP tool pagination exceeded the page limit."));
        }
        let mut params = Map::new();
        if let Some(cursor) = &cursor {
            params.insert("cursor".into(), json!(cursor));
        }
        let result = request(
            endpoint,
            transport,
            credential,
            "tools/list",
            params,
            timeout,
            session_key,
        )
        .await?;
        for tool in result.get("tools").and_then(Value::as_array).into_iter().flatten() {
            let Some(name) = tool.get("name").and_then(Value::as_str) else {
                continue;
            };
            let input_schema = match tool.get("inputSchema") {
                Some(schema @ (Value::Object(_) | Value::Array(_))) => schema.clone(),
                _ => json!({ "type": "object", "properties": {} }),
            };
            tools.push(json!({
                "name": name,
                "description": tool.get("description").and_then(Value::as_str).unwrap_or_default(),
                "inputSchema": input_schema,
            }));
            if tools.len() > MAX_TOOLS {
                return Err(endpoint_error("MCP server returned too many tools."));
            }
        }
        cursor = result.get("nextCursor").and_then(Value::as_str).map(str::to_owned);
        match &cursor {
            Some(next) if !seen_cursors.insert(next.clone()) => {
                return Err(endpoint_error("MCP tool pagination repeated a cursor."));
            }
            Some(_) => {}
            None => return Ok(tools),
        }
    }
}

/// Calls a tool on an external MCP server and returns its result; a result flagged `isError`
/// fails with its text content on `tool`.
pub async fn call_tool(
    endpoint: &str,
    transport: &str,
    credential: Option<&McpCredential>,
    tool: &str,
    arguments: Map<String, Value>,
    timeout: i64,
    session_key: Option<&str>,
) -> laravel::Result<Map<String, Value>> {
    let mut params = Map::new();
    params.insert("name".into(), json!(tool));
    params.insert("arguments".into(), Value::Object(arguments));
    let result = request(
        endpoint,
        transport,
        credential,
        "tools/call",
        params,
        timeout,
        session_key,
    )
    .await?;
    if result.get("isError") == Some(&Value::Bool(true)) {
        let message = result
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n");
        let message = if message.is_empty() {
            format!("MCP tool {tool} returned an error.")
        } else {
            message
        };

        return Err(InvalidInput::new().with("tool", message).into());
    }

    Ok(result)
}

#[allow(clippy::too_many_arguments)]
async fn request(
    endpoint: &str,
    transport: &str,
    credential: Option<&McpCredential>,
    method: &str,
    params: Map<String, Value>,
    timeout: i64,
    session_key: Option<&str>,
) -> laravel::Result<Map<String, Value>> {
    let timeout = timeout.clamp(1, 900_000);
    if !matches!(transport, "httpStreamable" | "sse") {
        return Err(InvalidInput::new()
            .with("transport", "Unsupported MCP transport.")
            .into());
    }
    let mut headers = authentication_headers(credential, false).await?;
    let mut oauth_refreshed = false;
    let mut session_reset = false;
    loop {
        let result = if transport == "sse" {
            request_sse(endpoint, &headers, method, &params, timeout).await
        } else {
            request_streamable_http(endpoint, &headers, method, &params, timeout, session_key).await
        };
        let error = match result {
            Ok(result) => return Ok(result),
            Err(error) => error,
        };
        if !oauth_refreshed
            && credential.is_some_and(|credential| credential.authentication == "mcpOAuth2")
            && has_error(&error, "credential")
        {
            headers = authentication_headers(credential, true).await?;
            oauth_refreshed = true;
            continue;
        }
        if !session_reset
            && transport == "httpStreamable"
            && let Some(session_key) = session_key
            && has_error(&error, "session")
        {
            cache::forget(&session_cache_key(session_key)).await?;
            session_reset = true;
            if method == "tools/list" && params.contains_key("cursor") {
                return Err(InvalidInput::new()
                    .with("pagination", "The MCP session changed during tool pagination.")
                    .into());
            }
            continue;
        }

        return Err(error);
    }
}

async fn request_streamable_http(
    endpoint: &str,
    headers: &[(String, String)],
    method: &str,
    params: &Map<String, Value>,
    timeout: i64,
    session_key: Option<&str>,
) -> laravel::Result<Map<String, Value>> {
    let cache_key = session_key.map(session_cache_key);
    let cached: Option<Value> = match &cache_key {
        Some(key) => cache::get(key).await?,
        None => None,
    };
    let mut session_id = match &cached {
        Some(Value::Object(session)) => session.get("id").and_then(Value::as_str).map(str::to_owned),
        Some(Value::String(id)) => Some(id.clone()),
        _ => None,
    }
    .filter(|id| !id.is_empty());
    let mut protocol_version = cached
        .as_ref()
        .and_then(|session| session.get("protocol_version"))
        .and_then(Value::as_str)
        .unwrap_or(PROTOCOL_VERSION)
        .to_owned();
    let mut new_session = false;

    let outcome: laravel::Result<Map<String, Value>> = async {
        if session_id.is_none() {
            let mut initialize_params = Map::new();
            initialize_params.insert("protocolVersion".into(), json!(PROTOCOL_VERSION));
            initialize_params.insert("capabilities".into(), json!({}));
            initialize_params.insert("clientInfo".into(), json!({ "name": "Puppetflow", "version": "1.0" }));
            let (result, initialized_session) = post_json_rpc(
                endpoint,
                headers,
                None,
                1,
                "initialize",
                &initialize_params,
                timeout,
                PROTOCOL_VERSION,
            )
            .await?;
            session_id = initialized_session;
            new_session = session_id.is_some();
            protocol_version = result
                .get("protocolVersion")
                .and_then(Value::as_str)
                .filter(|version| !version.is_empty())
                .unwrap_or(PROTOCOL_VERSION)
                .to_owned();
            post_notification(
                endpoint,
                headers,
                session_id.as_deref(),
                "notifications/initialized",
                timeout,
                &protocol_version,
            )
            .await?;
        }
        let (result, _) = post_json_rpc(
            endpoint,
            headers,
            session_id.as_deref(),
            2,
            method,
            params,
            timeout,
            &protocol_version,
        )
        .await?;
        if let (Some(key), Some(id)) = (&cache_key, &session_id) {
            cache::put(
                key,
                json!({ "id": id, "protocol_version": protocol_version }),
                SESSION_TTL_MINUTES.minutes(),
            )
            .await?;
        }

        Ok(result)
    }
    .await;

    if (cache_key.is_none() || (new_session && outcome.is_err()))
        && let Some(id) = session_id.as_deref().filter(|id| !id.is_empty())
    {
        terminate_session(endpoint, headers, id, timeout, &protocol_version).await;
    }

    outcome
}

async fn request_sse(
    endpoint: &str,
    headers: &[(String, String)],
    method: &str,
    params: &Map<String, Value>,
    timeout: i64,
) -> laravel::Result<Map<String, Value>> {
    let deadline = Instant::now() + Duration::from_millis(timeout as u64);
    let stream = pending_request(endpoint, headers, remaining_timeout(deadline)?)
        .await?
        .header("Accept", "text/event-stream")
        .get(endpoint)
        .stream()
        .await
        .map_err(unreachable)?;
    if stream.failed() {
        return Err(sse_failure(stream.status().as_u16(), "connection"));
    }
    let mut events = stream.events();

    let message_endpoint = loop {
        let Some(event) = next_event(&mut events, deadline).await? else {
            return Err(endpoint_error("MCP SSE server did not provide a message endpoint."));
        };
        if event.name() != Some("endpoint") {
            continue;
        }
        let resolved = resolve_url(endpoint, event.data().trim())?;
        let _ = target_guard::request(&resolved).await?;
        break resolved;
    };

    post_sse_message(
        &message_endpoint,
        headers,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "Puppetflow", "version": "1.0" },
            },
        }),
        remaining_timeout(deadline)?,
    )
    .await?;
    read_sse_response(&mut events, 1, deadline).await?;
    post_sse_message(
        &message_endpoint,
        headers,
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        remaining_timeout(deadline)?,
    )
    .await?;
    post_sse_message(
        &message_endpoint,
        headers,
        json!({ "jsonrpc": "2.0", "id": 2, "method": method, "params": params }),
        remaining_timeout(deadline)?,
    )
    .await?;

    read_sse_response(&mut events, 2, deadline).await
}

async fn next_event<S>(events: &mut S, deadline: Instant) -> laravel::Result<Option<client::ServerSentEvent>>
where
    S: laravel::stream::Stream<Item = Result<client::ServerSentEvent, client::Error>> + Unpin,
{
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Ok(None);
    }

    match tokio::time::timeout(remaining, events.next()).await {
        Ok(Some(event)) => Ok(Some(event.map_err(unreachable)?)),
        Ok(None) | Err(_) => Ok(None),
    }
}

async fn read_sse_response<S>(events: &mut S, id: i64, deadline: Instant) -> laravel::Result<Map<String, Value>>
where
    S: laravel::stream::Stream<Item = Result<client::ServerSentEvent, client::Error>> + Unpin,
{
    while let Some(event) = next_event(events, deadline).await? {
        let Ok(Value::Object(decoded)) = event.json::<Value>() else {
            continue;
        };
        if decoded.get("id") != Some(&json!(id)) {
            continue;
        }

        return json_rpc_result(decoded);
    }

    Err(endpoint_error("MCP SSE response timed out."))
}

#[allow(clippy::too_many_arguments)]
async fn post_json_rpc(
    endpoint: &str,
    headers: &[(String, String)],
    session_id: Option<&str>,
    id: i64,
    method: &str,
    params: &Map<String, Value>,
    timeout: i64,
    protocol_version: &str,
) -> laravel::Result<(Map<String, Value>, Option<String>)> {
    let mut request = pending_request(endpoint, headers, timeout)
        .await?
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", protocol_version);
    if let Some(session_id) = session_id {
        request = request.header("Mcp-Session-Id", session_id);
    }
    let response = send(request.post(endpoint).json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    })))
    .await?;
    if session_id.is_some() && response.status() == 404 {
        return Err(InvalidInput::new().with("session", "The MCP session expired.").into());
    }
    let result = decode_response(&response, id)?;
    let returned_session = response
        .header("Mcp-Session-Id")
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| session_id.map(str::to_owned));

    Ok((result, returned_session))
}

async fn post_notification(
    endpoint: &str,
    headers: &[(String, String)],
    session_id: Option<&str>,
    method: &str,
    timeout: i64,
    protocol_version: &str,
) -> laravel::Result<()> {
    let mut request = pending_request(endpoint, headers, timeout)
        .await?
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", protocol_version);
    if let Some(session_id) = session_id {
        request = request.header("Mcp-Session-Id", session_id);
    }
    let response = send(
        request
            .post(endpoint)
            .json(json!({ "jsonrpc": "2.0", "method": method })),
    )
    .await?;
    if response.failed() {
        return Err(endpoint_error(format!(
            "MCP notification failed with HTTP {}.",
            response.status().as_u16()
        )));
    }

    Ok(())
}

/// Ends a session as a best effort, without hiding the original request's outcome.
async fn terminate_session(
    endpoint: &str,
    headers: &[(String, String)],
    session_id: &str,
    timeout: i64,
    protocol_version: &str,
) {
    let Ok(request) = pending_request(endpoint, headers, timeout.min(5000)).await else {
        return;
    };
    let _ = request
        .header("Mcp-Session-Id", session_id)
        .header("MCP-Protocol-Version", protocol_version)
        .delete(endpoint)
        .send()
        .await;
}

fn decode_response(response: &Response, id: i64) -> laravel::Result<Map<String, Value>> {
    if response.failed() {
        if response.status() == 401 {
            return Err(credential_error("MCP authentication failed."));
        }
        return Err(endpoint_error(format!(
            "MCP request failed with HTTP {}.",
            response.status().as_u16()
        )));
    }
    let content_type = response.header("Content-Type").unwrap_or_default().to_lowercase();
    let decoded = if content_type.contains("text/event-stream") {
        decode_sse_text(&response.text(), id)
    } else {
        match response.json::<Value>() {
            Ok(Value::Object(decoded)) => decoded,
            Ok(Value::Array(_)) => Map::new(),
            _ => return Err(endpoint_error("MCP returned an invalid JSON-RPC response.")),
        }
    };

    json_rpc_result(decoded)
}

fn json_rpc_result(mut decoded: Map<String, Value>) -> laravel::Result<Map<String, Value>> {
    if decoded.get("error").is_some_and(|error| !error.is_null()) {
        let message = decoded
            .get("error")
            .and_then(|error| error.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("Unknown MCP error.")
            .to_owned();
        return Err(endpoint_error(message));
    }

    Ok(match decoded.remove("result") {
        Some(Value::Object(result)) => result,
        Some(Value::Array(items)) => items
            .into_iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item))
            .collect(),
        _ => Map::new(),
    })
}

fn decode_sse_text(body: &str, id: i64) -> Map<String, Value> {
    let separator = regex::Regex::new(r"\r\n\r\n|\n\n|\r\r").expect("valid separator");
    for event in separator.split(body.trim()) {
        if let Ok(Value::Object(decoded)) = serde_json::from_str::<Value>(&sse_event_data(event))
            && decoded.get("id") == Some(&json!(id))
        {
            return decoded;
        }
    }

    Map::new()
}

fn sse_event_data(event: &str) -> String {
    let lines = regex::Regex::new(r"\r\n|\r|\n").expect("valid line break");
    lines
        .split(event)
        .filter(|line| !line.is_empty() && !line.starts_with(':'))
        .filter_map(|line| {
            let (field, value) = line.split_once(':').unwrap_or((line, ""));
            (field == "data").then(|| value.strip_prefix(' ').unwrap_or(value).to_owned())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn remaining_timeout(deadline: Instant) -> laravel::Result<i64> {
    let remaining = deadline.saturating_duration_since(Instant::now()).as_millis() as i64;
    if remaining < 1 {
        return Err(endpoint_error("MCP request timed out."));
    }

    Ok(remaining)
}

fn resolve_url(base_url: &str, value: &str) -> laravel::Result<String> {
    if oauth::is_valid_url(value) {
        return Ok(value.to_owned());
    }

    let Some(base) = Url::parse(base_url).ok().filter(|url| url.host_str().is_some()) else {
        return Err(endpoint_error("The MCP SSE base URL is invalid."));
    };
    if value.starts_with("//") {
        return Ok(format!("{}:{value}", base.scheme()));
    }

    let origin = format!(
        "{}://{}{}",
        base.scheme(),
        base.host_str().unwrap_or_default(),
        base.port().map(|port| format!(":{port}")).unwrap_or_default()
    );
    if value.starts_with('/') {
        return Ok(format!("{origin}{value}"));
    }

    let base_path = base.path();
    let directory = match base_path.rfind('/') {
        Some(0) | None => "",
        Some(index) => &base_path[..index],
    };
    let directory = directory.trim_matches(['/', '.']);
    let prefix = if directory.is_empty() {
        "/".to_owned()
    } else {
        format!("/{directory}/")
    };

    Ok(format!("{origin}{prefix}{}", value.trim_start_matches('/')))
}

async fn post_sse_message(
    endpoint: &str,
    headers: &[(String, String)],
    payload: Value,
    timeout: i64,
) -> laravel::Result<()> {
    let response = send(
        pending_request(endpoint, headers, timeout)
            .await?
            .post(endpoint)
            .json(payload),
    )
    .await?;
    if response.failed() {
        return Err(sse_failure(response.status().as_u16(), "message"));
    }

    Ok(())
}

fn sse_failure(status: u16, operation: &str) -> laravel::Error {
    if status == 401 {
        return credential_error("MCP authentication failed.");
    }

    endpoint_error(format!("MCP SSE {operation} failed with HTTP {status}."))
}

async fn authentication_headers(
    credential: Option<&McpCredential>,
    force_oauth_refresh: bool,
) -> laravel::Result<Vec<(String, String)>> {
    let Some(credential) = credential else {
        return Ok(Vec::new());
    };
    let config = credential::config(credential).await?;

    match credential.authentication.as_str() {
        "bearer" => Ok(vec![(
            "Authorization".into(),
            format!("Bearer {}", required_string(&config, "token")?),
        )]),
        "header" => single_authentication_header(&config),
        "multipleHeaders" => multiple_authentication_headers(&config),
        "mcpOAuth2" => Ok(vec![(
            "Authorization".into(),
            format!("Bearer {}", oauth::access_token(credential, force_oauth_refresh).await?),
        )]),
        _ => Err(credential_error("Unsupported MCP authentication type.")),
    }
}

fn single_authentication_header(config: &Map<String, Value>) -> laravel::Result<Vec<(String, String)>> {
    let name = required_string(config, "name")?;
    if !header_validator::valid_name(&json!(name)) {
        return Err(credential_error(
            "MCP credential contains an invalid or reserved header name.",
        ));
    }

    Ok(vec![(name, required_string(config, "value")?)])
}

fn multiple_authentication_headers(config: &Map<String, Value>) -> laravel::Result<Vec<(String, String)>> {
    let mut headers = Vec::new();
    let mut names = HashSet::new();
    let entries: Vec<&Value> = match config.get("headers") {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(Value::Object(items)) => items.values().collect(),
        _ => Vec::new(),
    };
    for header in entries {
        let Some(header) = header.as_object() else {
            return Err(credential_error(
                "MCP credential contains an invalid or reserved header name.",
            ));
        };
        let name_value = header.get("name").cloned().unwrap_or(Value::Null);
        if !header_validator::valid_name(&name_value) {
            return Err(credential_error(
                "MCP credential contains an invalid or reserved header name.",
            ));
        }
        let name = name_value.as_str().unwrap_or_default().trim().to_owned();
        if !names.insert(header_validator::normalized_name(&name)) {
            return Err(credential_error(
                "MCP credential contains duplicate authentication headers.",
            ));
        }
        let value = required_string(header, "value")?;
        match headers
            .iter_mut()
            .find(|(existing, _): &&mut (String, String)| *existing == name)
        {
            Some(existing) => existing.1 = value,
            None => headers.push((name, value)),
        }
    }
    if headers.is_empty() {
        return Err(credential_error("MCP credential contains no authentication headers."));
    }

    Ok(headers)
}

fn required_string(config: &Map<String, Value>, key: &str) -> laravel::Result<String> {
    config
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| credential_error(format!("MCP credential is missing {key}.")))
}

async fn pending_request(
    endpoint: &str,
    headers: &[(String, String)],
    timeout: i64,
) -> laravel::Result<PendingRequest> {
    let seconds = (timeout.max(1) as u64).div_ceil(1000).max(1) as i64;

    Ok(target_guard::request(endpoint)
        .await?
        .headers(headers.iter().map(|(name, value)| (name.as_str(), value.as_str())))
        .timeout(seconds.seconds()))
}

async fn send(request: PendingRequest) -> laravel::Result<Response> {
    request.send().await.map_err(unreachable)
}

/// A connection failure becomes the same validation error PHP shows for a `ConnectionException`;
/// other client failures pass through.
fn unreachable(error: client::Error) -> laravel::Error {
    match &error {
        client::Error::Connection(connection) => {
            endpoint_error(format!("The MCP server could not be reached: {connection}"))
        }
        _ => error.into(),
    }
}

fn session_cache_key(session_key: &str) -> String {
    format!(
        "mcp-client-session:{}",
        hex::encode(Sha256::digest(session_key.as_bytes()))
    )
}

/// Whether the error is a validation failure with a message for `field`.
pub fn has_error(error: &laravel::Error, field: &str) -> bool {
    error
        .downcast_ref::<InvalidInput>()
        .is_some_and(|invalid| invalid.errors().contains_key(field))
}

fn endpoint_error(message: impl Into<String>) -> laravel::Error {
    InvalidInput::new().with("endpoint", message).into()
}

fn credential_error(message: impl Into<String>) -> laravel::Error {
    InvalidInput::new().with("credential", message).into()
}
