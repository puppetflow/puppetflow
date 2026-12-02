// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::sync::Arc;

use indexmap::IndexMap;
use laravel::db;
use laravel::model::update;
use serde::Serialize;

use crate::config::puppetflow::{FeatureFlags, Puppetflow};
use crate::enums::IntegrationCategoryEnum;
use crate::models::{
    AiModel, Integration, Mailbox, MailboxDomain, MailboxWatcher, McpAccessToken, McpCredential, McpOauthClient,
    McpOauthConnection, NotificationChannel, Snippet, UserVariable, WorkspaceMcpSetting,
};
use crate::proprietary::dto::licensing::LicenseFeatureFlagValue;
use crate::proprietary::models::PrivateLibrary;
use crate::proprietary::services::licensing::manager;

const DISABLED_FEATURE_MESSAGE: &str = "This feature is not available on your instance.";

const ENABLED_DEFAULTS: [(&str, bool); 18] = [
    ("snippets_enabled", true),
    ("variables_enabled", true),
    ("run_metadata_search_enabled", false),
    ("mcp_enabled", true),
    ("messenger_enabled", true),
    ("mailbox_enabled", true),
    ("ai_enabled", true),
    ("live_view_enabled", true),
    ("recording_enabled", true),
    ("teams_enabled", false),
    ("workspace_sharing_enabled", false),
    ("two_factor_enforcement_enabled", false),
    ("vaults_enabled", false),
    ("vcs_enabled", false),
    ("private_libraries_enabled", false),
    ("whitelabel_enabled", false),
    ("sso_enabled", false),
    ("github_stargazers", true),
];

const LIMIT_DEFAULTS: [(&str, i64); 8] = [
    ("workspace_limit", -1),
    ("concurrent_runs_limit", -1),
    ("maximum_retention_limit", 0),
    ("maximum_timeout_seconds", 0),
    ("maximum_retries_limit", 5),
    ("cycle_freq", 0),
    ("cycle_runs_limit", 0),
    ("instance_storage_limit_bytes", 0),
];

pub type FlagValue = LicenseFeatureFlagValue;

pub type Flags = IndexMap<String, FlagValue>;

/// The flags in effect: defaults, then the `FF_*` configuration, then a usable license's entitlements.
/// A usable license turns off every feature it doesn't grant explicitly.
#[laravel::once]
pub async fn all() -> laravel::Result<Arc<Flags>> {
    let mut flags = Flags::new();
    for (key, value) in ENABLED_DEFAULTS {
        flags.insert(key.to_owned(), FlagValue::Bool(value));
    }
    for (key, value) in LIMIT_DEFAULTS {
        flags.insert(key.to_owned(), FlagValue::Int(value));
    }
    flags.insert("promote_disabled_features".to_owned(), FlagValue::Bool(true));
    flags.insert(
        "promote_disabled_features_reason".to_owned(),
        FlagValue::String("Upgrade your plan to unlock this feature.".to_owned()),
    );
    flags.extend(configured(&laravel::config().section::<Puppetflow>().feature_flags));

    if let Some(licensed) = manager::applicable_feature_flags().await? {
        for (key, _) in ENABLED_DEFAULTS {
            flags.insert(key.to_owned(), FlagValue::Bool(false));
        }
        flags.extend(licensed);
    }

    Ok(Arc::new(flags))
}

