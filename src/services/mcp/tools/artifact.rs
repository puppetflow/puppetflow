use serde_json::{Value, json};

use super::{McpToolCall, McpToolContext, McpToolOutput, McpTools, arguments, invalid, resolver};
use crate::models::{Flow, FlowRun};
use crate::policies::Ability;
use crate::proprietary::services::feature_flags;
use crate::services::runs::search;
use crate::services::storage::paths::RunPaths;
use crate::services::storage::queries;
use crate::support::coerce;

const TYPES: [&str; 2] = ["screenshots", "downloads"];
const DOWNLOAD_AUTHORIZATION: &str = "Use the same Bearer MCP token when downloading this URL.";

/// Registers the run artifact tools.
pub async fn register(tools: &mut McpTools) -> laravel::Result<()> {
    let base = json!({
        "flow_id": { "type": "string", "description": "Flow ID." },
        "run_id": { "type": "integer", "minimum": 1 },
    });

    tools.add(
        "list_artifacts",
        "List screenshots or downloads for an MCP-enabled flow run.",
        json!({
            "type": "object",
            "required": ["flow_id", "run_id", "type"],
            "properties": with_properties(&base, json!({ "type": { "type": "string", "enum": TYPES } })),
        }),
        list,
    );
    tools.add(
        "get_latest_screenshot",
        "Return the latest screenshot URL for a run or flow.",
        json!({ "type": "object", "required": ["flow_id"], "properties": base }),
        latest_screenshot,
    );
    tools.add(
        "download_artifact",
        "Return a secure URL for a specific run artifact.",
        json!({
            "type": "object",
            "required": ["flow_id", "run_id", "type", "filename"],
            "properties": with_properties(
                &base,
                json!({
                    "type": { "type": "string", "enum": TYPES },
                    "filename": { "type": "string" },
                }),
            ),
        }),
        download,
    );
    tools.add(
        "get_recording",
        "Return a secure recording URL for a run.",
        json!({ "type": "object", "required": ["flow_id", "run_id"], "properties": base }),
        recording,
    );
    tools.add(
        "get_recording_lastshot",
        "Return a secure URL for the last recording frame.",
        json!({ "type": "object", "required": ["flow_id", "run_id"], "properties": base }),
        recording_lastshot,
    );

    Ok(())
}

async fn list(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let (flow, run) = resolver::run(&call.arguments, &call.context, Ability::View).await?;
    let kind = artifact_type(call.arguments.get("type"))?;

    let mut output = McpToolOutput::new();
    output.insert(
        "artifacts".to_owned(),
        Value::Array(files(&flow, &run, kind, &call.context).await?),
    );

    Ok(output)
}

async fn latest_screenshot(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let arguments = &call.arguments;
    let context = &call.context;
    let identifier = arguments::string(arguments, "flow_id", "");
    let flow = resolver::flow(coerce::trim(&identifier), context, true).await?;
    let run = if arguments.get("run_id").is_some_and(|run_id| !run_id.is_null()) {
        Some(resolver::run(arguments, context, Ability::View).await?.1)
    } else {
        search::visible_runs(&context.user, Some(&context.workspace.id))
            .await?
            .filter(FlowRun::flow_id.eq(&flow.id))
            .first()
            .await?
    };
    let Some(run) = run else {
        return Err(invalid("run_id", "No runs found for this flow."));
    };

    let mut screenshots = files(&flow, &run, "screenshots", context).await?;
    screenshots.sort_by(|left, right| modified_at(right).cmp(modified_at(left)));

    let mut output = McpToolOutput::new();
    output.insert("run_id".to_owned(), json!(run.id));
    output.insert(
        "screenshot".to_owned(),
        screenshots.into_iter().next().unwrap_or(Value::Null),
    );

    Ok(output)
}

async fn download(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let arguments = &call.arguments;
    let (flow, run) = resolver::run(arguments, &call.context, Ability::View).await?;
    let kind = artifact_type(arguments.get("type"))?;
    let filename = arguments::string(arguments, "filename", "");
    let filename = coerce::trim(&filename);
    let artifact = files(&flow, &run, kind, &call.context)
        .await?
        .into_iter()
        .find(|file| file.get("name").and_then(Value::as_str) == Some(filename));
    let Some(artifact) = artifact else {
        return Err(invalid("filename", "Artifact not found."));
    };

    let mut output = McpToolOutput::new();
    output.insert("artifact".to_owned(), artifact);
    output.insert("authorization".to_owned(), json!(DOWNLOAD_AUTHORIZATION));

    Ok(output)
}

async fn recording(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    recording_url(call, false).await
}

async fn recording_lastshot(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    recording_url(call, true).await
}

async fn recording_url(call: McpToolCall, lastshot: bool) -> laravel::Result<McpToolOutput> {
    let context = &call.context;
    let (flow, run) = resolver::run(&call.arguments, context, Ability::View).await?;
    feature_flags::abort_if_disabled("recording_enabled").await?;
    let paths = RunPaths::new(&flow, run.id);
    let exists = if lastshot {
        queries::recording_lastshot_exists(&run, &paths).await?
    } else {
        queries::recording_exists(&run, &paths).await?
    };
    if !exists {
        return Err(invalid(
            "run_id",
            if lastshot {
                "Recording lastshot not found."
            } else {
                "Recording not found."
            },
        ));
    }

    let mut output = McpToolOutput::new();
    output.insert("run_id".to_owned(), json!(run.id));
    output.insert(
        "url".to_owned(),
        json!(laravel::url::to(&context.recording_path(&flow.id, run.id, lastshot))),
    );
    output.insert("authorization".to_owned(), json!(DOWNLOAD_AUTHORIZATION));

    Ok(output)
}

fn artifact_type(kind: Option<&Value>) -> laravel::Result<&'static str> {
    kind.and_then(Value::as_str)
        .and_then(|kind| TYPES.into_iter().find(|allowed| *allowed == kind))
        .ok_or_else(|| invalid("type", "Artifact type must be screenshots or downloads."))
}

/// The run's files of one type with their download URL on this endpoint; none while recording is off.
async fn files(flow: &Flow, run: &FlowRun, kind: &str, context: &McpToolContext) -> laravel::Result<Vec<Value>> {
    if !feature_flags::enabled("recording_enabled").await? {
        return Ok(Vec::new());
    }

    let files = queries::artifact_files(run, &RunPaths::new(flow, run.id), kind).await?;

    files
        .into_iter()
        .map(|file| {
            let url = laravel::url::to(&context.artifact_path(&flow.id, run.id, kind, &file.name));
            let mut file = serde_json::to_value(file)?;
            if let Value::Object(attributes) = &mut file {
                attributes.insert("url".to_owned(), json!(url));
            }
            Ok(file)
        })
        .collect()
}

fn modified_at(file: &Value) -> &str {
    file.get("modified_at").and_then(Value::as_str).unwrap_or_default()
}

fn with_properties(base: &Value, extra: Value) -> Value {
    let mut properties = base.as_object().cloned().unwrap_or_default();
    if let Value::Object(extra) = extra {
        properties.extend(extra);
    }

    Value::Object(properties)
}
