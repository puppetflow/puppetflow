// Explicit proprietary scope: the replay recording endpoints and artifact exposure in this file
// implement paid Puppetflow features and are licensed under the Puppetflow Proprietary License.
// See LICENSE_PROPRIETARY.md.

use laravel::auth::Authenticated;
use laravel::db::col;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Map, Value, json};

use super::input::{self, Rule};
use super::{authorized_flow, error, model_not_found};
use crate::models::{Flow, FlowRun, User};
use crate::policies::FlowRunPolicy;
use crate::proprietary::authorization::visibility;
use crate::proprietary::services::feature_flags;
use crate::services::runs::serialization::{self, Projection, RUN_COLUMNS};
use crate::services::runtime::signals::{self, SignalResult};
use crate::services::storage::paths::RunPaths;
use crate::services::storage::queries::{self, ArtifactFile};
use crate::services::storage::responses;

const ARTIFACT_API_TYPES: [&str; 2] = ["screenshots", "downloads"];

/// The `flow_runs` columns in table order, as a route-bound run serializes.
const TABLE_COLUMNS: &[&str] = &[
    "id",
    "flow_id",
    "triggered_by",
    "trigger_type",
    "status",
    "input",
    "output",
    "error_message",
    "console_logs",
    "code_snapshot",
    "duration_ms",
    "screenshots_count",
    "downloads_count",
    "created_at",
    "updated_at",
    "has_recording",
    "webhook_info",
    "resolved_secrets",
    "trigger_id",
    "action_results",
    "legend",
    "meta",
    "running_at",
    "action_logs",
    "internal_meta",
    "runtime_wait_id",
    "runtime_waiting_at",
    "runtime_continue_requested_at",
    "runtime_consumed_wait_id",
    "runtime_consumed_at",
    "cancellation_requested_at",
    "is_production",
    "manual_run_score_audit",
    "queue_index",
    "flow_version_id",
    "runtime_validation_message",
    "proxy_snapshot",
    "recording_size_bytes",
    "screenshots_size_bytes",
    "downloads_size_bytes",
    "flow_data_size_bytes",
    "console_logs_size_bytes",
    "storage_size_bytes",
    "sniff_bodies_size_bytes",
];

#[derive(serde::Deserialize)]
pub struct FlowParams {
    id: String,
}

#[derive(serde::Deserialize)]
pub struct RunParams {
    id: String,
    run: String,
}

#[derive(serde::Deserialize)]
pub struct ArtifactParams {
    id: String,
    run: String,
    r#type: String,
}

#[derive(serde::Deserialize)]
pub struct DownloadParams {
    id: String,
    run: String,
    r#type: String,
    filename: String,
}

#[derive(serde::Deserialize)]
pub struct SniffBodyParams {
    id: String,
    run: String,
    capture_id: String,
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<FlowParams>,
    request: Request,
) -> laravel::Result<Response> {
    let flow = match authorized_flow(&params.id, &user).await? {
        Ok(flow) => flow,
        Err(response) => return Ok(response),
    };
    let input = input::all(&request);
    let mut query = FlowRun::query()
        .filter(FlowRun::flow_id.eq(&flow.id))
        .filter(visibility::flow_runs_for_user(&user, Some(&flow.workspace_id)).await?)
        .latest(FlowRun::created_at);
    if input.contains_key("status") {
        query = match input::string(&input, "status") {
            Some(status) => query.filter(FlowRun::status.eq(status)),
            None => query.filter(col("flow_runs.status").is_null()),
        };
    }

    let per_page = input::integer_or(&input, "per_page", 20).clamp(1, 100) as u64;
    let page = query.paginate(per_page).await?;
    let visible = visible_fields(&input);
    let recording_enabled = feature_flags::enabled("recording_enabled").await?;
    let mut serialized = serialization::client_runs(page.items(), Projection::list(RUN_COLUMNS).visible(&visible))
        .await?
        .into_iter();
    let page = page.map(|run| {
        let mut array = serialized.next().unwrap_or(Value::Null);
        if let Value::Object(attributes) = &mut array {
            apply_listed_fields(attributes, &run, recording_enabled);
        }
        array
    });

    Ok(Json(serde_json::to_value(page)?).into_response())
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<RunParams>,
    request: Request,
) -> laravel::Result<Response> {
    let run = bound_run(&params.run).await?;
    let flow = match authorized_flow(&params.id, &user).await? {
        Ok(flow) => flow,
        Err(response) => return Ok(response),
    };
    authorize_run(&user, &flow, &run, RunAbility::View).await?;

    let input = input::all(&request);
    let visible = visible_fields(&input);
    let recording_enabled = feature_flags::enabled("recording_enabled").await?;
    let mut data = match serialization::client_run(&run, Projection::list(TABLE_COLUMNS).visible(&visible)).await? {
        Value::Object(data) => data,
        _ => Map::new(),
    };
    apply_listed_fields(&mut data, &run, recording_enabled);

    let wait_id = run.runtime_wait_id.map(|wait_id| wait_id.to_string());
    data.insert(
        "waiting_for_human_validation".to_owned(),
        Value::Bool(wait_id.is_some()),
    );
    data.insert("human_validation_wait_id".to_owned(), json!(wait_id));
    data.insert(
        "artifacts".to_owned(),
        artifacts_of(&flow, &run, recording_enabled).await?,
    );

    Ok(Json(Value::Object(data)).into_response())
}

