use laravel::db;
use laravel::model::{create, update};
use serde_json::{Map, Value};

use crate::config::puppetflow::Puppetflow;
use crate::models::{Flow, FlowTrigger, Workspace, WorkspaceProxy};

const SCHEMES: [&str; 4] = ["http", "https", "socks4", "socks5"];
const PHP_WHITESPACE: [char; 6] = [' ', '\t', '\n', '\r', '\0', '\x0B'];

struct Definition {
    key: String,
    label: String,
    scheme: String,
    host: String,
    port: i64,
    country_code: Option<String>,
    group: Option<String>,
    username: Option<String>,
    password: Option<String>,
}

/// Mirrors the `MANAGED_PROXIES` configuration into the workspace's env-managed proxies. Flows and
/// triggers pinned to a removed proxy lose their proxy. Invalid configuration leaves every
/// managed proxy untouched.
pub async fn sync_for_workspace(workspace: &Workspace) -> laravel::Result<()> {
    let Some(definitions) = definitions() else {
        return Ok(());
    };

    if definitions.is_empty()
        && !WorkspaceProxy::query()
            .filter(WorkspaceProxy::workspace_id.eq(&workspace.id))
            .filter(WorkspaceProxy::managed_by_env.eq(true))
            .exists()
            .await?
    {
        return Ok(());
    }

    let labels: Vec<String> = definitions.iter().map(|definition| definition.label.clone()).collect();
    if !labels.is_empty() {
        let conflicting_label: Option<String> = WorkspaceProxy::query()
            .filter(WorkspaceProxy::workspace_id.eq(&workspace.id))
            .filter(WorkspaceProxy::managed_by_env.eq(false))
            .filter(WorkspaceProxy::label.is_in(&labels))
            .value(WorkspaceProxy::label)
            .await?;
        if let Some(label) = conflicting_label {
            tracing::warn!(
                workspace_id = %workspace.id,
                label = %label,
                "Managed proxies were not synchronized because a workspace proxy already uses a configured label."
            );

            return Ok(());
        }
    }

    db::transaction_with_attempts(3, async |_| {
        let configured_keys: Vec<String> = definitions.iter().map(|definition| definition.key.clone()).collect();
        let mut stale = WorkspaceProxy::query()
            .filter(WorkspaceProxy::workspace_id.eq(&workspace.id))
            .filter(WorkspaceProxy::managed_by_env.eq(true));
        if !configured_keys.is_empty() {
            stale = stale.filter(WorkspaceProxy::managed_key.is_not_in(&configured_keys));
        }
        let stale_ids: Vec<i64> = stale.lock_for_update().pluck(WorkspaceProxy::id).await?;

        if !stale_ids.is_empty() {
            update!(Flow::query()
                .filter(Flow::workspace_id.eq(&workspace.id))
                .filter(Flow::workspace_proxy_id.is_in(&stale_ids)) {
                proxy_mode: "none",
                workspace_proxy_id: None::<i64>,
            })
            .await?;
            // Triggers pinned to a stale proxy fall back to the flow proxy settings.
            update!(FlowTrigger::query().filter(FlowTrigger::workspace_proxy_id.is_in(&stale_ids)) {
                proxy_mode: None::<String>,
                workspace_proxy_id: None::<i64>,
            })
            .await?;
            WorkspaceProxy::query()
                .filter(WorkspaceProxy::id.is_in(&stale_ids))
                .delete()
                .await?;
        }

        for definition in &definitions {
            let port = i16::try_from(definition.port).map_err(|error| laravel::Error::msg(error.to_string()))?;
            let existing = WorkspaceProxy::query()
                .filter(WorkspaceProxy::workspace_id.eq(&workspace.id))
                .filter(WorkspaceProxy::managed_key.eq(&definition.key))
                .first()
                .await?;

            match existing {
                Some(mut proxy) => {
                    update!(proxy {
                        user_id: None::<String>,
                        team_id: None::<String>,
                        label: &definition.label,
                        visibility: "workspace",
                        group: definition.group.clone(),
                        managed_by_env: true,
                        scheme: &definition.scheme,
                        host: &definition.host,
                        port,
                        country_code: definition.country_code.clone(),
                        username: definition.username.clone(),
                        password: definition.password.clone(),
                    })
                    .await?;
                }
                None => {
                    create!(WorkspaceProxy {
                        workspace_id: &workspace.id,
                        managed_key: &definition.key,
                        label: &definition.label,
                        visibility: "workspace",
                        group: definition.group.clone(),
                        managed_by_env: true,
                        scheme: &definition.scheme,
                        host: &definition.host,
                        port,
                        country_code: definition.country_code.clone(),
                        username: definition.username.clone(),
                        password: definition.password.clone(),
                        ..
                    })
                    .await?;
                }
            }
        }

        Ok(())
    })
    .await
}

