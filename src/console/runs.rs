use std::path::{Path, PathBuf};

use laravel::config::Section;
use laravel::console::{Console, command};
use laravel::model::update;
use laravel::prelude::*;
use laravel::task;
use laravel::time::Timestamp;
use serde_json::{Map, Value, json};

use super::numeric_option;
use crate::config::app::AppSettings;
use crate::config::puppetflow::Puppetflow;
use crate::models::{Flow, FlowRun, FlowTrigger, Snippet, User};
use crate::proprietary::services::licensing::guard;
use crate::services::flow::input_resource_resolver;
use crate::services::runs::bootstrapper::php_truthy;
use crate::services::runs::dispatcher::DispatchOptions;
use crate::services::runs::{runner, terminalizer};
use crate::services::runtime::{cli, exporter};
use crate::services::variable::resolver;

const CRON_ALIASES: [(&str, &str); 7] = [
    ("@yearly", "0 0 1 1 *"),
    ("@annually", "0 0 1 1 *"),
    ("@monthly", "0 0 1 * *"),
    ("@weekly", "0 0 * * 0"),
    ("@daily", "0 0 * * *"),
    ("@midnight", "0 0 * * *"),
    ("@hourly", "0 * * * *"),
];

/// Run a flow locally with a visible browser
#[command("flow:run")]
#[allow(clippy::too_many_arguments)]
pub async fn run_flow(
    /// The flow ID to run
    #[arg(long)]
    id: Option<String>,
    /// Optional FlowRun ID to copy input from
    #[arg(short = 'i', long = "input-run")]
    input_run: Option<String>,
    /// Use the code_snapshot from the input run
    #[arg(short = 'r', long = "keepRunCode")]
    keep_run_code: bool,
    /// Use the saved code from the flow instead of the run code_snapshot
    #[arg(short = 'f', long = "keepFlowCode")]
    keep_flow_code: bool,
    /// Run with Pinokio enabled
    #[arg(short = 'p', long)]
    pinokio: bool,
    /// Run in sandboxed environment (requires flow in DB)
    #[arg(short = 's', long)]
    sandbox: bool,
    config: Section<Puppetflow>,
    console: &mut Console,
) -> laravel::Result<u8> {
    if let Err(error) = guard::ensure("local flow runner").await {
        console.error(error.to_string());

        return Ok(1);
    }

    let Some(id) = id.filter(|id| !id.is_empty()) else {
        console.error("The --id option is required.");

        return Ok(1);
    };

    let mut flow = Flow::find(&id).await?;
    let base_path = laravel::config().app.base_path.clone();
    let body_path = base_path.join(format!("{}/{id}/nodeBody.js", config.cli_flows_dir));
    let run_id = input_run.filter(|run_id| php_truthy(run_id));
    let mut run = None;

    if let Some(run_id) = &run_id {
        run = match run_id.parse::<i64>() {
            Ok(key) => FlowRun::find(key).await?,
            Err(_) => None,
        };
        if run.is_none() {
            console.error(format!("FlowRun #{run_id} not found."));

            return Ok(1);
        }
    }

    if let (true, Some(run), Some(run_id)) = (keep_run_code, &run, &run_id) {
        let Some(snapshot) = run.code_snapshot.as_deref().filter(|code| php_truthy(code)) else {
            console.error(format!("FlowRun #{run_id} has no code_snapshot."));

            return Ok(1);
        };
        write_file(&body_path, snapshot)?;
        console.info(format!(
            "Using code_snapshot from FlowRun #{run_id} → {}",
            body_path.display()
        ));
    } else if keep_flow_code {
        let Some(code) = flow
            .as_ref()
            .and_then(|flow| flow.code.as_deref())
            .filter(|code| php_truthy(code))
        else {
            console.error(format!("No flow found in DB for ID '{id}'."));

            return Ok(1);
        };
        write_file(&body_path, code)?;
        console.info(format!("Fetched from DB → {}", body_path.display()));
    } else {
        if !body_path.exists() {
            console.error(format!("No local nodeBody.js found at {}.", body_path.display()));

            return Ok(1);
        }
        console.info(format!("Using local {}", body_path.display()));
    }

    let context = json!({ "flow_id": id, "enable_breakpoint": true });
    let mut input = Map::new();
    if let (Some(run), Some(run_id)) = (&run, &run_id) {
        input = php_array(run.input.clone().unwrap_or(Value::Null));
        input.insert("$context".to_owned(), context);
        console.info(format!("Loaded input from FlowRun #{run_id}"));
    } else {
        input.insert("$context".to_owned(), context);
    }

    let mut input = input_resource_resolver::resolve(&Value::Object(input));
    if let Some(flow) = &flow {
        input = resolver::resolve(&input, None, &flow.workspace_id, None, true).await?;
    }

    let input_path = base_path.join("data/run-input.json");
    write_file(&input_path, &format!("{}\n", serde_json::to_string_pretty(&input)?))?;
    console.info(format!("Written {}", input_path.display()));

    if sandbox {
        let Some(flow) = flow.as_mut() else {
            console.error("Sandbox mode requires a flow in DB (need owner_id for user directory).");

            return Ok(1);
        };

        let cli_run = cli::bootstrap(flow, &input, &body_path).await?;
        console.info(format!("Sandbox root: {}", cli_run.cwd.display()));
        console.info(format!("Starting sandboxed browser for: {id}"));

        let mut env = cli_run.env.clone();
        env.insert("PINOKIO_ENABLED".to_owned(), "false".to_owned());
        let status = run_process(cli_run.command.clone(), cli_run.cwd.clone(), env.into_iter().collect()).await;
        cli::cleanup(&cli_run);
        let Some(success) = status else {
            console.error("Failed to start node process.");

            return Ok(1);
        };

        return Ok(u8::from(!success));
    }

    let snippets_path = base_path.join("data/run-snippets.js");
    let channels_path = base_path.join("data/run-channels.json");
    let watchers_path = base_path.join("data/run-watchers.json");
    if let Some(flow) = &flow {
        write_file(&snippets_path, &exporter::snippets(flow, None, true).await?)?;
        let snippet_count = Snippet::query()
            .filter(Snippet::workspace_id.eq(&flow.workspace_id))
            .filter(Snippet::is_active.eq(true))
            .filter(Snippet::stale.eq(false))
            .count()
            .await?;
        console.info(format!(
            "Loaded {snippet_count} snippet(s) → {}",
            snippets_path.display()
        ));

        let channels = exporter::channels(flow, None, &mut Vec::new(), true).await?;
        write_file(&channels_path, &channels)?;
        let channel_count = match serde_json::from_str::<Value>(&channels) {
            Ok(Value::Array(channels)) => channels.len(),
            Ok(Value::Object(channels)) => channels.len(),
            _ => 0,
        };
        console.info(format!(
            "Loaded {channel_count} notification channel(s) → {}",
            channels_path.display()
        ));

        write_file(&watchers_path, &exporter::watchers(flow, None, true).await?)?;
    }

    console.info(format!("Starting browser for flow: {id}"));

    let mut env = vec![(
        "PINOKIO_ENABLED".to_owned(),
        if pinokio { "true" } else { "false" }.to_owned(),
    )];
    if let Some(flow) = &flow {
        for (name, path) in [
            ("RUN_SNIPPETS_PATH", &snippets_path),
            ("RUN_CHANNELS_PATH", &channels_path),
            ("RUN_WATCHERS_PATH", &watchers_path),
        ] {
            if path.exists() {
                env.push((name.to_owned(), path.to_string_lossy().into_owned()));
            }
        }

        let vars_env = resolver::build_vars_env(None, &flow.workspace_id, true).await?;
        if !vars_env.is_empty() {
            env.push(("PUPPETFLOW_VARS_ENV".to_owned(), serde_json::to_string(&vars_env)?));
            console.info(format!("Loaded {} variable(s) into $vars", vars_env.len()));
        }
    }

    let command = vec!["node".to_owned(), "main.js".to_owned()];
    let Some(success) = run_process(command, base_path, env).await else {
        console.error("Failed to start node process.");

        return Ok(1);
    };

    Ok(u8::from(!success))
}