pub async fn result(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<RunParams>,
) -> laravel::Result<Response> {
    let run = bound_run(&params.run).await?;
    let flow = match authorized_flow(&params.id, &user).await? {
        Ok(flow) => flow,
        Err(response) => return Ok(response),
    };
    authorize_run(&user, &flow, &run, RunAbility::View).await?;

    let mut redacted =
        serialization::client_array(&run, Projection::list(&["output", "error_message"]).without_relations());

    Ok(Json(json!({
        "run_id": run.id,
        "status": run.status,
        "output": redacted.remove("output").unwrap_or(Value::Null),
        "error_message": redacted.remove("error_message").unwrap_or(Value::Null),
        "duration_ms": run.duration_ms,
    }))
    .into_response())
}

pub async fn continue_run(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<RunParams>,
    request: Request,
) -> laravel::Result<Response> {
    let run = bound_run(&params.run).await?;
    let flow = match authorized_flow(&params.id, &user).await? {
        Ok(flow) => flow,
        Err(response) => return Ok(response),
    };
    authorize_run(&user, &flow, &run, RunAbility::Continue).await?;

    let input = input::all(&request);
    input::validate(&input, vec![("wait_id", vec![Rule::Required, Rule::Uuid])]).await?;
    let wait_id = input::string(&input, "wait_id")
        .and_then(|wait_id| wait_id.parse::<Uuid>().ok())
        .ok_or_else(|| laravel::abort(422))?;

    let result = signals::request_continuation(run.id, wait_id).await?;
    if result != SignalResult::Accepted {
        let message = match result {
            SignalResult::Inactive => "Run is not active.",
            _ => "Run is not waiting for this validation request.",
        };
        return Ok(error(409, message));
    }

    Ok(Json(json!({
        "run_id": run.id,
        "status": run.status,
        "continue_requested": true,
    }))
    .into_response())
}

