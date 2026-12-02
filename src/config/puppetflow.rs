use laravel::config::{Env, Section};

macro_rules! at_least {
    ($($name:ident: $variable:literal, $default:expr, $minimum:expr;)*) => {
        $(
            fn $name(env: &Env) -> Option<i64> {
                Some(env.get::<i64>($variable).unwrap_or($default).max($minimum))
            }
        )*
    };
}

at_least! {
    max_flow_timeout_seconds: "FLOW_MAX_TIMEOUT_SECONDS", 0, 0;
    queues_counter: "APP_QUEUES_COUNTER", 1, 1;
    runner_http_sniffing_max_body_bytes: "RUNNER_HTTP_SNIFFING_MAX_BODY_BYTES", 5_242_880, 1;
    runner_internal_output_max_bytes: "RUNNER_INTERNAL_OUTPUT_MAX_BYTES", 4_194_304, 1024;
    runner_nodal_preview_max_history_bytes: "RUNNER_NODAL_PREVIEW_MAX_HISTORY_BYTES", 1_048_576, 1024;
    runner_nodal_preview_max_executions_per_node: "RUNNER_NODAL_PREVIEW_MAX_EXECUTIONS_PER_NODE", 3, 1;
    runner_nodal_preview_max_string_chars: "RUNNER_NODAL_PREVIEW_MAX_STRING_CHARS", 100, 1;
    trigger_rate_limit_per_minute: "TRIGGER_RATE_LIMIT_PER_MINUTE", 120, 1;
    trigger_max_payload_bytes: "TRIGGER_MAX_PAYLOAD_BYTES", 10_485_760, 1024;
    trigger_max_fields: "TRIGGER_MAX_FIELDS", 5000, 1;
    trigger_max_depth: "TRIGGER_MAX_DEPTH", 32, 1;
    media_max_upload_bytes: "MEDIA_MAX_UPLOAD_BYTES", 52_428_800, 1024;
    media_max_upload_files: "MEDIA_MAX_UPLOAD_FILES", 20, 1;
    repository_webhook_rate_limit_per_minute: "REPOSITORY_WEBHOOK_RATE_LIMIT_PER_MINUTE", 300, 1;
    repository_webhook_max_payload_bytes: "REPOSITORY_WEBHOOK_MAX_PAYLOAD_BYTES", 10_485_760, 1024;
}

pub const RUNNER_MAX_TOKEN_TTL_SECONDS: i64 = 9_999_999 + 60;

