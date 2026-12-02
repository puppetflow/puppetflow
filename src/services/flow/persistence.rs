//! Writes flows the way every flow write must happen: content changes refresh
//! `content_updated_at`, published creations get their first version, and deletions refuse flows
//! with active runs and clean up their stored files.

use laravel::db::{self, col};
use laravel::model::create;
use laravel::time::Timestamp;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value};

use crate::models::{Flow, FlowRun, FlowRunArtifact, FlowVersion};
use crate::services::storage::{deletions, uploads};
use crate::support::{datetime, ids, storage_path};

macro_rules! fill_flow {
    ($builder:ident, $data:expr) => {{
        let data: &Map<String, Value> = $data;
        if let Some(value) = data.get("name") {
            $builder = $builder.name(text(value));
        }
        if let Some(value) = data.get("description") {
            $builder = $builder.description(optional_text(value));
        }
        if let Some(value) = data.get("readme") {
            $builder = $builder.readme(optional_text(value));
        }
        if let Some(value) = data.get("code") {
            $builder = $builder.code(optional_text(value));
        }
        if let Some(value) = data.get("source_type") {
            $builder = $builder.source_type(text(value));
        }
        if let Some(value) = data.get("flow_type") {
            $builder = $builder.flow_type(text(value));
        }
        if let Some(value) = data.get("nodal_graph") {
            $builder = $builder.nodal_graph(json(value));
        }
        if let Some(value) = data.get("library_external_id") {
            $builder = $builder.library_external_id(optional_i64(value));
        }
        if let Some(value) = data.get("library_external_key") {
            $builder = $builder.library_external_key(optional_text(value));
        }
        if let Some(value) = data.get("library_namespace") {
            $builder = $builder.library_namespace(optional_text(value));
        }
        if let Some(value) = data.get("library_reference") {
            $builder = $builder.library_reference(optional_text(value));
        }
        if let Some(value) = data.get("library_source_path") {
            $builder = $builder.library_source_path(optional_text(value));
        }
        if let Some(value) = data.get("library_source_sha") {
            $builder = $builder.library_source_sha(optional_text(value));
        }
        if let Some(value) = data.get("library_source_url") {
            $builder = $builder.library_source_url(optional_text(value));
        }
        if let Some(value) = data.get("library_imported_at") {
            $builder = $builder.library_imported_at(timestamp(value));
        }
        if let Some(value) = data.get("manual_input") {
            $builder = $builder.manual_input(json(value));
        }
        if let Some(value) = data.get("default_inputs") {
            $builder = $builder.default_inputs(json(value));
        }
        if let Some(value) = data.get("blueprint_input_definitions") {
            $builder = $builder.blueprint_input_definitions(json(value));
        }
        if let Some(value) = data.get("workspace_id") {
            $builder = $builder.workspace_id(text(value));
        }
        if let Some(value) = data.get("folder_id") {
            $builder = $builder.folder_id(optional_text(value));
        }
        if let Some(value) = data.get("workspace_folder_id") {
            $builder = $builder.workspace_folder_id(optional_text(value));
        }
        if let Some(value) = data.get("team_id") {
            $builder = $builder.team_id(optional_text(value));
        }
        if let Some(value) = data.get("owner_id") {
            $builder = $builder.owner_id(text(value));
        }
        if let Some(value) = data.get("is_published") {
            $builder = $builder.is_published(flag(value));
        }
        if let Some(value) = data.get("published_version_id") {
            $builder = $builder.published_version_id(optional_i64(value));
        }
        if let Some(value) = data.get("available_in_mcp") {
            $builder = $builder.available_in_mcp(flag(value));
        }
        if let Some(value) = data.get("queue_index") {
            $builder = $builder.queue_index(optional_i32(value));
        }
        if let Some(value) = data.get("proxy_mode") {
            $builder = $builder.proxy_mode(text(value));
        }
        if let Some(value) = data.get("workspace_proxy_id") {
            $builder = $builder.workspace_proxy_id(optional_i64(value));
        }
        if let Some(value) = data.get("proxy_filter_rules") {
            $builder = $builder.proxy_filter_rules(json(value));
        }
        if let Some(value) = data.get("visibility") {
            $builder = $builder.visibility(text(value));
        }
        if let Some(value) = data.get("timeout_seconds") {
            $builder = $builder.timeout_seconds(integer(value) as i32);
        }
        if let Some(value) = data.get("operator_seconds") {
            $builder = $builder.operator_seconds(integer(value) as i32);
        }
        if let Some(value) = data.get("max_retries") {
            $builder = $builder.max_retries(integer(value) as i16);
        }
        if let Some(value) = data.get("include_raw_output") {
            $builder = $builder.include_raw_output(flag(value));
        }
        if let Some(value) = data.get("include_input_in_output") {
            $builder = $builder.include_input_in_output(flag(value));
        }
        if let Some(value) = data.get("include_context_in_output") {
            $builder = $builder.include_context_in_output(flag(value));
        }
        if let Some(value) = data.get("always_success_response") {
            $builder = $builder.always_success_response(flag(value));
        }
        if let Some(value) = data.get("export_artifacts_screenshots") {
            $builder = $builder.export_artifacts_screenshots(flag(value));
        }
        if let Some(value) = data.get("export_artifacts_downloads") {
            $builder = $builder.export_artifacts_downloads(flag(value));
        }
        if let Some(value) = data.get("export_artifacts_recording") {
            $builder = $builder.export_artifacts_recording(flag(value));
        }
        if let Some(value) = data.get("runs_retention_limit") {
            $builder = $builder.runs_retention_limit(optional_i32(value));
        }
        if let Some(value) = data.get("viewport_width") {
            $builder = $builder.viewport_width(optional_i16(value));
        }
        if let Some(value) = data.get("viewport_height") {
            $builder = $builder.viewport_height(optional_i16(value));
        }
        if let Some(value) = data.get("keyboard_speed") {
            $builder = $builder.keyboard_speed(optional_i16(value));
        }
        if let Some(value) = data.get("user_agent") {
            $builder = $builder.user_agent(optional_text(value));
        }
        if let Some(value) = data.get("language") {
            $builder = $builder.language(optional_text(value));
        }
        if let Some(value) = data.get("disable_web_security") {
            $builder = $builder.disable_web_security(optional_flag(value));
        }
        if let Some(value) = data.get("click_markers_enabled") {
            $builder = $builder.click_markers_enabled(optional_flag(value));
        }
        if let Some(value) = data.get("finally_enabled") {
            $builder = $builder.finally_enabled(flag(value));
        }
        if let Some(value) = data.get("last_run_result") {
            $builder = $builder.last_run_result(json(value));
        }
        if let Some(value) = data.get("last_run_at") {
            $builder = $builder.last_run_at(timestamp(value));
        }
        if let Some(value) = data.get("icon_type") {
            $builder = $builder.icon_type(text(value));
        }
        if let Some(value) = data.get("icon_value") {
            $builder = $builder.icon_value(optional_text(value));
        }
        if let Some(value) = data.get("icon_color") {
            $builder = $builder.icon_color(optional_text(value));
        }
        if let Some(value) = data.get("cover_color") {
            $builder = $builder.cover_color(optional_text(value));
        }
        if let Some(value) = data.get("icon_upload_path") {
            $builder = $builder.icon_upload_path(optional_text(value));
        }
        if let Some(value) = data.get("content_updated_at") {
            $builder = $builder.content_updated_at(timestamp(value));
        }
    }};
}

