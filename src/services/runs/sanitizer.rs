use serde_json::{Map, Value};

use crate::models::{Flow, FlowRun};
use crate::services::storage::paths::RunPaths;
use crate::support::coerce;

/// The run result as stored: nodal previews removed, and `$context` / `$input` kept only when
/// the flow includes them.
pub fn clean_output(result: Value, flow: &Flow) -> Value {
    let mut result = strip_internal_fields(result);

    if let Value::Object(map) = &mut result {
        if !flow.include_context_in_output {
            map.shift_remove("$context");
        }
        if !flow.include_input_in_output {
            map.shift_remove("$input");
        }
    }

    result
}

pub fn extract_legend(result: &Value) -> Option<String> {
    let context = coerce::array_get(result, "$context").filter(|context| coerce::is_array(context))?;

    coerce::get_str(context, "legend")
        .filter(|legend| !legend.is_empty())
        .map(str::to_owned)
}

pub fn extract_meta(result: &Value) -> Option<Value> {
    let context = coerce::array_get(result, "$context").filter(|context| coerce::is_array(context))?;
    let meta = coerce::array_get(context, "meta").filter(|meta| coerce::is_array(meta))?;
    let meta = strip_internal_fields(meta.clone());

    (!coerce::is_empty_array(&meta)).then_some(meta)
}

pub fn extract_internal_meta(internal_output: Option<Value>) -> Option<Value> {
    let internal_output = internal_output.filter(|output| !coerce::is_empty_array(output))?;
    let internal_output = strip_internal_fields(internal_output);

    (!coerce::is_empty_array(&internal_output)).then_some(internal_output)
}

/// Reads and removes the action logs file the runtime left in the run directory.
pub async fn extract_action_logs(run: &FlowRun, create_path: bool) -> laravel::Result<Option<Value>> {
    let directory = RunPaths::of(run).await?.absolute_run_path(create_path).await?;
    let path = directory.join("tmp").join("_run-action-logs.json");
    let Ok(json) = tokio::fs::read_to_string(&path).await else {
        return Ok(None);
    };
    let _ = tokio::fs::remove_file(&path).await;

    Ok(serde_json::from_str::<Value>(&json)
        .ok()
        .filter(|decoded| coerce::is_array(decoded) && !coerce::is_empty_array(decoded)))
}

pub fn strip_internal_fields(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(key, _)| key != "__nodal_preview")
                .map(|(key, item)| (key, strip_internal_fields(item)))
                .collect::<Map<String, Value>>(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(strip_internal_fields).collect()),
        other => other,
    }
}