fn configured(config: &FeatureFlags) -> Vec<(String, FlagValue)> {
    let bools = [
        ("snippets_enabled", config.snippets_enabled),
        ("variables_enabled", config.variables_enabled),
        ("mcp_enabled", config.mcp_enabled),
        ("messenger_enabled", config.messenger_enabled),
        ("live_view_enabled", config.live_view_enabled),
        ("mailbox_enabled", config.mailbox_enabled),
        ("ai_enabled", config.ai_enabled),
        ("run_metadata_search_enabled", config.run_metadata_search_enabled),
        ("private_libraries_enabled", config.private_libraries_enabled),
        ("vaults_enabled", config.vaults_enabled),
        ("vcs_enabled", config.vcs_enabled),
        ("recording_enabled", config.recording_enabled),
        ("teams_enabled", config.teams_enabled),
        ("workspace_sharing_enabled", config.workspace_sharing_enabled),
        ("two_factor_enforcement_enabled", config.two_factor_enforcement_enabled),
        ("whitelabel_enabled", config.whitelabel_enabled),
        ("sso_enabled", config.sso_enabled),
    ];
    let limits = [
        ("workspace_limit", config.workspace_limit),
        ("concurrent_runs_limit", config.concurrent_runs_limit),
        ("maximum_retention_limit", config.maximum_retention_limit),
        ("maximum_timeout_seconds", config.maximum_timeout_seconds),
        ("maximum_retries_limit", config.maximum_retries_limit),
    ];

    let mut flags: Vec<(String, FlagValue)> = Vec::new();
    flags.extend(
        bools
            .into_iter()
            .map(|(key, value)| (key.to_owned(), FlagValue::Bool(value))),
    );
    flags.extend(
        limits
            .into_iter()
            .map(|(key, value)| (key.to_owned(), FlagValue::Int(value))),
    );
    if let Some(epoch) = &config.cycle_epoch {
        flags.push(("cycle_epoch".to_owned(), FlagValue::String(epoch.clone())));
    }
    flags.extend([
        ("cycle_freq".to_owned(), FlagValue::Int(config.cycle_freq)),
        ("cycle_runs_limit".to_owned(), FlagValue::Int(config.cycle_runs_limit)),
        (
            "instance_storage_limit_bytes".to_owned(),
            FlagValue::Int(config.instance_storage_limit_bytes),
        ),
        (
            "promote_disabled_features".to_owned(),
            FlagValue::Bool(config.promote_disabled_features),
        ),
        (
            "promote_disabled_features_reason".to_owned(),
            FlagValue::String(config.promote_disabled_features_reason.clone()),
        ),
    ]);

    flags
}

/// Whether a flag is on. Unknown flags are on.
pub async fn enabled(flag: &str) -> laravel::Result<bool> {
    Ok(all().await?.get(flag).is_none_or(is_truthy))
}

/// A numeric flag, or -1 when unknown or not numeric.
pub async fn limit(flag: &str) -> laravel::Result<i64> {
    Ok(all().await?.get(flag).map_or(-1, |value| as_int(value).unwrap_or(-1)))
}

pub(crate) fn as_int(value: &FlagValue) -> Option<i64> {
    match value {
        FlagValue::Int(value) => Some(*value),
        FlagValue::String(value) => {
            let value = value.trim();
            value
                .parse::<i64>()
                .ok()
                .or_else(|| value.parse::<f64>().ok().map(|value| value as i64))
        }
        FlagValue::Bool(_) => None,
    }
}

fn is_truthy(value: &FlagValue) -> bool {
    match value {
        FlagValue::Bool(value) => *value,
        FlagValue::Int(value) => *value == 1,
        FlagValue::String(value) => {
            matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes")
        }
    }
}

pub async fn maximum_retention_limit() -> laravel::Result<i64> {
    Ok(limit("maximum_retention_limit").await?.max(0))
}

pub async fn maximum_timeout_seconds() -> laravel::Result<i64> {
    Ok(limit("maximum_timeout_seconds").await?.max(0))
}

pub async fn maximum_retries_limit() -> laravel::Result<i64> {
    Ok(limit("maximum_retries_limit").await?.max(0))
}

pub async fn teams_enabled() -> laravel::Result<bool> {
    enabled("teams_enabled").await
}

pub async fn workspace_sharing_enabled() -> laravel::Result<bool> {
    enabled("workspace_sharing_enabled").await
}

/// The scopes a resource may use, where `owner_scope` names the owner-level scope (`owner` or `user`).
pub async fn allowed_scopes(owner_scope: &str) -> laravel::Result<Vec<String>> {
    let mut scopes = vec![owner_scope.to_owned()];
    if workspace_sharing_enabled().await? {
        scopes.push("workspace".to_owned());
    }
    if teams_enabled().await? {
        scopes.push("team".to_owned());
    }

    Ok(scopes)
}

/// Whether workspace roles (admin/manager) are honored. When off, every member is a plain member and
/// only instance admins keep elevated powers.
pub async fn sharing_roles_enabled() -> laravel::Result<bool> {
    workspace_sharing_enabled().await
}

pub async fn workspace_role_grants_admin(role: Option<&str>) -> laravel::Result<bool> {
    Ok(sharing_roles_enabled().await? && role == Some("admin"))
}

pub async fn promote_disabled_features() -> laravel::Result<bool> {
    Ok(all().await?.get("promote_disabled_features").is_some_and(is_truthy))
}

