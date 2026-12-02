use laravel::cache;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::http::{CurrentContext, back_with_error, back_with_success};
use crate::models::{Flow, FlowRun, FlowUserInput, User};
use crate::policies::FlowRunPolicy;
use crate::proprietary::authorization::visibility;
use crate::proprietary::policies::FlowPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::explorer::access;
use crate::services::flow::query::tree;
use crate::services::flow::serialization as flow_serialization;
use crate::services::runs::dispatcher::DispatchOptions;
use crate::services::runs::proxy::ProxyOverride;
use crate::services::runs::serialization::{self, Projection, RUN_COLUMNS};
use crate::services::runs::{cleanup, runner, terminalizer};
use crate::services::runtime::signals::{self, SignalResult};
use crate::services::runtime::stream;
use crate::services::storage::paths::RunPaths;
use crate::services::storage::{queries, responses};

const ARTIFACT_API_TYPES: [&str; 2] = ["screenshots", "downloads"];
const ACTIVE_STATUSES: [&str; 2] = ["pending", "running"];
const CLIENT_VISIBLE: &[&str] = &["console_logs", "action_logs", "code_snapshot"];
const CLIENT_VISIBLE_WITH_INTERNAL_META: &[&str] = &["console_logs", "action_logs", "code_snapshot", "internal_meta"];
const LIVE_PROGRESS_COLUMNS: &[&str] = &["id", "flow_id", "triggered_by", "status", "running_at", "console_logs"];