#[derive(Debug, Clone, Section)]
pub struct Puppetflow {
    #[env("FLOW_EXECUTION_DIR", default = "data/execution")]
    pub execution_dir: String,
    #[env("FLOW_CLI_FLOWS_DIR", default = "node/flows")]
    pub cli_flows_dir: String,
    #[env("FLOW_RUN_SCREENCAST_QUALITY", default = 60)]
    pub screencast_quality: i64,
    #[env("FLOW_RUN_SCREENCAST_NTH_FRAME", default = 1)]
    pub screencast_nth_frame: i64,
    #[env("FLOW_RUN_AUDIO_CAPTURE_ENABLED", default = true)]
    pub audio_capture_enabled: bool,
    #[env("FLOW_RUN_AUDIO_SAMPLE_RATE", default = 24000)]
    pub audio_sample_rate: i64,
    #[env("FLOW_RUN_AUDIO_DEBUG", default = false)]
    pub audio_debug: bool,
    #[env(with = max_flow_timeout_seconds)]
    pub max_flow_timeout_seconds: i64,
    #[env(with = queues_counter, default = 1)]
    pub queues_counter: i64,
    #[env("RUNNER_HTTP_REQUEST_ALLOW_PRIVATE", default = false)]
    pub runner_http_request_allow_private: bool,
    #[env(with = runner_http_sniffing_max_body_bytes, default = 5_242_880)]
    pub runner_http_sniffing_max_body_bytes: i64,
    #[env(with = runner_internal_output_max_bytes, default = 4_194_304)]
    pub runner_internal_output_max_bytes: i64,
    #[env(with = runner_nodal_preview_max_history_bytes, default = 1_048_576)]
    pub runner_nodal_preview_max_history_bytes: i64,
    #[env(with = runner_nodal_preview_max_executions_per_node, default = 3)]
    pub runner_nodal_preview_max_executions_per_node: i64,
    #[env(with = runner_nodal_preview_max_string_chars, default = 100)]
    pub runner_nodal_preview_max_string_chars: i64,
    #[env("INTEGRATION_HTTP_ALLOW_PRIVATE", default = true)]
    pub integration_http_allow_private: bool,
    #[env("INTEGRATION_HTTP_ALLOW_HTTP", default = true)]
    pub integration_http_allow_http: bool,
    #[env(with = trigger_rate_limit_per_minute, default = 120)]
    pub trigger_rate_limit_per_minute: i64,
    #[env(with = trigger_max_payload_bytes, default = 10_485_760)]
    pub trigger_max_payload_bytes: i64,
    #[env(with = trigger_max_fields, default = 5000)]
    pub trigger_max_fields: i64,
    #[env(with = trigger_max_depth, default = 32)]
    pub trigger_max_depth: i64,
    #[env(with = media)]
    pub media: Media,
    #[env(with = repository_webhook_rate_limit_per_minute, default = 300)]
    pub repository_webhook_rate_limit_per_minute: i64,
    #[env(with = repository_webhook_max_payload_bytes, default = 10_485_760)]
    pub repository_webhook_max_payload_bytes: i64,
    #[env(
        "GRABBER_CHROME_STORE_URL",
        default = "https://chromewebstore.google.com/detail/puppetflow-grabber/behdpfaljjpaeekihhnjfhfhigfbkjdc"
    )]
    pub grabber_chrome_store_url: String,
    #[env(
        "GRABBER_FIREFOX_STORE_URL",
        default = "https://addons.mozilla.org/firefox/addon/puppetflow-grabber/"
    )]
    pub grabber_firefox_store_url: String,
    #[env("BLUEPRINTS_API_URL", default = "https://puppetflow.com/api/blueprints")]
    pub blueprints_api_url: String,
    #[env("DOCUMENTATION_URL", default = "https://docs.puppetflow.com")]
    pub documentation_url: String,
    #[env(with = mcp_broker)]
    pub mcp_broker: McpBroker,
    #[env("MCP_CLIENT_ALLOW_HTTP", default = false)]
    pub mcp_client_allow_http: bool,
    #[env("MCP_CLIENT_ALLOW_PRIVATE", default = false)]
    pub mcp_client_allow_private: bool,
    #[env(with = feature_flags)]
    pub feature_flags: FeatureFlags,
    #[env("MAILBOX_SMTP_PORT", default = 2525)]
    pub mailbox_smtp_port: i64,
    #[env(with = mailbox_smtp)]
    pub mailbox_smtp: MailboxSmtp,
    #[env(with = mailbox_delivery)]
    pub mailbox_delivery: MailboxDelivery,
    #[env(with = runner_api)]
    pub runner_api: RunnerApi,
    #[env(with = managed_mailbox)]
    pub managed_mailbox: ManagedMailbox,
    #[env("MANAGED_PROXIES", default = "")]
    pub managed_proxies: String,
}

#[derive(Debug, Clone)]
pub struct Media {
    pub max_upload_bytes: i64,
    pub max_upload_files: i64,
}

impl Default for Media {
    fn default() -> Self {
        Self {
            max_upload_bytes: 52_428_800,
            max_upload_files: 20,
        }
    }
}

fn media(env: &Env) -> Option<Media> {
    Some(Media {
        max_upload_bytes: media_max_upload_bytes(env)?,
        max_upload_files: media_max_upload_files(env)?,
    })
}

#[derive(Debug, Clone)]
pub struct McpBroker {
    pub endpoint: String,
    pub callback_url: String,
}

impl Default for McpBroker {
    fn default() -> Self {
        Self {
            endpoint: "https://mcp.puppetflow.com/mcp".to_owned(),
            callback_url: "https://mcp.puppetflow.com/oauth/tenant/callback".to_owned(),
        }
    }
}