const CONTENT_COLUMNS: [&str; 3] = ["code", "nodal_graph", "flow_type"];

/// Inserts a flow from its fillable attributes. Unknown keys are ignored.
pub async fn create(data: &Map<String, Value>) -> laravel::Result<Flow> {
    let mut builder = Flow::create().id(ids::generate(Flow::ID_PREFIX));
    fill_flow!(builder, data);
    if data.get("content_updated_at").is_none_or(Value::is_null) {
        builder = builder.content_updated_at(laravel::now());
    }
    let mut flow = builder.await?;
    let is_published = data.get("is_published").map(flag).unwrap_or(true);
    publish_initial_version(&mut flow, is_published).await?;

    Ok(flow)
}

/// Gives a newly inserted published flow its first version.
pub async fn publish_initial_version(flow: &mut Flow, is_published: bool) -> laravel::Result<()> {
    if is_published && flow.published_version_id.is_none() && flow.source_type != "repository" {
        let version = create!(FlowVersion {
            flow_id: &flow.id,
            version: 1,
            code: flow.code.clone(),
            nodal_graph: if flow.flow_type == "nodal" {
                flow.nodal_graph.clone()
            } else {
                None
            },
            flow_type: &flow.flow_type,
            published_by: flow.owner_id.clone(),
            published_at: laravel::now(),
        })
        .await?;
        Flow::query()
            .filter(Flow::id.eq(&flow.id))
            .update_values(db::values! { published_version_id: version.id })
            .await?;
        flow.published_version_id = Some(version.id);
    }

    Ok(())
}