#[laravel::input]
#[validate(authenticated)]
pub struct StoreRun {
    input: Option<Map<String, Value>>,
    #[validate(max_length(2000000))]
    code_override: Option<String>,
    is_rerun: Option<bool>,
    #[validate(one_of("none", "auto", "specific"))]
    proxy_mode: Option<String>,
    #[validate(required_if(proxy_mode, "specific"))]
    workspace_proxy_id: Option<i64>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct ContinueRun {
    #[validate(required, uuid)]
    wait_id: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct DestroyRuns {
    #[validate(required, min_items(1))]
    ids: Vec<i64>,
}

#[derive(Deserialize)]
pub struct ArtifactParams {
    r#type: String,
}

#[derive(Deserialize)]
pub struct DownloadParams {
    r#type: String,
    filename: String,
}

#[derive(Deserialize)]
pub struct SniffBodyParams {
    capture_id: String,
}

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut flow: Flow,
    Valid(input): Valid<StoreRun>,
) -> laravel::Result<Redirect> {
    authorize_flow(&user, &flow, &workspace.id, FlowAbility::Execute).await?;
    if input.code_override.is_some() {
        authorize_flow(&user, &flow, &workspace.id, FlowAbility::Update).await?;
    }

    let run_input = input.input.unwrap_or_default();
    if !input.is_rerun.unwrap_or(false) {
        remember_input(&flow, &user, &run_input).await?;
    }

    // The proxy router checks that the selected proxy is visible to the running user.
    let proxy_override = ProxyOverride::from_request(input.proxy_mode.as_deref(), input.workspace_proxy_id);
    runner::dispatch(
        &mut flow,
        &user,
        DispatchOptions {
            input: run_input,
            code_override: input.code_override,
            proxy_override,
            ..DispatchOptions::default()
        },
    )
    .await?;

    Ok(back_with_success("Flow run queued."))
}

pub async fn index(CurrentContext { user, workspace, .. }: CurrentContext, flow: Flow) -> laravel::Result<Json<Value>> {
    authorize_flow(&user, &flow, &workspace.id, FlowAbility::View).await?;

    let paginated = FlowRun::query()
        .filter(FlowRun::flow_id.eq(&flow.id))
        .filter(visibility::flow_runs_for_user(&user, Some(&flow.workspace_id)).await?)
        .latest(FlowRun::created_at)
        .paginate(20)
        .await?;
    // Lists trust the backfilled has_recording column; the live artifact check is reserved for
    // the show/download endpoints.
    let recording_enabled = feature_flags::enabled("recording_enabled").await?;
    let mut serialized =
        serialization::client_runs(paginated.items(), Projection::list(RUN_COLUMNS).visible(CLIENT_VISIBLE))
            .await?
            .into_iter();
    let paginated = paginated.map(|run| {
        let mut array = serialized.next().unwrap_or(Value::Null);
        array["has_recording"] = Value::Bool(recording_enabled && run.has_recording);
        array
    });

    Ok(Json(serde_json::to_value(paginated)?))
}

#[laravel::query]
pub struct ShowQuery {
    console_logs_after: Option<String>,
    include_nodal_preview: Option<String>,
}

#[derive(Deserialize)]
pub struct ShowParams {
    flow_run: String,
}

pub async fn show(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    Params(params): Params<ShowParams>,
    Query(query): Query<ShowQuery>,
) -> laravel::Result<Json<Value>> {
    authorize_flow(&user, &flow, &workspace.id, FlowAbility::View).await?;
    let run = match params.flow_run.parse::<i64>() {
        Ok(id) => FlowRun::find(id).await?,
        Err(_) => None,
    }
    .ok_or_else(|| {
        laravel::abort_with(
            404,
            format!("No query results for model [App\\Models\\FlowRun] {}", params.flow_run),
        )
    })?;
    if let Some(after) = &query.console_logs_after {
        let after = crate::support::coerce::to_int(&Value::String(after.clone()))
            .unwrap_or(0)
            .max(0);
        return show_live_progress(&user, &flow, &workspace.id, run, after).await;
    }
    let include_nodal_preview = query
        .include_nodal_preview
        .as_ref()
        .is_some_and(|value| query_boolean(&Value::String(value.clone())));
    authorize_run(&user, &flow, &run, &workspace.id, RunAbility::View).await?;

    let projection = if include_nodal_preview {
        Projection::list(RUN_COLUMNS)
            .visible(CLIENT_VISIBLE_WITH_INTERNAL_META)
            .with_internal_meta()
    } else {
        Projection::list(RUN_COLUMNS).visible(CLIENT_VISIBLE)
    };
    let mut array = serialization::client_run(&run, projection).await?;
    let has_recording = feature_flags::enabled("recording_enabled").await?
        && queries::recording_exists(&run, &RunPaths::new(&flow, run.id)).await?;
    array["has_recording"] = Value::Bool(has_recording);
    if let Some(array) = array.as_object_mut() {
        let index = array.keys().position(|key| key == "trigger").unwrap_or(array.len());
        array.shift_insert(index, "flow".to_owned(), flow_serialization::flow_value(&flow));
    }

    Ok(Json(array))
}

/// Polled while a run is active. Console logs only grow until the run ends, so the client sends
/// how many lines it already has and receives the new ones.
async fn show_live_progress(
    user: &User,
    flow: &Flow,
    workspace_id: &str,
    mut run: FlowRun,
    after: i64,
) -> laravel::Result<Json<Value>> {
    authorize_run(user, flow, &run, workspace_id, RunAbility::View).await?;

    let (count, remaining) = match run.console_logs.as_ref() {
        Some(Value::Array(logs)) => {
            let skip = usize::try_from(after).unwrap_or(usize::MAX);
            let remaining: Vec<Value> = logs.iter().skip(skip).cloned().collect();
            (logs.len(), (!remaining.is_empty()).then_some(Value::Array(remaining)))
        }
        _ => (0, None),
    };
    run.console_logs = remaining.into();

    let mut array =
        serialization::client_array(&run, Projection::list(LIVE_PROGRESS_COLUMNS).visible(&["console_logs"]));
    array.insert("console_logs_count".to_owned(), json!(count));
    let console_logs = array
        .remove("console_logs")
        .filter(|logs| !logs.is_null())
        .unwrap_or(json!([]));
    array.insert("console_logs".to_owned(), console_logs);
    array.insert("console_logs_offset".to_owned(), json!(after));

    Ok(Json(Value::Object(array)))
}

pub async fn artifacts(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    run: FlowRun,
    Params(params): Params<ArtifactParams>,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("recording_enabled").await?;
    authorize_flow(&user, &flow, &workspace.id, FlowAbility::View).await?;
    authorize_run(&user, &flow, &run, &workspace.id, RunAbility::View).await?;

    if !ARTIFACT_API_TYPES.contains(&params.r#type.as_str()) {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "error": "Invalid artifact type." })),
        )
            .into_response());
    }

    let files = queries::artifact_files(&run, &RunPaths::new(&flow, run.id), &params.r#type).await?;

    Ok(Json(files).into_response())
}

