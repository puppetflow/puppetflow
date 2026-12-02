pub mod account;
pub mod admin;
pub mod ai_models;
pub mod api;
pub mod auth;
pub mod channels;
pub mod data_tables;
pub mod flows;
pub mod integrations;
pub mod library;
pub mod licensing;
pub mod mailboxes;
pub mod mcp;
pub mod media;
pub mod notification_channels;
pub mod public_api;
pub mod runner_api;
pub mod runs;
pub mod snippets;
pub mod sso;
pub mod variables;
pub mod web;
pub mod workspaces;

use laravel::config::Config;

use crate::config::app::AppSettings;
use crate::config::license::License;
use crate::config::puppetflow::Puppetflow;

/// The settings that decide which routes exist and how they're throttled, read once at boot.
#[derive(Clone, Copy, Debug)]
pub struct RouteSettings {
    pub safe_mode: bool,
    pub managed_license: bool,
    pub trigger_rate_limit: u32,
    pub repository_webhook_rate_limit: u32,
}

impl RouteSettings {
    pub fn from_config(config: &Config) -> Self {
        let puppetflow = config.section::<Puppetflow>();
        let per_minute = |limit: i64| u32::try_from(limit.max(1)).unwrap_or(u32::MAX);

        Self {
            safe_mode: config.section::<AppSettings>().safe_mode,
            managed_license: config.section::<License>().managed_license,
            trigger_rate_limit: per_minute(puppetflow.trigger_rate_limit_per_minute),
            repository_webhook_rate_limit: per_minute(puppetflow.repository_webhook_rate_limit_per_minute),
        }
    }
}
