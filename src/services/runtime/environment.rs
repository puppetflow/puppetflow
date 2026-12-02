use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use crate::config::puppetflow::Puppetflow;
use crate::config::services::{Browser, BrowserStream};
use crate::enums::FlowRunArtifactTypeEnum;
use crate::models::{Flow, FlowRun, Workspace};
use crate::proprietary::services::feature_flags;
use crate::services::runs::secrets;
use crate::services::runs::settings::EffectiveSettings;
use crate::services::runtime::runspace::{Directories, RunspaceFiles};
use crate::services::runtime::{capability, stream};
use crate::services::storage::paths::{self, RunPaths};
use crate::support::pinokio::PinokioConfig;

/// The complete environment of a runtime process; nothing else is inherited from the worker.
pub type Environment = BTreeMap<String, String>;

const INHERITED: [&str; 14] = [
    "PATH",
    "HOME",
    "LANG",
    "LC_ALL",
    "TZ",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
];

/// Builds the environment the Node runtime reads its run files, settings and credentials from.
/// A run's proxy password and runner capability token are recorded as resolved secrets.
pub async fn build(
    flow: &Flow,
    files: &RunspaceFiles,
    directories: &Directories,
    mut run: Option<&mut FlowRun>,
    sandbox: Option<&Path>,
    proxy_snapshot: Option<&Value>,
) -> laravel::Result<Environment> {
    let recording_enabled = feature_flags::enabled("recording_enabled").await?;
    let workspace = Workspace::find(&flow.workspace_id)
        .await?
        .ok_or_else(|| laravel::Error::msg("Flow workspace could not be resolved."))?;
    let settings = EffectiveSettings::new(flow, Some(&workspace));
    let timeout_seconds = settings.timeout_seconds().await?;
    let config = laravel::config();
    let puppetflow = config.section::<Puppetflow>();
    let browser = config.section::<Browser>();
    let flag = |enabled: bool| if enabled { "true" } else { "false" }.to_owned();
    let path = |path: &Path| path.to_string_lossy().into_owned();

    let mut env = Environment::new();
    let mut set = |name: &str, value: String| {
        env.insert(name.to_owned(), value);
    };
    set("RUN_INPUT_PATH", path(&files.input));
    set("RUN_OUTPUT_PATH", path(&files.output));
    set("RUN_INTERNAL_OUTPUT_PATH", path(&files.internal_output));
    set("RUN_ACTION_LOGS_PATH", path(&files.action_logs));
    set("RUN_PAYLOAD_PATH", path(&files.payload));
    set("RUN_ERROR_PATH", path(&files.error));
    set("RUN_CHANNELS_PATH", path(&files.channels));
    set("RUN_WATCHERS_PATH", path(&files.watchers));
    set("RUN_SNIPPETS_PATH", path(&files.snippets));
    set("RUN_SECRETS_PATH", path(&files.runtime_secrets));
    set("RUN_MAILBOX_CLAIMS_PATH", path(&files.mailbox_claims));
    // Code flows always execute terminate() when it exists. This setting only controls nodal FINALLY.
    set(
        "FLOW_FINALLY_ENABLED",
        flag(!(flow.flow_type == "nodal" && !flow.finally_enabled)),
    );
    set("INCLUDE_INPUT_IN_OUTPUT", flag(flow.include_input_in_output));
    set("INCLUDE_CONTEXT_IN_OUTPUT", flag(flow.include_context_in_output));
    set("EXPORT_ARTIFACTS_DOWNLOADS", flag(flow.export_artifacts_downloads));
    set("EXPORT_ARTIFACTS_SCREENSHOTS", flag(flow.export_artifacts_screenshots));
    set("EXPORT_ARTIFACTS_RECORDING", flag(flow.export_artifacts_recording));
    set("RECORDING_ENABLED", flag(recording_enabled));
    set(
        "FLOW_RUN_CLICK_MARKERS",
        flag(flow.click_markers_enabled.unwrap_or(workspace.click_markers_enabled)),
    );
    set("FLOW_RUN_SCREENCAST_QUALITY", puppetflow.screencast_quality.to_string());
    set(
        "FLOW_RUN_SCREENCAST_NTH_FRAME",
        puppetflow.screencast_nth_frame.to_string(),
    );
    set("FLOW_RUN_AUDIO_CAPTURE", flag(puppetflow.audio_capture_enabled));
    set("FLOW_RUN_AUDIO_SAMPLE_RATE", puppetflow.audio_sample_rate.to_string());
    set("FLOW_RUN_AUDIO_DEBUG", flag(puppetflow.audio_debug));
    set("ARTIFACTS_LIST", FlowRunArtifactTypeEnum::values().join(","));
    set(
        "ARTIFACTS_EXPORTABLE_LIST",
        FlowRunArtifactTypeEnum::exportable_values().join(","),
    );
    set("FLOW_EXECUTION_DIR", puppetflow.execution_dir.clone());
    set("FLOW_CLI_FLOWS_DIR", puppetflow.cli_flows_dir.clone());
    set(
        "PUPPETFLOW_ARTIFACTS_BASE_PATH",
        path(&paths::absolute_flow_path(flow, true).await?),
    );
    let run_base_path = match run.as_deref() {
        Some(run) => path(&RunPaths::new(flow, run.id).absolute_run_path(true).await?),
        None => String::new(),
    };
    set("PUPPETFLOW_RUN_ARTIFACTS_BASE_PATH", run_base_path.clone());
    set("FLOW_INTERNAL_ID", flow.id.clone());
    set("FLOW_OWNER_ID", flow.owner_id.clone());
    set(
        "RUNNER_LOG_DEPTH",
        workspace.debug_log_object_depth.clamp(0, 20).to_string(),
    );
    set(
        "RUNNER_LOG_ARRAY_LIMIT",
        workspace.debug_log_array_limit.clamp(1, 1000).to_string(),
    );
    set(
        "RUNNER_HTTP_REQUEST_ALLOW_PRIVATE",
        flag(puppetflow.runner_http_request_allow_private),
    );
    set(
        "RUNNER_HTTP_SNIFFING_MAX_BODY_BYTES",
        puppetflow.runner_http_sniffing_max_body_bytes.to_string(),
    );
    set(
        "RUNNER_NODAL_PREVIEW_MAX_HISTORY_BYTES",
        puppetflow.runner_nodal_preview_max_history_bytes.to_string(),
    );
    set(
        "RUNNER_NODAL_PREVIEW_MAX_EXECUTIONS_PER_NODE",
        puppetflow.runner_nodal_preview_max_executions_per_node.to_string(),
    );
    set(
        "RUNNER_NODAL_PREVIEW_MAX_STRING_CHARS",
        puppetflow.runner_nodal_preview_max_string_chars.to_string(),
    );
    set("APP_URL", config.app.url.to_string());
    for (name, value) in PinokioConfig::current().to_env() {
        set(name, value);
    }

    for (key, name) in [
        ("downloading", "PINOKIO_DOWNLOADING_PATH"),
        ("downloads", "PINOKIO_DOWNLOADS_PATH"),
    ] {
        if let Some(directory) = directories.get(key) {
            set(name, path(directory));
        }
    }
    if let Some(sandbox) = sandbox {
        let node_modules = path(&laravel::config().app.base_path.join("node_modules"));
        let defaults = [
            ("NODE_PATH", node_modules.clone()),
            (
                "SANDBOX_USER_ROOT",
                path(&paths::absolute_user_path(&flow.owner_id, true).await?),
            ),
            ("SANDBOX_NODE_MODULES_PATH", node_modules),
            ("SANDBOX_APP_DIR", path(sandbox)),
            (
                "TMPDIR",
                directories.get("tmp").map(|tmp| path(tmp)).unwrap_or_default(),
            ),
        ];
        for (name, value) in defaults {
            env.entry(name.to_owned()).or_insert(value);
        }
    }
    let mut set = |name: &str, value: String| {
        env.insert(name.to_owned(), value);
    };

    set("FLOW_TIMEOUT_MS", (timeout_seconds * 1000).to_string());
    let (width, height) = settings.viewport();
    set("VIEWPORT_WIDTH", width.to_string());
    set("VIEWPORT_HEIGHT", height.to_string());
    if let Some(user_agent) = settings.user_agent() {
        set("BROWSER_USER_AGENT", user_agent);
    }
    if let Some(language) = settings.language() {
        set("BROWSER_LANGUAGE", language);
    }
    // Instance-wide only: unset, the browser side keeps its own TZ or derives a zone from the
    // language.
    let timezone = browser.timezone.trim();
    if !timezone.is_empty() {
        set("BROWSER_TIMEZONE", timezone.to_owned());
    }
    // Off on shared instances so run logs do not reveal the browser build to every user.
    if !browser.identity_log {
        set("BROWSER_IDENTITY_LOG", "false".to_owned());
    }
    // Only emitted when disabled: the runtime hides CDP unless it reads 'false'.
    if !browser.hide_cdp {
        set("BROWSER_HIDE_CDP", "false".to_owned());
    }
    if let Some(disable_web_security) = flow.disable_web_security {
        set("BROWSER_DISABLE_WEB_SECURITY", flag(disable_web_security));
    }
    if let Some(run) = run.as_deref()
        && feature_flags::enabled("live_view_enabled").await?
    {
        let token = stream::issue(run, stream::ROLE_PRODUCER, Some(timeout_seconds + 30))?;
        let defaults = [
            (
                "STREAM_SERVER_URL",
                config.section::<BrowserStream>().internal_url.clone(),
            ),
            ("STREAM_RUN_ID", run.id.to_string()),
            ("STREAM_TOKEN", token.token),
            ("STREAM_TOKEN_EXPIRES_AT", token.expires.to_string()),
        ];
        for (name, value) in defaults {
            env.entry(name.to_owned()).or_insert(value);
        }
    }

    let snapshot = match run.as_deref() {
        Some(run) => run.proxy_snapshot.as_deref().cloned(),
        None => proxy_snapshot.cloned(),
    };
    if let Some(snapshot) = snapshot.filter(|snapshot| snapshot.is_object() || snapshot.is_array()) {
        add_proxy(&mut env, &snapshot, run.as_deref_mut()).await?;
    }
    if let Some(run) = run.as_deref_mut() {
        add_runner_capability(&mut env, timeout_seconds, run).await?;
    }
    if recording_enabled && run.is_some() {
        env.insert(
            "RECORDING_PATH".to_owned(),
            format!("{run_base_path}/recording/recording.mp4"),
        );
        env.insert(
            "RECORDING_COMPLETION_MARKER_PATH".to_owned(),
            format!("{run_base_path}/.recording-complete"),
        );
    }

    Ok(isolate(env))
}