/// Terminalize cancelled or timed-out runs whose workers no longer report status
#[command("runs:reconcile-stale")]
pub async fn reconcile_stale(
    /// Seconds allowed after the flow timeout
    #[arg(long, default_value = "120")]
    grace: String,
    /// Maximum active runs processed per invocation
    #[arg(long, default_value = "100")]
    chunk: String,
    console: &mut Console,
) -> laravel::Result<()> {
    let grace = numeric_option(&grace).map_or(120, |grace| grace.max(0));
    let chunk = numeric_option(&chunk).map_or(100, |chunk| chunk.max(1));
    let now = laravel::now().timestamp();
    let mut recovered = 0;

    let runs = FlowRun::query()
        .filter(FlowRun::status.eq("running"))
        .filter(!FlowRun::running_at.is_null())
        .order_by(FlowRun::running_at.asc())
        .order_by(FlowRun::id.asc())
        .limit(chunk as u64)
        .get()
        .await?;
    for mut run in runs {
        match terminalizer::recover_stale_run(&mut run, now, grace).await {
            Ok(Some(status)) => {
                recovered += 1;
                tracing::warn!(flow_id = %run.flow_id, run_id = run.id, status, "stale_flow_run_recovered");
            }
            Ok(None) => {}
            Err(error) => laravel::report(error),
        }
    }

    if recovered > 0 {
        console.info(format!("Recovered {recovered} stale flow run(s)."));
    }

    Ok(())
}