pub async fn download_artifact(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    run: FlowRun,
    Params(params): Params<DownloadParams>,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("recording_enabled").await?;
    authorize_flow(&user, &flow, &workspace.id, FlowAbility::View).await?;
    authorize_run(&user, &flow, &run, &workspace.id, RunAbility::View).await?;

    if !ARTIFACT_API_TYPES.contains(&params.r#type.as_str()) {
        return Err(laravel::abort(404));
    }

    responses::make_for_run(&run, &RunPaths::new(&flow, run.id), &params.r#type, &params.filename)
        .await?
        .ok_or_else(|| laravel::abort(404))
}

pub async fn sniff_body(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    run: FlowRun,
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
    authorize_flow(&user, &flow, &workspace.id, FlowAbility::View).await?;
    authorize_run(&user, &flow, &run, &workspace.id, RunAbility::View).await?;

    responses::make_sniff_body(run.id, &params.capture_id)
        .await?
        .ok_or_else(|| laravel::abort(404))
}

pub async fn kill(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    mut run: FlowRun,
) -> laravel::Result<Redirect> {
    authorize_run(&user, &flow, &run, &workspace.id, RunAbility::Kill).await?;

    let requested = terminalizer::cancel_active_run(&mut run, &format!("Cancelled by user {}.", user.name)).await?;
    if requested {
        let remembered = async {
            cache::put(&format!("flow_run_kill:{}", run.id), &true, 600.seconds()).await?;
            cache::put(&format!("flow_run_killed_by:{}", run.id), &user.name, 600.seconds()).await
        };
        if let Err(error) = remembered.await {
            laravel::report(error);
        }
    }

    Ok(if requested {
        back_with_success("Run cancellation requested.")
    } else {
        back_with_error("Run is not active.")
    })
}

pub async fn continue_run(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    run: FlowRun,
    request: Request,
) -> laravel::Result<Response> {
    authorize_run(&user, &flow, &run, &workspace.id, RunAbility::Continue).await?;
    let input: ContinueRun = request.validate().await?;
    let wait_id = input.wait_id.parse::<Uuid>().map_err(|_| laravel::abort(422))?;
    let result = signals::request_continuation(run.id, wait_id).await?;
    let expects_json = expects_json(&request);
    if result != SignalResult::Accepted {
        let message = match result {
            SignalResult::Inactive => "Run is not active.",
            _ => "Run is not waiting for this validation request.",
        };

        return Ok(if expects_json {
            (StatusCode::CONFLICT, Json(json!({ "message": message }))).into_response()
        } else {
            back_with_error(message).into_response()
        });
    }

    Ok(if expects_json {
        Json(json!({ "continue_requested": true })).into_response()
    } else {
        back_with_success("Run will continue.").into_response()
    })
}

pub async fn wait_status(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    run: FlowRun,
) -> laravel::Result<Json<Value>> {
    authorize_flow(&user, &flow, &workspace.id, FlowAbility::View).await?;
    authorize_run(&user, &flow, &run, &workspace.id, RunAbility::View).await?;

    let wait_id = run.runtime_wait_id.map(|wait_id| wait_id.to_string());
    let validation_message = run
        .runtime_validation_message
        .clone()
        .filter(|message| !message.is_empty());

    Ok(Json(json!({
        "waiting": wait_id.is_some(),
        "wait_id": wait_id,
        "validation_message": if wait_id.is_some() { validation_message } else { None },
    })))
}

pub async fn stream_token(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    run: FlowRun,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("live_view_enabled").await?;
    authorize_flow(&user, &flow, &workspace.id, FlowAbility::View).await?;
    authorize_run(&user, &flow, &run, &workspace.id, RunAbility::View).await?;

    let can_control = user.can(FlowRunPolicy::continue_run, &run).await?;
    let role = if can_control {
        stream::ROLE_CONTROLLER
    } else {
        stream::ROLE_VIEWER
    };
    let token = stream::issue(&run, role, None)?;

    Ok(Json(json!({
        "url": stream::public_url(&run, role),
        "protocol": stream::protocol(&token),
        "can_control": can_control,
        "expires_at": token.expires,
    }))
    .with_header("cache-control", "no-store, private")
    .into_response())
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    run: FlowRun,
) -> laravel::Result<Redirect> {
    authorize_run(&user, &flow, &run, &workspace.id, RunAbility::Delete).await?;

    if ACTIVE_STATUSES.contains(&run.status.as_str()) {
        return Ok(back_with_error("Cannot delete an active run."));
    }

    cleanup::delete_run(&run).await?;

    Ok(back_with_success("Run deleted."))
}

pub async fn destroy_batch(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    Valid(input): Valid<DestroyRuns>,
) -> laravel::Result<Redirect> {
    authorize_flow(&user, &flow, &workspace.id, FlowAbility::Update).await?;

    let has_active = FlowRun::query()
        .filter(FlowRun::flow_id.eq(&flow.id))
        .filter(FlowRun::id.is_in(input.ids.clone()))
        .filter(FlowRun::status.is_in(ACTIVE_STATUSES))
        .exists()
        .await?;
    if has_active {
        return Ok(back_with_error("Cannot delete active runs."));
    }

    let runs = FlowRun::query()
        .filter(FlowRun::flow_id.eq(&flow.id))
        .filter(FlowRun::id.is_in(input.ids))
        .get()
        .await?;
    cleanup::delete_runs(&runs).await?;

    Ok(back_with_success(format!("Deleted {} run(s).", runs.len())))
}

pub async fn destroy_all(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
) -> laravel::Result<Redirect> {
    authorize_flow(&user, &flow, &workspace.id, FlowAbility::Update).await?;

    let has_active = FlowRun::query()
        .filter(FlowRun::flow_id.eq(&flow.id))
        .filter(FlowRun::status.is_in(ACTIVE_STATUSES))
        .exists()
        .await?;
    if has_active {
        return Ok(back_with_error("Cannot clear runs while a run is active."));
    }

    let count = cleanup::delete_all_runs(&flow).await?;

    Ok(back_with_success(format!("Cleared {count} run(s).")))
}

pub async fn recording(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    run: FlowRun,
) -> laravel::Result<Response> {
    serve_recording(&user, &workspace.id, &flow, &run, false).await
}

pub async fn recording_lastshot(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    run: FlowRun,
) -> laravel::Result<Response> {
    serve_recording(&user, &workspace.id, &flow, &run, true).await
}

pub async fn recording_player(
    CurrentContext {
        user,
        workspace,
        authorization,
    }: CurrentContext,
    flow: Flow,
    run: FlowRun,
) -> laravel::Result<Page> {
    feature_flags::abort_if_disabled("recording_enabled").await?;
    authorize_flow(&user, &flow, &workspace.id, FlowAbility::View).await?;
    authorize_run(&user, &flow, &run, &workspace.id, RunAbility::View).await?;

    let has_file = queries::recording_exists(&run, &RunPaths::new(&flow, run.id)).await?;
    let mut run_array = serialization::client_array(&run, Projection::list(RUN_COLUMNS).visible(&["action_logs"]));
    run_array.insert("triggered_by_user".to_owned(), Value::Null);
    run_array.insert("flow".to_owned(), flow_serialization::flow_value(&flow));
    let workspace_id = flow.workspace_id.as_str();
    let team_ids = access::visible_team_ids(&authorization, workspace_id).await?;
    let recording_url = has_file.then(|| laravel::url::to(&format!("/flows/{}/runs/{}/recording", flow.id, run.id)));

    Ok(inertia::render(
        "Flow/RecordingPlayer/RecordingPlayerPage",
        props! {
            "flow" => flow_serialization::flow_value(&flow),
            "run" => Value::Object(run_array),
            "recordingUrl" => recording_url,
            "personalTree" => tree::personal(workspace_id, &user).await?,
            "workspaceTree" => tree::workspace(workspace_id, &user).await?,
            "teamTrees" => tree::teams(workspace_id, &user, &team_ids).await?,
        },
    ))
}

pub async fn recording_player_short(
    CurrentContext { user, workspace, .. }: CurrentContext,
    run: FlowRun,
) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("recording_enabled").await?;
    let Some(flow) = Flow::find(&run.flow_id).await? else {
        return Err(laravel::abort(404));
    };
    laravel::abort_if(flow.workspace_id != workspace.id, 404)?;
    laravel::abort_if(!user.can(FlowPolicy::view, &flow).await?, 404)?;
    laravel::abort_if(!user.can(FlowRunPolicy::view, &run).await?, 404)?;

    Ok(Redirect::to(laravel::url::to(&format!(
        "/flows/{}/runs/{}/recording/player",
        flow.id, run.id
    ))))
}

