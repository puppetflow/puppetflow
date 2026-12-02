use laravel::cache;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::models::{Flow, FlowTrigger, User, Workspace, WorkspaceProxy};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use};
use crate::services::flow::proxy_filters;
use crate::services::workspace::managed_proxies;

pub const MODES: [&str; 3] = ["none", "auto", "specific"];

/// The proxy chosen for one run, replacing the flow's proxy settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyOverride {
    pub mode: String,
    pub workspace_proxy_id: Option<i64>,
}

impl ProxyOverride {
    pub fn from_request(mode: Option<&str>, workspace_proxy_id: Option<i64>) -> Option<Self> {
        let mode = mode.filter(|mode| MODES.contains(mode))?;

        Some(Self {
            mode: mode.to_owned(),
            workspace_proxy_id: if mode == "specific" { workspace_proxy_id } else { None },
        })
    }

    pub fn from_trigger(trigger: &FlowTrigger) -> Option<Self> {
        let mode = trigger.proxy_mode.as_deref().filter(|mode| MODES.contains(mode))?;

        Some(Self {
            mode: mode.to_owned(),
            workspace_proxy_id: if mode == "specific" {
                trigger.workspace_proxy_id
            } else {
                None
            },
        })
    }
}

impl WorkspaceProxy {
    /// The proxy URL without credentials, with IPv6 hosts bracketed.
    pub fn server(&self) -> String {
        let host = if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };

        format!("{}://{host}:{}", self.scheme, self.port)
    }
}

/// Resolves the proxy snapshot of a run. An override replaces the flow proxy mode and proxy; the
/// auto mode still applies the flow pool filters.
pub async fn resolve(flow: &mut Flow, user: &User, proxy_override: Option<&ProxyOverride>) -> laravel::Result<Value> {
    let mode_of = |flow: &Flow| match proxy_override {
        Some(proxy_override) => proxy_override.mode.clone(),
        None if flow.proxy_mode.is_empty() => "none".to_owned(),
        None => flow.proxy_mode.clone(),
    };
    if mode_of(flow) == "none" {
        return Ok(json!({ "mode": "none" }));
    }

    let workspace = Workspace::find(&flow.workspace_id)
        .await?
        .ok_or_else(|| laravel::Error::msg("Flow workspace could not be resolved."))?;
    managed_proxies::sync_for_workspace(&workspace).await?;
    // Syncing managed proxies may have reset the flow proxy settings.
    *flow = Flow::find(&flow.id).await?.ok_or_else(|| laravel::abort(404))?;
    let mode = mode_of(flow);
    if mode == "none" {
        return Ok(json!({ "mode": "none" }));
    }

    let context = AuthorizationContext::for_workspace(user, &flow.workspace_id).await?;
    let usable = shared_use(
        &context,
        &SharedColumns::of("workspace_proxies")
            .scope("visibility")
            .always_visible("managed_by_env"),
    );

    if mode == "specific" {
        let proxy_id = match proxy_override {
            Some(proxy_override) => proxy_override.workspace_proxy_id,
            None => flow.workspace_proxy_id,
        };
        let proxy = match proxy_id {
            Some(proxy_id) => {
                WorkspaceProxy::query()
                    .filter(WorkspaceProxy::id.eq(proxy_id))
                    .filter(usable)
                    .first()
                    .await?
            }
            None => None,
        };
        let Some(proxy) = proxy else {
            return Err(InvalidInput::new()
                .with(
                    "proxy",
                    if proxy_override.is_some() {
                        "The proxy selected for this run is not available to the user running it."
                    } else {
                        "The proxy assigned to this flow is not available to the user running it."
                    },
                )
                .into());
        };

        return Ok(snapshot(&proxy, proxy_override.is_some()));
    }

    if mode != "auto" {
        return Err(InvalidInput::new()
            .with("proxy", "The flow has an invalid proxy mode.")
            .into());
    }

    let mut query = WorkspaceProxy::query()
        .filter(usable)
        .order_by(WorkspaceProxy::id.asc());
    let filters = proxy_filters::condition("workspace_proxies", flow.proxy_filter_rules.as_ref())?;
    let has_filters = filters.is_some();
    if let Some(filters) = filters {
        query = query.filter(filters);
    }
    let proxies = query.get().await?;
    if proxies.is_empty() {
        return Err(InvalidInput::new()
            .with(
                "proxy",
                if has_filters {
                    "No proxy available to the user running this flow matches the configured pool filters."
                } else {
                    "Auto proxy routing requires at least one proxy available to the user running this flow."
                },
            )
            .into());
    }

    let ids: Vec<String> = proxies.iter().map(|proxy| proxy.id.to_string()).collect();
    let pool_key = hex::encode(Sha256::digest(ids.join(",").as_bytes()));
    let prefix = format!("puppetflow:proxies:{}:{pool_key}", flow.workspace_id);
    let count = proxies.len();
    let index = cache::lock(&format!("{prefix}:routing"), 10.seconds())?
        .block(10.seconds())
        .get(async || {
            let cursor_key = format!("{prefix}:cursor");
            let cursor = cache::get::<Value>(&cursor_key)
                .await?
                .and_then(|raw| crate::support::coerce::to_int(&raw))
                .unwrap_or(0)
                .max(0) as usize;
            cache::put(&cursor_key, (cursor + 1) % count, (365 * 10).days()).await?;

            Ok(cursor % count)
        })
        .await?;

    Ok(snapshot(&proxies[index], proxy_override.is_some()))
}

fn snapshot(proxy: &WorkspaceProxy, overridden: bool) -> Value {
    json!({
        "mode": "proxy",
        "id": proxy.id,
        "label": proxy.label,
        "server": proxy.server(),
        "username": proxy.username.as_ref().map(|username| username.to_string()),
        "password": proxy.password.as_ref().map(|password| password.to_string()),
        "overridden": overridden,
    })
}