fn mcp_broker(env: &Env) -> Option<McpBroker> {
    let defaults = McpBroker::default();

    Some(McpBroker {
        endpoint: env.get("MCP_BROKER_ENDPOINT").unwrap_or(defaults.endpoint),
        callback_url: env.get("MCP_BROKER_CALLBACK_URL").unwrap_or(defaults.callback_url),
    })
}

#[derive(Debug, Clone)]
pub struct FeatureFlags {
    pub snippets_enabled: bool,
    pub variables_enabled: bool,
    pub mcp_enabled: bool,
    pub messenger_enabled: bool,
    pub live_view_enabled: bool,
    pub mailbox_enabled: bool,
    pub ai_enabled: bool,
    pub run_metadata_search_enabled: bool,
    pub private_libraries_enabled: bool,
    pub vaults_enabled: bool,
    pub vcs_enabled: bool,
    pub recording_enabled: bool,
    pub teams_enabled: bool,
    pub workspace_sharing_enabled: bool,
    pub two_factor_enforcement_enabled: bool,
    pub whitelabel_enabled: bool,
    pub sso_enabled: bool,
    pub workspace_limit: i64,
    pub concurrent_runs_limit: i64,
    pub maximum_retention_limit: i64,
    pub maximum_timeout_seconds: i64,
    pub maximum_retries_limit: i64,
    pub cycle_epoch: Option<String>,
    pub cycle_freq: i64,
    pub cycle_runs_limit: i64,
    pub instance_storage_limit_bytes: i64,
    pub promote_disabled_features: bool,
    pub promote_disabled_features_reason: String,
}

impl Default for FeatureFlags {
    fn default() -> Self {
        Self {
            snippets_enabled: true,
            variables_enabled: true,
            mcp_enabled: true,
            messenger_enabled: true,
            live_view_enabled: true,
            mailbox_enabled: true,
            ai_enabled: true,
            run_metadata_search_enabled: false,
            private_libraries_enabled: false,
            vaults_enabled: false,
            vcs_enabled: false,
            recording_enabled: true,
            teams_enabled: false,
            workspace_sharing_enabled: false,
            two_factor_enforcement_enabled: false,
            whitelabel_enabled: false,
            sso_enabled: false,
            workspace_limit: -1,
            concurrent_runs_limit: -1,
            maximum_retention_limit: 0,
            maximum_timeout_seconds: 0,
            maximum_retries_limit: 5,
            cycle_epoch: None,
            cycle_freq: 0,
            cycle_runs_limit: 0,
            instance_storage_limit_bytes: 0,
            promote_disabled_features: true,
            promote_disabled_features_reason: "Upgrade your plan to unlock this feature.".to_owned(),
        }
    }
}

