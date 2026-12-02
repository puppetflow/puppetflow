use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::models::{Flow, User};
use crate::services::runs::proxy;
use crate::services::runtime::environment::{self, Environment};
use crate::services::runtime::runspace::{self, Directories, RunspaceFiles};
use crate::services::runtime::{exporter, process};
use crate::services::storage::paths;
use crate::services::variable::resolver;

const CLI_FILES: [&str; 5] = [
    "_run-input.json",
    "_run-payload.js",
    "_run-channels.json",
    "_run-watchers.json",
    "_run-snippets.js",
];

/// A runtime process prepared for a local command-line run, outside of any flow run.
pub struct CliRun {
    pub command: Vec<String>,
    pub env: Environment,
    pub cwd: PathBuf,
    pub sandbox: PathBuf,
}

/// Prepares a command-line run of `code_path` with every resource of the workspace available.
pub async fn bootstrap(flow: &mut Flow, input: &Value, code_path: &Path) -> laravel::Result<CliRun> {
    let base_path = paths::absolute_flow_path(flow, true).await?.join("_cli_run");
    let tmp = base_path.join("tmp");
    if !tmp.is_dir() {
        std::fs::create_dir_all(&tmp)?;
    }
    let sandbox = runspace::bootstrap_sandbox(&base_path)?;
    let payload = std::fs::read_to_string(code_path)
        .map_err(|_| laravel::Error::msg(format!("Unable to read flow code at {}.", code_path.display())))?;

    let files = RunspaceFiles {
        input: sandbox.join("_run-input.json"),
        payload: sandbox.join("_run-payload.js"),
        channels: sandbox.join("_run-channels.json"),
        watchers: sandbox.join("_run-watchers.json"),
        snippets: sandbox.join("_run-snippets.js"),
        ..RunspaceFiles::default()
    };
    runspace::write_private_file(&files.input, &format!("{}\n", serde_json::to_string_pretty(input)?))?;
    runspace::write_private_file(&files.payload, &payload)?;
    runspace::write_private_file(
        &files.channels,
        &exporter::channels(flow, None, &mut Vec::new(), true).await?,
    )?;
    runspace::write_private_file(&files.watchers, &exporter::watchers(flow, None, true).await?)?;
    runspace::write_private_file(&files.snippets, &exporter::snippets(flow, None, true).await?)?;

    let owner = User::find(&flow.owner_id)
        .await?
        .ok_or_else(|| laravel::Error::msg("Flow owner could not be resolved for proxy routing."))?;
    let proxy_snapshot = proxy::resolve(flow, &owner, None).await?;
    let directories = Directories::from([("tmp".to_owned(), tmp)]);
    let mut env = environment::build(flow, &files, &directories, None, Some(&sandbox), Some(&proxy_snapshot)).await?;
    env.insert(
        "PUPPETFLOW_RUN_ARTIFACTS_BASE_PATH".to_owned(),
        base_path.to_string_lossy().into_owned(),
    );
    let vars_env = resolver::build_vars_env(None, &flow.workspace_id, true).await?;
    if !vars_env.is_empty() {
        env.insert("PUPPETFLOW_VARS_ENV".to_owned(), serde_json::to_string(&vars_env)?);
    }

    Ok(CliRun {
        command: process::command(flow, &sandbox, false),
        env,
        cwd: paths::absolute_user_path(&flow.owner_id, true).await?,
        sandbox,
    })
}

pub fn cleanup(run: &CliRun) {
    for file in CLI_FILES {
        let _ = std::fs::remove_file(run.sandbox.join(file));
    }
    runspace::cleanup_sandbox(&run.sandbox);
}

/// The local `nodeBody.js` of a flow exported for command-line runs, when it exists.
pub fn cli_flow_path(flow: &Flow) -> Option<PathBuf> {
    let config = laravel::config();
    let directory = &config.section::<crate::config::puppetflow::Puppetflow>().cli_flows_dir;
    let path = config
        .app
        .base_path
        .join(format!("{directory}/{}/nodeBody.js", flow.id));

    path.exists().then_some(path)
}
