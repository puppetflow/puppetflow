use std::collections::BTreeMap;
use std::fs::DirBuilder;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::enums::FlowRunArtifactTypeEnum;
use crate::models::{Flow, FlowRun, MailboxWatcher, Workspace};
use crate::services::mailbox::run_queue::{self, AuthorizedWatcher};
use crate::services::runs::secrets;
use crate::services::runs::settings::EffectiveSettings;
use crate::services::runtime::exporter;
use crate::services::storage::cookie::{self, CookieJars};
use crate::services::storage::paths::RunPaths;
use crate::support::coerce;
use crate::support::json::php_float;

/// The local directories of a run by name: `cookies`, `tmp`, and one per artifact type.
pub type Directories = BTreeMap<String, PathBuf>;

/// The files the runtime reads its inputs from and writes its results to.
#[derive(Clone, Debug, Default)]
pub struct RunspaceFiles {
    pub input: PathBuf,
    pub payload: PathBuf,
    pub channels: PathBuf,
    pub watchers: PathBuf,
    pub snippets: PathBuf,
    pub output: PathBuf,
    pub internal_output: PathBuf,
    pub error: PathBuf,
    pub action_logs: PathBuf,
    pub runtime_secrets: PathBuf,
    pub mailbox_claims: PathBuf,
}

impl RunspaceFiles {
    fn in_directory(tmp: &Path) -> Self {
        Self {
            input: tmp.join("_run-input.json"),
            payload: tmp.join("_run-payload.js"),
            channels: tmp.join("_run-channels.json"),
            watchers: tmp.join("_run-watchers.json"),
            snippets: tmp.join("_run-snippets.js"),
            output: tmp.join("_run-output.json"),
            internal_output: tmp.join("_run-internal-output.json"),
            error: tmp.join("_run-error.json"),
            action_logs: tmp.join("_run-action-logs.json"),
            runtime_secrets: tmp.join("_run-secrets.jsonl"),
            mailbox_claims: tmp.join("_run-mailbox-claims.jsonl"),
        }
    }

    fn all(&self) -> [&PathBuf; 11] {
        [
            &self.input,
            &self.payload,
            &self.channels,
            &self.watchers,
            &self.snippets,
            &self.output,
            &self.internal_output,
            &self.error,
            &self.action_logs,
            &self.runtime_secrets,
            &self.mailbox_claims,
        ]
    }
}

/// The prepared local workspace of one run.
pub struct Runspace {
    pub directories: Directories,
    pub files: RunspaceFiles,
    pub sandbox: PathBuf,
    pub cookie_jars: CookieJars,
    pub cookie_generation: i64,
}

/// Creates the run's directories, hydrates its cookie jars and writes the runtime's input files.
pub async fn bootstrap(flow: &Flow, run: &mut FlowRun, resolved_input: &Value) -> laravel::Result<Runspace> {
    let base_path = RunPaths::new(flow, run.id).absolute_run_path(true).await?;
    let directories = create_directories(&base_path)?;
    let cookies = &directories["cookies"];
    let cookie_generation = cookie::generation(&flow.id).await?;
    let mut files = RunspaceFiles::default();
    let mut cookie_jars = None;

    let prepared: laravel::Result<()> = async {
        cookie_jars = Some(cookie::hydrate(flow, run.triggered_by.as_deref(), cookies).await?);
        files = RunspaceFiles::in_directory(&directories["tmp"]);
        create_files(flow, run, &files, resolved_input).await
    }
    .await;
    if let Err(error) = prepared {
        if let Some(jars) = &cookie_jars {
            cookie::persist(flow, run.triggered_by.as_deref(), cookies, jars, cookie_generation).await?;
        }
        cleanup_all(&files);
        return Err(error);
    }

    Ok(Runspace {
        sandbox: base_path.join("sandbox"),
        cookie_jars: cookie_jars.unwrap_or_default(),
        directories,
        files,
        cookie_generation,
    })
}

pub async fn persist_cookies(flow: &Flow, run: &FlowRun, runspace: &Runspace) -> laravel::Result<()> {
    cookie::persist(
        flow,
        run.triggered_by.as_deref(),
        &runspace.directories["cookies"],
        &runspace.cookie_jars,
        runspace.cookie_generation,
    )
    .await
}

/// Copies the sandbox runtime scripts under `base_path` and returns the sandbox directory.
pub fn bootstrap_sandbox(base_path: &Path) -> laravel::Result<PathBuf> {
    let sandbox = base_path.join("sandbox");
    let source = sandbox.join("src");
    if !source.is_dir() {
        DirBuilder::new().recursive(true).mode(0o775).create(&source)?;
    }
    let scripts = laravel::config().app.base_path.join("node/sandbox");
    if let Ok(entries) = std::fs::read_dir(scripts) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|extension| extension == "js")
                && let Some(name) = path.file_name()
            {
                std::fs::copy(&path, source.join(name))?;
            }
        }
    }

    Ok(sandbox)
}

pub fn cleanup_sandbox(sandbox: &Path) {
    if sandbox.as_os_str().is_empty() || !sandbox.is_dir() {
        return;
    }
    let source = sandbox.join("src");
    if let Ok(entries) = std::fs::read_dir(&source) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|extension| extension == "js") {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    let _ = std::fs::remove_dir(source);
    let _ = std::fs::remove_dir(sandbox);
}

/// Removes the input files, which may hold credentials, once the runtime has exited.
pub fn cleanup_inputs(files: &RunspaceFiles) {
    for file in [
        &files.input,
        &files.payload,
        &files.channels,
        &files.watchers,
        &files.snippets,
        &files.runtime_secrets,
    ] {
        let _ = std::fs::remove_file(file);
    }
    remove_private_file(&files.mailbox_claims);
}