fn feature_flags(env: &Env) -> Option<FeatureFlags> {
    let d = FeatureFlags::default();
    let flag = |key: &str, default: bool| env.get::<bool>(key).unwrap_or(default);
    let number = |key: &str, default: i64| env.get::<i64>(key).unwrap_or(default);

    Some(FeatureFlags {
        snippets_enabled: flag("FF_SNIPPETS_ENABLED", d.snippets_enabled),
        variables_enabled: flag("FF_VARIABLES_ENABLED", d.variables_enabled),
        mcp_enabled: flag("FF_MCP_ENABLED", d.mcp_enabled),
        messenger_enabled: flag("FF_MESSENGER_ENABLED", d.messenger_enabled),
        live_view_enabled: flag("FF_LIVE_VIEW_ENABLED", d.live_view_enabled),
        mailbox_enabled: flag("FF_MAILBOX_ENABLED", d.mailbox_enabled),
        ai_enabled: flag("FF_AI_ENABLED", d.ai_enabled),
        run_metadata_search_enabled: flag("FF_RUN_METADATA_SEARCH_ENABLED", d.run_metadata_search_enabled),
        private_libraries_enabled: flag("FF_PRIVATE_LIBRARIES_ENABLED", d.private_libraries_enabled),
        vaults_enabled: flag("FF_VAULTS_ENABLED", d.vaults_enabled),
        vcs_enabled: flag("FF_VCS_ENABLED", d.vcs_enabled),
        recording_enabled: flag("FF_RECORDING_ENABLED", d.recording_enabled),
        teams_enabled: flag("FF_TEAMS_ENABLED", d.teams_enabled),
        workspace_sharing_enabled: flag("FF_WORKSPACE_SHARING_ENABLED", d.workspace_sharing_enabled),
        two_factor_enforcement_enabled: flag("FF_TWO_FACTOR_ENFORCEMENT_ENABLED", d.two_factor_enforcement_enabled),
        whitelabel_enabled: flag("FF_WHITELABEL_ENABLED", d.whitelabel_enabled),
        sso_enabled: flag("FF_SSO_ENABLED", d.sso_enabled),
        workspace_limit: number("FF_WORKSPACE_LIMIT", d.workspace_limit),
        concurrent_runs_limit: number("FF_CONCURRENT_RUNS_LIMIT", d.concurrent_runs_limit),
        maximum_retention_limit: number("FF_MAXIMUM_RETENTION_LIMIT", d.maximum_retention_limit),
        maximum_timeout_seconds: env
            .get::<i64>("FF_MAXIMUM_TIMEOUT_SECONDS")
            .or_else(|| env.get("FLOW_MAX_TIMEOUT_SECONDS"))
            .unwrap_or(d.maximum_timeout_seconds),
        maximum_retries_limit: number("FF_MAXIMUM_RETRIES_LIMIT", d.maximum_retries_limit),
        cycle_epoch: env.get("FF_CYCLE_EPOCH"),
        cycle_freq: number("FF_CYCLE_FREQ", d.cycle_freq),
        cycle_runs_limit: number("FF_CYCLE_RUNS_LIMIT", d.cycle_runs_limit),
        instance_storage_limit_bytes: number("FF_INSTANCE_STORAGE_LIMIT_BYTES", d.instance_storage_limit_bytes),
        promote_disabled_features: flag("FF_PROMOTE_DISABLED_FEATURES", d.promote_disabled_features),
        promote_disabled_features_reason: env
            .get("FF_PROMOTE_DISABLED_FEATURES_REASON")
            .unwrap_or(d.promote_disabled_features_reason),
    })
}

#[derive(Debug, Clone)]
pub struct MailboxSmtp {
    pub hostname: String,
    pub max_data_bytes: i64,
    pub max_header_bytes: i64,
    pub max_recipients: i64,
    pub max_command_bytes: i64,
    pub idle_timeout_seconds: i64,
    pub data_timeout_seconds: i64,
    pub max_connections: i64,
    pub max_connections_per_ip: i64,
    pub max_aggregate_data_bytes: i64,
    pub max_mime_depth: i64,
    pub max_mime_parts: i64,
    pub starttls: MailboxStartTls,
}

#[derive(Debug, Clone)]
pub struct MailboxStartTls {
    pub enabled: bool,
    pub required: bool,
    pub certificate_path: String,
    pub private_key_path: String,
    pub handshake_timeout_seconds: i64,
}

impl Default for MailboxSmtp {
    fn default() -> Self {
        Self {
            hostname: String::new(),
            max_data_bytes: 26_214_400,
            max_header_bytes: 65_536,
            max_recipients: 50,
            max_command_bytes: 4096,
            idle_timeout_seconds: 60,
            data_timeout_seconds: 120,
            max_connections: 200,
            max_connections_per_ip: 10,
            max_aggregate_data_bytes: 67_108_864,
            max_mime_depth: 8,
            max_mime_parts: 100,
            starttls: MailboxStartTls {
                enabled: false,
                required: false,
                certificate_path: String::new(),
                private_key_path: String::new(),
                handshake_timeout_seconds: 10,
            },
        }
    }
}