pub async fn disabled_feature_message() -> laravel::Result<String> {
    let reason = match all().await?.get("promote_disabled_features_reason") {
        Some(FlagValue::String(reason)) => reason.trim().to_owned(),
        Some(FlagValue::Int(reason)) => reason.to_string(),
        Some(FlagValue::Bool(true)) => "1".to_owned(),
        _ => String::new(),
    };

    Ok(if reason.is_empty() {
        DISABLED_FEATURE_MESSAGE.to_owned()
    } else {
        format!("{DISABLED_FEATURE_MESSAGE} {reason}")
    })
}

/// The flags the frontend receives.
#[derive(Clone, Debug, Serialize)]
pub struct FrontendSettings {
    pub snippets_enabled: bool,
    pub variables_enabled: bool,
    pub run_metadata_search_enabled: bool,
    pub mcp_enabled: bool,
    pub private_libraries_enabled: bool,
    pub vaults_enabled: bool,
    pub messenger_enabled: bool,
    pub mailbox_enabled: bool,
    pub ai_enabled: bool,
    pub vcs_enabled: bool,
    pub recording_enabled: bool,
    pub live_view_enabled: bool,
    pub teams_enabled: bool,
    pub workspace_sharing_enabled: bool,
    pub two_factor_enforcement_enabled: bool,
    pub whitelabel_enabled: bool,
    pub sso_enabled: bool,
    pub github_stargazers: bool,
    pub workspace_limit: i64,
    pub concurrent_runs_limit: i64,
    pub maximum_retention_limit: i64,
    pub maximum_timeout_seconds: i64,
    pub maximum_retries_limit: i64,
    pub max_flow_timeout_seconds: i64,
    pub promote_disabled_features: bool,
    pub disabled_feature_message: String,
}

pub async fn frontend_settings() -> laravel::Result<FrontendSettings> {
    Ok(FrontendSettings {
        snippets_enabled: enabled("snippets_enabled").await?,
        variables_enabled: enabled("variables_enabled").await?,
        run_metadata_search_enabled: enabled("run_metadata_search_enabled").await?,
        mcp_enabled: enabled("mcp_enabled").await?,
        private_libraries_enabled: enabled("private_libraries_enabled").await?,
        vaults_enabled: enabled("vaults_enabled").await?,
        messenger_enabled: enabled("messenger_enabled").await?,
        mailbox_enabled: enabled("mailbox_enabled").await?,
        ai_enabled: enabled("ai_enabled").await?,
        vcs_enabled: enabled("vcs_enabled").await?,
        recording_enabled: enabled("recording_enabled").await?,
        live_view_enabled: enabled("live_view_enabled").await?,
        teams_enabled: enabled("teams_enabled").await?,
        workspace_sharing_enabled: enabled("workspace_sharing_enabled").await?,
        two_factor_enforcement_enabled: enabled("two_factor_enforcement_enabled").await?,
        whitelabel_enabled: enabled("whitelabel_enabled").await?,
        sso_enabled: enabled("sso_enabled").await?,
        github_stargazers: enabled("github_stargazers").await?,
        workspace_limit: limit("workspace_limit").await?,
        concurrent_runs_limit: limit("concurrent_runs_limit").await?,
        maximum_retention_limit: maximum_retention_limit().await?,
        maximum_timeout_seconds: maximum_timeout_seconds().await?,
        maximum_retries_limit: maximum_retries_limit().await?,
        max_flow_timeout_seconds: maximum_timeout_seconds().await?,
        promote_disabled_features: promote_disabled_features().await?,
        disabled_feature_message: disabled_feature_message().await?,
    })
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct StaleSync {
    pub enabled: bool,
    pub stale: bool,
    pub updated: u64,
}

pub async fn ensure_fresh_resources() -> laravel::Result<()> {
    sync_stale_states().await?;

    Ok(())
}

macro_rules! sync_model {
    ($model:ident, $enabled:expr) => {{
        let enabled: bool = $enabled;
        let updated = update!($model::query().filter($model::stale.eq(enabled)) { stale: !enabled }).await?;

        StaleSync { enabled, stale: !enabled, updated: updated as u64 }
    }};
}

/// Marks the resources of disabled features stale, and unmarks those of enabled ones.
pub async fn sync_stale_states() -> laravel::Result<IndexMap<&'static str, StaleSync>> {
    let mut summary = IndexMap::new();
    let mcp_enabled = enabled("mcp_enabled").await?;
    let ai_enabled = enabled("ai_enabled").await?;
    let mailbox_enabled = enabled("mailbox_enabled").await?;

    summary.insert("snippets", sync_model!(Snippet, enabled("snippets_enabled").await?));
    summary.insert(
        "user_variables",
        sync_model!(UserVariable, enabled("variables_enabled").await?),
    );
    summary.insert(
        "private_libraries",
        sync_model!(PrivateLibrary, enabled("private_libraries_enabled").await?),
    );
    summary.insert(
        "notification_channels",
        sync_model!(NotificationChannel, enabled("messenger_enabled").await?),
    );
    summary.insert("ai_models", sync_model!(AiModel, ai_enabled));
    summary.insert("mailbox_domains", sync_model!(MailboxDomain, mailbox_enabled));
    summary.insert("mailboxes", sync_model!(Mailbox, mailbox_enabled));
    summary.insert("mailbox_watchers", sync_model!(MailboxWatcher, mailbox_enabled));
    summary.insert("workspace_mcp_settings", sync_model!(WorkspaceMcpSetting, mcp_enabled));
    summary.insert("mcp_access_tokens", sync_model!(McpAccessToken, mcp_enabled));
    summary.insert("mcp_oauth_clients", sync_model!(McpOauthClient, mcp_enabled));
    summary.insert("mcp_oauth_connections", sync_model!(McpOauthConnection, mcp_enabled));
    summary.insert("mcp_credentials", sync_model!(McpCredential, mcp_enabled && ai_enabled));

    summary.insert(
        "vault_integrations",
        sync_integrations(IntegrationCategoryEnum::Vault, None, enabled("vaults_enabled").await?).await?,
    );
    summary.insert(
        "ai_integrations",
        sync_integrations(IntegrationCategoryEnum::Ai, None, ai_enabled).await?,
    );
    summary.insert(
        "messenger_integrations",
        sync_integrations(
            IntegrationCategoryEnum::Messenger,
            None,
            enabled("messenger_enabled").await?,
        )
        .await?,
    );
    summary.insert(
        "repository_integrations",
        sync_integrations(IntegrationCategoryEnum::Repository, None, enabled("vcs_enabled").await?).await?,
    );
    summary.insert(
        "mailbox_integrations",
        sync_integrations(IntegrationCategoryEnum::Other, Some("mailbox"), mailbox_enabled).await?,
    );

    Ok(summary)
}