pub fn cleanup_all(files: &RunspaceFiles) {
    for file in files.all() {
        if !file.as_os_str().is_empty() {
            let _ = std::fs::remove_file(file);
        }
    }
}

pub fn write_private_file(path: &Path, contents: &str) -> laravel::Result<()> {
    std::fs::write(path, contents)?;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));

    Ok(())
}

/// The run input with the effective keyboard speed and viewport the runtime starts with.
pub fn with_runtime_settings(input: &Value, settings: &EffectiveSettings<'_>) -> Map<String, Value> {
    let mut input = match input {
        Value::Object(map) => map.clone(),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item.clone()))
            .collect(),
        _ => Map::new(),
    };
    let (width, height) = settings.viewport();
    let effective_keyboard_speed = settings.keyboard_speed();

    let keyboard_speed = match input.get("$keyboardSpeed").filter(|value| !value.is_null()) {
        None => php_float(effective_keyboard_speed as f64),
        Some(raw) => numeric(raw)
            .filter(|speed| *speed >= 0.0)
            .map_or(json!(effective_keyboard_speed), php_float),
    };
    let dimension = |key: &str, fallback: i64| {
        input
            .get(key)
            .filter(|value| !value.is_null())
            .and_then(numeric)
            .map(|value| value.trunc() as i64)
            .filter(|value| *value > 0)
            .unwrap_or(fallback)
    };
    let viewport_width = dimension("$viewportWidth", width);
    let viewport_height = dimension("$viewportHeight", height);

    input.insert("$keyboardSpeed".to_owned(), keyboard_speed);
    input.insert("$viewportWidth".to_owned(), json!(viewport_width));
    input.insert("$viewportHeight".to_owned(), json!(viewport_height));

    input
}

fn numeric(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) if coerce::is_numeric(value) => text.trim().parse().ok(),
        _ => None,
    }
}

fn create_directories(base_path: &Path) -> laravel::Result<Directories> {
    let mut directories = Directories::new();
    let cookies = base_path.join("cookies");
    if !cookies.is_dir() {
        DirBuilder::new().recursive(true).mode(0o770).create(&cookies)?;
    }
    directories.insert("cookies".to_owned(), cookies);
    for kind in FlowRunArtifactTypeEnum::values() {
        let directory = base_path.join(kind);
        if !directory.is_dir() {
            DirBuilder::new().recursive(true).mode(0o775).create(&directory)?;
        }
        directories.insert(kind.to_owned(), directory);
    }

    Ok(directories)
}

async fn create_files(
    flow: &Flow,
    run: &mut FlowRun,
    files: &RunspaceFiles,
    resolved_input: &Value,
) -> laravel::Result<()> {
    let mut channel_secrets = Vec::new();
    let channels = exporter::channels(flow, run.triggered_by.as_deref(), &mut channel_secrets, false).await?;
    if !channel_secrets.is_empty() {
        secrets::remember(run, channel_secrets).await?;
    }

    write_private_file(&files.input, &input_content(flow, run, resolved_input).await?)?;
    let payload = run
        .code_snapshot
        .as_deref()
        .or(flow.code.as_deref())
        .unwrap_or_default();
    write_private_file(&files.payload, payload)?;
    write_private_file(&files.channels, &channels)?;
    let watchers = exporter::watchers(flow, run.triggered_by.as_deref(), false).await?;
    write_private_file(&files.watchers, &watchers)?;
    snapshot_watchers(flow, run, &watchers).await?;
    write_private_file(
        &files.snippets,
        &exporter::snippets(flow, run.triggered_by.as_deref(), false).await?,
    )?;
    for file in [
        &files.output,
        &files.internal_output,
        &files.error,
        &files.action_logs,
        &files.runtime_secrets,
        &files.mailbox_claims,
    ] {
        write_private_file(file, "")?;
    }

    Ok(())
}

async fn input_content(flow: &Flow, run: &FlowRun, resolved_input: &Value) -> laravel::Result<String> {
    let workspace = Workspace::find(&flow.workspace_id).await?;
    let settings = EffectiveSettings::new(flow, workspace.as_ref());
    let mut input = with_runtime_settings(resolved_input, &settings);
    input.insert("$context".to_owned(), json!({ "run_id": run.id, "flow_id": flow.id }));

    Ok(format!("{}\n", serde_json::to_string_pretty(&input)?))
}

async fn snapshot_watchers(flow: &Flow, run: &FlowRun, content: &str) -> laravel::Result<()> {
    let ids: Vec<String> = match serde_json::from_str::<Value>(content) {
        Ok(Value::Object(map)) => map.keys().cloned().collect(),
        _ => Vec::new(),
    };
    let mut authorized = Vec::new();
    if !ids.is_empty() {
        for watcher in MailboxWatcher::query()
            .filter(MailboxWatcher::flow_id.eq(&flow.id))
            .filter(MailboxWatcher::id.is_in(ids))
            .get()
            .await?
        {
            authorized.push(AuthorizedWatcher {
                id: watcher.id,
                mailbox_id: watcher.mailbox_id,
            });
        }
    }

    run_queue::snapshot_authorized_watchers(run, &authorized).await
}

fn remove_private_file(path: &Path) {
    if path.as_os_str().is_empty() || !path.is_file() {
        return;
    }
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    let _ = std::fs::write(path, "");
    let _ = std::fs::remove_file(path);
}