fn mailbox_smtp(env: &Env) -> Option<MailboxSmtp> {
    let d = MailboxSmtp::default();
    let number = |key: &str, default: i64| env.get::<i64>(key).unwrap_or(default);

    Some(MailboxSmtp {
        hostname: env.get("MAILBOX_SMTP_HOSTNAME").unwrap_or(d.hostname),
        max_data_bytes: number("MAILBOX_SMTP_MAX_DATA_BYTES", d.max_data_bytes),
        max_header_bytes: number("MAILBOX_SMTP_MAX_HEADER_BYTES", d.max_header_bytes),
        max_recipients: number("MAILBOX_SMTP_MAX_RECIPIENTS", d.max_recipients),
        max_command_bytes: number("MAILBOX_SMTP_MAX_COMMAND_BYTES", d.max_command_bytes),
        idle_timeout_seconds: number("MAILBOX_SMTP_IDLE_TIMEOUT_SECONDS", d.idle_timeout_seconds),
        data_timeout_seconds: number("MAILBOX_SMTP_DATA_TIMEOUT_SECONDS", d.data_timeout_seconds),
        max_connections: number("MAILBOX_SMTP_MAX_CONNECTIONS", d.max_connections),
        max_connections_per_ip: number("MAILBOX_SMTP_MAX_CONNECTIONS_PER_IP", d.max_connections_per_ip),
        max_aggregate_data_bytes: number("MAILBOX_SMTP_MAX_AGGREGATE_DATA_BYTES", d.max_aggregate_data_bytes),
        max_mime_depth: number("MAILBOX_SMTP_MAX_MIME_DEPTH", d.max_mime_depth),
        max_mime_parts: number("MAILBOX_SMTP_MAX_MIME_PARTS", d.max_mime_parts),
        starttls: MailboxStartTls {
            enabled: env.get("MAILBOX_SMTP_STARTTLS_ENABLED").unwrap_or(d.starttls.enabled),
            required: env.get("MAILBOX_SMTP_STARTTLS_REQUIRED").unwrap_or(d.starttls.required),
            certificate_path: env
                .get("MAILBOX_SMTP_TLS_CERT_PATH")
                .unwrap_or(d.starttls.certificate_path),
            private_key_path: env
                .get("MAILBOX_SMTP_TLS_KEY_PATH")
                .unwrap_or(d.starttls.private_key_path),
            handshake_timeout_seconds: number(
                "MAILBOX_SMTP_TLS_HANDSHAKE_TIMEOUT_SECONDS",
                d.starttls.handshake_timeout_seconds,
            ),
        },
    })
}

#[derive(Debug, Clone)]
pub struct MailboxDelivery {
    pub retry_after_seconds: i64,
    pub max_attempts: i64,
    pub window_seconds: i64,
    pub scrub_after_seconds: i64,
    pub retention_seconds: i64,
    pub email_payload_retention_seconds: i64,
}

impl Default for MailboxDelivery {
    fn default() -> Self {
        Self {
            retry_after_seconds: 30,
            max_attempts: 10,
            window_seconds: 300,
            scrub_after_seconds: 3600,
            retention_seconds: 604_800,
            email_payload_retention_seconds: 604_800,
        }
    }
}

fn mailbox_delivery(env: &Env) -> Option<MailboxDelivery> {
    let d = MailboxDelivery::default();
    let number = |key: &str, default: i64| env.get::<i64>(key).unwrap_or(default);

    Some(MailboxDelivery {
        retry_after_seconds: number("MAILBOX_DELIVERY_RETRY_AFTER_SECONDS", d.retry_after_seconds),
        max_attempts: number("MAILBOX_DELIVERY_MAX_ATTEMPTS", d.max_attempts),
        window_seconds: number("MAILBOX_DELIVERY_WINDOW_SECONDS", d.window_seconds),
        scrub_after_seconds: number("MAILBOX_RUN_MESSAGE_SCRUB_AFTER_SECONDS", d.scrub_after_seconds),
        retention_seconds: number("MAILBOX_RUN_MESSAGE_RETENTION_SECONDS", d.retention_seconds),
        email_payload_retention_seconds: number(
            "MAILBOX_EMAIL_PAYLOAD_RETENTION_SECONDS",
            d.email_payload_retention_seconds,
        ),
    })
}

#[derive(Clone)]
pub struct RunnerApi {
    pub internal_url: String,
    pub secret: Option<String>,
    pub key_id: String,
    pub clock_skew_seconds: i64,
    pub max_token_ttl_seconds: i64,
    pub rate_limit_per_minute: i64,
    pub mailbox_lease_seconds: i64,
    pub mailbox_message_ttl_seconds: i64,
}