async fn serve_recording(
    user: &User,
    workspace_id: &str,
    flow: &Flow,
    run: &FlowRun,
    lastshot: bool,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("recording_enabled").await?;
    authorize_flow(user, flow, workspace_id, FlowAbility::View).await?;
    authorize_run(user, flow, run, workspace_id, RunAbility::View).await?;

    responses::make_recording(run, &RunPaths::new(flow, run.id), lastshot)
        .await?
        .ok_or_else(|| laravel::abort(404))
}

async fn remember_input(flow: &Flow, user: &User, input: &Map<String, Value>) -> laravel::Result<()> {
    let input = (!input.is_empty()).then(|| Value::Object(input.clone()));
    let existing = FlowUserInput::query()
        .filter(FlowUserInput::flow_id.eq(&flow.id))
        .filter(FlowUserInput::user_id.eq(&user.id))
        .first()
        .await?;
    match existing {
        Some(existing) => {
            if input != *existing.input {
                update!(FlowUserInput::query().filter(FlowUserInput::id.eq(existing.id)) { input }).await?;
            }
        }
        None => {
            create!(FlowUserInput {
                flow_id: &flow.id,
                user_id: &user.id,
                input,
            })
            .await?;
        }
    }

    Ok(())
}

#[derive(Clone, Copy)]
enum FlowAbility {
    View,
    Execute,
    Update,
}