async fn sync_integrations(
    category: IntegrationCategoryEnum,
    provider: Option<&str>,
    enabled: bool,
) -> laravel::Result<StaleSync> {
    let mut query = Integration::query().filter(Integration::category.eq(category) & Integration::stale.eq(enabled));
    if let Some(provider) = provider {
        query = query.filter(Integration::provider.eq(provider));
    }
    let updated = update!(query { stale: !enabled }).await?;

    Ok(StaleSync {
        enabled,
        stale: !enabled,
        updated: updated as u64,
    })
}

/// Fails with a 404 carrying the disabled-feature message when `flag` is off.
pub async fn abort_if_disabled(flag: &str) -> laravel::Result<()> {
    if enabled(flag).await? {
        return Ok(());
    }

    Err(laravel::abort_with(404, disabled_feature_message().await?))
}

pub fn abort_if_stale(stale: bool) -> laravel::Result<()> {
    laravel::abort_if(stale, 404)
}

pub async fn abort_if_integration_unavailable(integration: &Integration) -> laravel::Result<()> {
    abort_if_disabled(flag_for_integration_category(integration.category.value())).await?;

    abort_if_stale(integration.stale)
}

pub fn flag_for_integration_category(category: &str) -> &'static str {
    match category {
        "ai" => "ai_enabled",
        "vault" => "vaults_enabled",
        "messenger" => "messenger_enabled",
        "repository" => "vcs_enabled",
        _ => "other_enabled",
    }
}

pub async fn abort_if_workspace_limit_reached() -> laravel::Result<()> {
    let limit = limit("workspace_limit").await?;
    if limit < 0 {
        return Ok(());
    }

    let count = db::table("workspaces").count().await?;
    if i64::try_from(count).unwrap_or(i64::MAX) >= limit {
        return Err(laravel::abort_with(403, "Workspace limit reached."));
    }

    Ok(())
}