impl std::fmt::Debug for RunnerApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunnerApi")
            .field("internal_url", &self.internal_url)
            .field("key_id", &self.key_id)
            .finish_non_exhaustive()
    }
}

impl Default for RunnerApi {
    fn default() -> Self {
        Self {
            internal_url: "http://localhost:8000/api/internal/runner".to_owned(),
            secret: None,
            key_id: "v1".to_owned(),
            clock_skew_seconds: 30,
            max_token_ttl_seconds: RUNNER_MAX_TOKEN_TTL_SECONDS,
            rate_limit_per_minute: 120,
            mailbox_lease_seconds: 30,
            mailbox_message_ttl_seconds: 3600,
        }
    }
}

fn runner_api(env: &Env) -> Option<RunnerApi> {
    let d = RunnerApi::default();
    let number =
        |key: &str, legacy: &str, default: i64| env.get::<i64>(key).or_else(|| env.get(legacy)).unwrap_or(default);
    let internal_url = env.get::<String>("RUNNER_API_INTERNAL_URL").unwrap_or_else(|| {
        env.get::<String>("RUNTIME_RUN_API_INTERNAL_URL")
            .map(|legacy| legacy_runner_url(&legacy))
            .unwrap_or(d.internal_url)
    });

    Some(RunnerApi {
        internal_url,
        secret: env
            .get("RUNNER_API_SECRET")
            .or_else(|| env.get("RUNTIME_RUN_API_SECRET"))
            .or_else(|| env.get("APP_KEY")),
        key_id: env
            .get("RUNNER_API_KEY_ID")
            .or_else(|| env.get("RUNTIME_RUN_API_KEY_ID"))
            .unwrap_or(d.key_id),
        clock_skew_seconds: number(
            "RUNNER_API_CLOCK_SKEW_SECONDS",
            "RUNTIME_RUN_API_CLOCK_SKEW_SECONDS",
            d.clock_skew_seconds,
        ),
        max_token_ttl_seconds: number(
            "RUNNER_API_MAX_TOKEN_TTL_SECONDS",
            "RUNTIME_RUN_API_MAX_TOKEN_TTL_SECONDS",
            d.max_token_ttl_seconds,
        ),
        rate_limit_per_minute: number(
            "RUNNER_API_RATE_LIMIT_PER_MINUTE",
            "RUNTIME_RUN_API_RATE_LIMIT_PER_MINUTE",
            d.rate_limit_per_minute,
        ),
        mailbox_lease_seconds: number(
            "RUNNER_MAILBOX_LEASE_SECONDS",
            "RUNTIME_RUN_MAILBOX_LEASE_SECONDS",
            d.mailbox_lease_seconds,
        ),
        mailbox_message_ttl_seconds: number(
            "RUNNER_MAILBOX_MESSAGE_TTL_SECONDS",
            "RUNTIME_RUN_MAILBOX_MESSAGE_TTL_SECONDS",
            d.mailbox_message_ttl_seconds,
        ),
    })
}

fn legacy_runner_url(legacy: &str) -> String {
    let trimmed = legacy.strip_suffix('/').unwrap_or(legacy);

    match trimmed.strip_suffix("/runtime-run") {
        Some(base) => format!("{base}/runner"),
        None => legacy.to_owned(),
    }
}

#[derive(Debug, Clone)]
pub struct ManagedMailbox {
    pub enabled: bool,
    pub name: String,
    pub domain: String,
}

impl Default for ManagedMailbox {
    fn default() -> Self {
        Self {
            enabled: false,
            name: "Shared Mailbox".to_owned(),
            domain: String::new(),
        }
    }
}

fn managed_mailbox(env: &Env) -> Option<ManagedMailbox> {
    let d = ManagedMailbox::default();

    Some(ManagedMailbox {
        enabled: env.get("MANAGED_MAILBOX_ENABLED").unwrap_or(d.enabled),
        name: env.get("MANAGED_MAILBOX_NAME").unwrap_or(d.name),
        domain: env.get("MANAGED_MAILBOX_DOMAIN").unwrap_or(d.domain),
    })
}