#[derive(Clone, Copy)]
enum RunAbility {
    View,
    Delete,
    Continue,
    Kill,
}

async fn authorize_flow(user: &User, flow: &Flow, workspace_id: &str, ability: FlowAbility) -> laravel::Result<()> {
    laravel::abort_if(flow.workspace_id != workspace_id, 404)?;
    match ability {
        FlowAbility::View => user.authorize(FlowPolicy::view, flow).await,
        FlowAbility::Execute => user.authorize(FlowPolicy::execute, flow).await,
        FlowAbility::Update => user.authorize(FlowPolicy::update, flow).await,
    }
}

async fn authorize_run(
    user: &User,
    flow: &Flow,
    run: &FlowRun,
    workspace_id: &str,
    ability: RunAbility,
) -> laravel::Result<()> {
    laravel::abort_if(flow.workspace_id != workspace_id, 404)?;
    laravel::abort_if(run.flow_id != flow.id, 404)?;
    match ability {
        RunAbility::View => user.authorize(FlowRunPolicy::view, run).await,
        RunAbility::Delete => user.authorize(FlowRunPolicy::delete, run).await,
        RunAbility::Continue => user.authorize(FlowRunPolicy::continue_run, run).await,
        RunAbility::Kill => user.authorize(FlowRunPolicy::kill_run, run).await,
    }
}

/// Laravel's `expectsJson`: an AJAX request accepting anything, or one preferring JSON.
pub fn expects_json(request: &Request) -> bool {
    let accepts_any = request
        .header("accept")
        .is_none_or(|accept| accept.trim().is_empty() || accept.contains("*/*") || accept.contains("*"));
    let pjax = request.header("x-pjax").is_some();

    (request.ajax() && !pjax && accepts_any) || request.wants_json()
}

/// `$request->boolean()`: `1`, `"1"`, `true`, `"true"`, `"on"` and `"yes"` are true.
fn query_boolean(value: &Value) -> bool {
    match value {
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_i64() == Some(1),
        Value::String(text) => ["1", "true", "on", "yes"].contains(&text.to_lowercase().as_str()),
        _ => false,
    }
}