/// Updates a flow from fillable attributes, refreshing `content_updated_at` when its content changes.
pub async fn update(flow: &mut Flow, data: &Map<String, Value>) -> laravel::Result<()> {
    let content_changed = CONTENT_COLUMNS.iter().any(|column| {
        data.get(*column).is_some_and(|value| match *column {
            "code" => optional_text(value) != flow.code,
            "nodal_graph" => json(value) != flow.nodal_graph,
            _ => text(value) != flow.flow_type,
        })
    });

    let mut builder = flow.update();
    fill_flow!(builder, data);
    if content_changed && !data.contains_key("content_updated_at") {
        builder = builder.content_updated_at(laravel::now());
    }
    builder.await?;

    Ok(())
}

/// Deletes a flow without active runs, then removes its run artifacts and uploads once the
/// outermost transaction commits.
pub async fn delete(flow: Flow) -> laravel::Result<()> {
    db::transaction(async |_| {
        Flow::query()
            .filter(Flow::id.eq(&flow.id))
            .lock_for_update()
            .first()
            .await?
            .ok_or_else(|| laravel::abort(404))?;
        if has_active_runs(std::slice::from_ref(&flow.id)).await? {
            return Err(InvalidInput::new()
                .with(
                    "flow",
                    "A flow with an active or cancellation-requested run cannot be deleted.",
                )
                .into());
        }

        let deletion_ids = stage_artifact_deletions(&flow.id).await?;
        Flow::query().filter(Flow::id.eq(&flow.id)).delete().await?;

        let flow = flow.clone();
        db::after_commit(async move || {
            deletions::dispatch(deletion_ids).await;
            if let Err(error) = deletions::delete_flow(&flow).await {
                tracing::warn!(flow_id = %flow.id, %error, "failed to delete flow artifacts");
            }
            if let Err(error) = uploads::delete_directory(&split_id_path(&flow.id)).await {
                tracing::warn!(flow_id = %flow.id, %error, "failed to delete flow uploads");
            }

            Ok(())
        })
        .await
    })
    .await
}

pub async fn has_active_runs(flow_ids: &[String]) -> laravel::Result<bool> {
    if flow_ids.is_empty() {
        return Ok(false);
    }

    FlowRun::query()
        .filter(FlowRun::flow_id.is_in(flow_ids))
        .filter(
            col("status").is_in(["pending", "running"])
                | (col("cancellation_requested_at").is_not_null()
                    & col("status").is_not_in(["success", "error", "cancelled"])),
        )
        .exists()
        .await
}

pub fn split_id_path(id: &str) -> String {
    format!("flows/{}", storage_path::split(id))
}

pub fn icon_upload_dir(flow: &Flow) -> String {
    format!("{}/flow", split_id_path(&flow.id))
}

async fn stage_artifact_deletions(flow_id: &str) -> laravel::Result<Vec<i64>> {
    let run_ids: Vec<i64> = FlowRun::query()
        .filter(FlowRun::flow_id.eq(flow_id))
        .pluck(FlowRun::id)
        .await?;
    if run_ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut deletion_ids = Vec::new();
    for artifact in FlowRunArtifact::query()
        .filter(FlowRunArtifact::flow_run_id.is_in(&run_ids))
        .get()
        .await?
    {
        if !artifact.disk.is_empty() && !artifact.storage_path.is_empty() {
            deletion_ids.push(deletions::stage(&artifact.disk, &artifact.storage_path).await?);
        }
    }

    Ok(deletion_ids)
}

pub fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        Value::Bool(true) => "1".to_owned(),
        Value::Bool(false) => String::new(),
        other => other.to_string(),
    }
}

pub fn optional_text(value: &Value) -> Option<String> {
    (!value.is_null()).then(|| text(value))
}

pub fn flag(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(text) => !text.is_empty() && text != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(_) => true,
    }
}

fn optional_flag(value: &Value) -> Option<bool> {
    (!value.is_null()).then(|| flag(value))
}

fn integer(value: &Value) -> i64 {
    match value {
        Value::Number(number) => number
            .as_i64()
            .unwrap_or_else(|| number.as_f64().unwrap_or_default() as i64),
        Value::String(text) => text.trim().parse().unwrap_or_default(),
        Value::Bool(value) => i64::from(*value),
        _ => 0,
    }
}

fn optional_i64(value: &Value) -> Option<i64> {
    (!value.is_null()).then(|| integer(value))
}

fn optional_i32(value: &Value) -> Option<i32> {
    optional_i64(value).map(|value| value as i32)
}

fn optional_i16(value: &Value) -> Option<i16> {
    optional_i64(value).map(|value| value as i16)
}

fn json(value: &Value) -> Option<Value> {
    (!value.is_null()).then(|| value.clone())
}

pub fn timestamp(value: &Value) -> Option<Timestamp> {
    datetime::parse(value.as_str()?)
}