/// Evaluate and fire cron-based triggers that are due
#[command("triggers:run-scheduled")]
pub async fn run_scheduled_triggers(app: Section<AppSettings>, console: &mut Console) -> laravel::Result<()> {
    if let Err(error) = guard::ensure("scheduled triggers").await {
        console.error(error.to_string());

        return Ok(());
    }

    let now = laravel::now().timestamp();
    let triggers = FlowTrigger::query()
        .filter(FlowTrigger::kind.eq("cron"))
        .filter(FlowTrigger::is_active.eq(true))
        .get()
        .await?;

    let mut fired = 0;
    for mut trigger in triggers {
        match fire_if_due(&mut trigger, now, &app.timezone).await {
            Ok(true) => fired += 1,
            Ok(false) => {}
            Err(error) if error.status() == StatusCode::FORBIDDEN => {
                tracing::info!("Cron trigger {} skipped: {error}", trigger.id);
            }
            Err(error) => tracing::error!("Cron trigger {} failed: {error}", trigger.id),
        }
    }

    if fired > 0 {
        console.info(format!("Fired {fired} cron trigger(s)."));
    }

    Ok(())
}

async fn fire_if_due(trigger: &mut FlowTrigger, now: Timestamp, default_timezone: &str) -> laravel::Result<bool> {
    let Some(expression) = trigger
        .config
        .as_ref()
        .and_then(|config| config.get("cron_expression"))
        .and_then(Value::as_str)
        .filter(|expression| !expression.is_empty())
    else {
        return Ok(false);
    };

    let owner = User::find(&trigger.user_id).await?;
    let timezone = owner
        .as_ref()
        .map_or_else(|| default_timezone.to_owned(), |owner| owner.timezone.clone());
    if !cron_is_due(expression, &timezone, now)? {
        return Ok(false);
    }

    if let Some(last_triggered_at) = trigger.last_triggered_at
        && now.duration_since(last_triggered_at).as_secs_f64() < 30.0
    {
        return Ok(false);
    }

    let Some(mut flow) = Flow::find(&trigger.flow_id).await? else {
        return Ok(false);
    };
    let Some(owner) = owner else {
        tracing::warn!("Cron trigger {} skipped: its owner no longer exists.", trigger.id);

        return Ok(false);
    };

    runner::dispatch(
        &mut flow,
        &owner,
        DispatchOptions {
            input: php_array(trigger.input_template.clone().unwrap_or(Value::Null)),
            trigger_type: "schedule".to_owned(),
            trigger_id: Some(trigger.id.clone()),
            ..DispatchOptions::default()
        },
    )
    .await?;
    update!(trigger {
        last_triggered_at: Some(now)
    })
    .await?;

    Ok(true)
}

/// Whether the five-field cron `expression` matches the minute of `now` in `timezone`.
fn cron_is_due(expression: &str, timezone: &str, now: Timestamp) -> laravel::Result<bool> {
    let expression = expression.trim();
    let expression = CRON_ALIASES
        .iter()
        .find(|(alias, _)| alias.eq_ignore_ascii_case(expression))
        .map_or(expression, |(_, expanded)| expanded);
    if expression.split_whitespace().count() != 5 {
        return Err(laravel::Error::msg(format!(
            "{expression} is not a valid CRON expression"
        )));
    }

    let crontab = cronexpr::parse_crontab(&format!("{expression} {timezone}"))
        .map_err(|error| laravel::Error::msg(error.to_string()))?;
    let timestamp = cronexpr::MakeTimestamp::from_second(now.as_second())
        .map_err(|error| laravel::Error::msg(error.to_string()))?;

    crontab
        .matches(timestamp)
        .map_err(|error| laravel::Error::msg(error.to_string()))
}

/// A decoded JSON value as the keyed array PHP merges into: lists keep their indexes as keys.
fn php_array(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        Value::Array(items) => items
            .into_iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item))
            .collect(),
        _ => Map::new(),
    }
}

fn write_file(path: &Path, contents: &str) -> std::io::Result<()> {
    if let Some(directory) = path.parent()
        && !directory.is_dir()
    {
        std::fs::create_dir_all(directory)?;
    }

    std::fs::write(path, contents)
}

/// Runs `command` attached to this terminal, returning whether it exited successfully, or `None`
/// when it couldn't start.
async fn run_process(command: Vec<String>, cwd: PathBuf, env: Vec<(String, String)>) -> Option<bool> {
    let (program, arguments) = command.split_first()?;
    let mut process = std::process::Command::new(program);
    process.args(arguments).current_dir(cwd).envs(env);

    task::spawn_blocking(move || process.status().ok().map(|status| status.success()))
        .await
        .ok()
        .flatten()
}