pub async fn artifacts(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<ArtifactParams>,
) -> laravel::Result<Response> {
    let run = bound_run(&params.run).await?;
    feature_flags::abort_if_disabled("recording_enabled").await?;
    let flow = match authorized_flow(&params.id, &user).await? {
        Ok(flow) => flow,
        Err(response) => return Ok(response),
    };
    authorize_run(&user, &flow, &run, RunAbility::View).await?;

    if !ARTIFACT_API_TYPES.contains(&params.r#type.as_str()) {
        return Ok(error(422, "Invalid artifact type."));
    }

    let files = queries::artifact_files(&run, &RunPaths::new(&flow, run.id), &params.r#type).await?;

    Ok(Json(files).into_response())
}

pub async fn recording(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<RunParams>,
) -> laravel::Result<Response> {
    serve_recording(&user, &params, false).await
}

pub async fn recording_lastshot(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<RunParams>,
) -> laravel::Result<Response> {
    serve_recording(&user, &params, true).await
}

pub async fn download_artifact(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<DownloadParams>,
) -> laravel::Result<Response> {
    let run = bound_run(&params.run).await?;
    feature_flags::abort_if_disabled("recording_enabled").await?;
    let flow = match authorized_flow(&params.id, &user).await? {
        Ok(flow) => flow,
        Err(response) => return Ok(response),
    };
    authorize_run(&user, &flow, &run, RunAbility::View).await?;

    if !ARTIFACT_API_TYPES.contains(&params.r#type.as_str()) {
        return Err(laravel::abort(404));
    }

    responses::make_for_run(&run, &RunPaths::new(&flow, run.id), &params.r#type, &params.filename)
        .await?
        .ok_or_else(|| laravel::abort(404))
}

pub async fn sniff_body(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<SniffBodyParams>,
) -> laravel::Result<Response> {
    let is_capture_id = params.capture_id.len() == 32
        && params
            .capture_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if !is_capture_id {
        return Err(laravel::abort(404));
    }
    let run = bound_run(&params.run).await?;
    let flow = match authorized_flow(&params.id, &user).await? {
        Ok(flow) => flow,
        Err(response) => return Ok(response),
    };
    authorize_run(&user, &flow, &run, RunAbility::View).await?;

    responses::make_sniff_body(run.id, &params.capture_id)
        .await?
        .ok_or_else(|| laravel::abort(404))
}

async fn serve_recording(user: &User, params: &RunParams, lastshot: bool) -> laravel::Result<Response> {
    let run = bound_run(&params.run).await?;
    feature_flags::abort_if_disabled("recording_enabled").await?;
    let flow = match authorized_flow(&params.id, user).await? {
        Ok(flow) => flow,
        Err(response) => return Ok(response),
    };
    authorize_run(user, &flow, &run, RunAbility::View).await?;

    responses::make_recording(&run, &RunPaths::new(&flow, run.id), lastshot)
        .await?
        .ok_or_else(|| laravel::abort(404))
}

async fn bound_run(key: &str) -> laravel::Result<FlowRun> {
    let run = match key.parse::<i64>() {
        Ok(id) => FlowRun::find(id).await?,
        Err(_) => None,
    };

    run.ok_or_else(|| model_not_found("FlowRun", key))
}

#[derive(Clone, Copy)]
enum RunAbility {
    View,
    Continue,
}

async fn authorize_run(user: &User, flow: &Flow, run: &FlowRun, ability: RunAbility) -> laravel::Result<()> {
    laravel::abort_if(run.flow_id != flow.id, 404)?;
    let allowed = match ability {
        RunAbility::View => user.can(FlowRunPolicy::view, run).await?,
        RunAbility::Continue => user.can(FlowRunPolicy::continue_run, run).await?,
    };

    laravel::abort_if(!allowed, 404)
}

/// The hidden fields the request asks to see: `?logs=1` and `?code=1`.
fn visible_fields(input: &Map<String, Value>) -> Vec<&'static str> {
    let mut visible = Vec::new();
    if input::boolean(input, "logs") {
        visible.push("console_logs");
    }
    if input::boolean(input, "code") {
        visible.push("code_snapshot");
    }

    visible
}

/// Lists trust the backfilled `has_recording` column, and load the trigger's id only.
fn apply_listed_fields(attributes: &mut Map<String, Value>, run: &FlowRun, recording_enabled: bool) {
    attributes.insert(
        "has_recording".to_owned(),
        Value::Bool(recording_enabled && run.has_recording),
    );
    if let Some(trigger) = attributes.get_mut("trigger")
        && let Some(id) = trigger.get("id").cloned()
    {
        *trigger = json!({ "id": id });
    }
}

async fn artifacts_of(flow: &Flow, run: &FlowRun, recording_enabled: bool) -> laravel::Result<Value> {
    if !recording_enabled {
        return Ok(json!([]));
    }

    let app_url = laravel::config().app.url.trim_end_matches('/').to_owned();
    let base = format!("{app_url}/api/v1/flows/{}/runs/{}", flow.id, run.id);
    let paths = RunPaths::new(flow, run.id);
    let downloads = queries::artifact_files(run, &paths, "downloads").await?;
    let screenshots = queries::artifact_files(run, &paths, "screenshots").await?;
    let recording = if queries::recording_exists(run, &paths).await? {
        let lastshot = queries::recording_lastshot_exists(run, &paths)
            .await?
            .then(|| format!("{base}/recording/lastshot"));
        json!({
            "file": format!("{base}/recording"),
            "player": format!("{app_url}/flows/{}/runs/{}/recording/player", flow.id, run.id),
            "lastshot": lastshot,
        })
    } else {
        Value::Null
    };

    Ok(json!({
        "downloads": artifact_urls(&downloads, &base, "downloads"),
        "screenshots": artifact_urls(&screenshots, &base, "screenshots"),
        "recording": recording,
    }))
}

fn artifact_urls(files: &[ArtifactFile], base: &str, kind: &str) -> Value {
    Value::Array(
        files
            .iter()
            .map(|file| {
                let path = file
                    .name
                    .split('/')
                    .map(|segment| urlencoding::encode(segment).into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                json!({
                    "name": file.name,
                    "size": file.size,
                    "modified_at": file.modified_at,
                    "url": format!("{base}/artifacts/{kind}/{path}"),
                })
            })
            .collect(),
    )
}