/// The configured proxies, or `None` when the configuration is invalid.
fn definitions() -> Option<Vec<Definition>> {
    let configured = laravel::config().section::<Puppetflow>().managed_proxies.clone();
    if php_trim(&configured).is_empty() {
        return Some(Vec::new());
    }

    let decoded: Value = match serde_json::from_str(&configured) {
        Ok(decoded) => decoded,
        Err(error) => {
            log_invalid_configuration(&error.to_string());
            return None;
        }
    };
    let Value::Array(entries) = decoded else {
        log_invalid_configuration("The value must be a JSON array.");
        return None;
    };

    let mut definitions: Vec<Definition> = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let Some(definition) = entry.as_object().and_then(normalize) else {
            log_invalid_configuration(&format!("Entry {index} is invalid."));
            return None;
        };
        if definitions
            .iter()
            .any(|existing| existing.key == definition.key || existing.label == definition.label)
        {
            log_invalid_configuration(&format!("Entry {index} duplicates a key or label."));
            return None;
        }

        definitions.push(definition);
    }

    Some(definitions)
}

fn normalize(entry: &Map<String, Value>) -> Option<Definition> {
    let field = |name: &str| entry.get(name).filter(|value| !value.is_null());
    let label = trimmed_string(field("label"))?;
    let key = match field("key") {
        Some(key) => trimmed_string(Some(key))?,
        None => label.clone(),
    };
    let scheme = trimmed_string(field("scheme")).filter(|scheme| SCHEMES.contains(&scheme.as_str()))?;
    let host = trimmed_string(field("host")).unwrap_or_default();
    let host = host.trim_matches(['[', ']']).to_owned();
    let port = field("port")
        .and_then(Value::as_i64)
        .filter(|port| (1..=65535).contains(port))?;
    let country_code = trimmed_string(field("country_code"));
    let group = trimmed_string(field("group"));
    let username = trimmed_string(field("username"));
    let password = match field("password") {
        None => None,
        Some(Value::String(password)) => Some(password.clone()),
        Some(_) => return None,
    };

    if label.len() > 255
        || key.len() > 255
        || host.is_empty()
        || host.len() > 255
        || !valid_host(&host)
        || country_code
            .as_deref()
            .is_some_and(|code| code.len() != 2 || !code.chars().all(|c| c.is_ascii_alphabetic()))
        || group.as_deref().is_some_and(|group| group.len() > 255)
        || username.as_deref().is_some_and(|username| username.len() > 1000)
        || password.as_deref().is_some_and(|password| password.len() > 4000)
        || (username.is_none() && password.as_deref().is_some_and(|password| !password.is_empty()))
    {
        return None;
    }

    Some(Definition {
        key,
        label,
        scheme,
        host,
        port,
        country_code: country_code.map(|code| code.to_uppercase()),
        group,
        password: username.as_ref().map(|_| password.unwrap_or_default()),
        username,
    })
}

fn valid_host(host: &str) -> bool {
    if host.chars().any(|c| c.is_whitespace() || c == '/' || c == '@') {
        return false;
    }
    if host.chars().all(|c| c.is_ascii_hexdigit() || c == ':') {
        return true;
    }

    let bytes = host.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
        && bytes
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'.' || *c == b'-')
}

fn trimmed_string(value: Option<&Value>) -> Option<String> {
    let value = php_trim(value?.as_str()?);

    (!value.is_empty()).then(|| value.to_owned())
}

fn php_trim(value: &str) -> &str {
    value.trim_matches(PHP_WHITESPACE)
}

fn log_invalid_configuration(reason: &str) {
    tracing::warn!(
        reason,
        "MANAGED_PROXIES contains invalid JSON configuration. Existing managed proxies were preserved."
    );
}