async fn add_proxy(env: &mut Environment, snapshot: &Value, run: Option<&mut FlowRun>) -> laravel::Result<()> {
    if snapshot.get("mode").and_then(Value::as_str) != Some("proxy") {
        return Ok(());
    }

    let Some(server) = snapshot
        .get("server")
        .and_then(Value::as_str)
        .filter(|server| !server.is_empty())
    else {
        return Err(laravel::Error::msg("The flow run proxy snapshot is invalid."));
    };
    let text = |key: &str| snapshot.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    let password = text("password");
    env.insert("RUNNER_PROXY_SERVER".to_owned(), server.to_owned());
    env.insert("RUNNER_PROXY_USERNAME".to_owned(), text("username"));
    env.insert("RUNNER_PROXY_PASSWORD".to_owned(), password.clone());

    if let Some(run) = run {
        secrets::remember(run, Some(password).filter(|password| !password.is_empty())).await?;
    }

    Ok(())
}

async fn add_runner_capability(env: &mut Environment, timeout_seconds: i64, run: &mut FlowRun) -> laravel::Result<()> {
    use capability::scope;

    let token = capability::issue(
        run,
        timeout_seconds + capability::TOKEN_GRACE_SECONDS,
        &[
            scope::MAILBOX_CLAIM,
            scope::MAILBOX_RENEW,
            scope::AI_EXECUTE,
            scope::MCP_TOOLS,
            scope::DATA_TABLE_READ,
            scope::DATA_TABLE_WRITE,
            scope::DATA_TABLE_SCHEMA,
            scope::MEDIA_READ,
            scope::WAITING_DECLARE,
            scope::WAITING_CONSUME,
            scope::WAITING_CLEAR,
        ],
    )?;
    let internal_url = laravel::config()
        .section::<Puppetflow>()
        .runner_api
        .internal_url
        .trim_end_matches('/')
        .to_owned();
    env.insert("RUNNER_API_URL".to_owned(), internal_url);
    env.insert("RUNNER_API_TOKEN".to_owned(), token.token.clone());
    secrets::remember(run, [token.token]).await
}

fn isolate(runtime: Environment) -> Environment {
    let mut isolated = Environment::new();
    for name in INHERITED {
        if let Ok(value) = std::env::var(name)
            && !value.is_empty()
        {
            isolated.insert(name.to_owned(), value);
        }
    }
    isolated.extend(runtime);

    isolated
}
