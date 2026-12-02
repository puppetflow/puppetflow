use fancy_regex::Regex;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::http::CurrentContext;
use crate::models::{AiModel, Flow, User};
use crate::proprietary::policies::{AiModelPolicy, FlowPolicy};
use crate::proprietary::services::feature_flags;
use crate::services::flow::nodal_parameter_matcher::{FixedParameter, has_fixed_node_parameter};
use crate::services::flow::serialization::icon_url;

use super::pages::ensure_workspace;

const HELPERS: [&str; 3] = ["aiChallenge", "aiMessage", "aiControl"];

pub async fn usages(
    CurrentContext { user, workspace, .. }: CurrentContext,
    ai_model: AiModel,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("ai_enabled").await?;
    ensure_workspace(&ai_model, &workspace.id)?;
    feature_flags::abort_if_stale(ai_model.stale)?;
    user.authorize(AiModelPolicy::update, &ai_model).await?;

    Ok(Json(Value::Array(
        find_flows_using_ai_model(&ai_model.id, &ai_model.workspace_id, &user).await?,
    )))
}

/// The flows of the workspace the actor may view that use the AI model, through a helper call, a
/// visual node or a default input.
pub(crate) async fn find_flows_using_ai_model(
    id: &str,
    workspace_id: &str,
    actor: &User,
) -> laravel::Result<Vec<Value>> {
    let flows = Flow::query()
        .filter(Flow::workspace_id.eq(workspace_id))
        .filter(
            Flow::code.is_not_null()
                | Flow::nodal_graph.expr().is_not_null()
                | Flow::default_inputs.expr().is_not_null(),
        )
        .get()
        .await?;
    let literals = literal_patterns(id)?;
    let visual_matches: Vec<FixedParameter<'_>> = ["$aiChallenge", "$aiMessage", "$aiControl"]
        .into_iter()
        .map(|node| FixedParameter {
            node,
            parameter: "aiModelId",
            value: id,
        })
        .collect();
    let expected_input = format!("${{aiModels.{id}}}");

    let mut results = Vec::new();
    for flow in &flows {
        if !actor.can(FlowPolicy::view, flow).await? {
            continue;
        }

        let input_keys = default_input_keys_with_value(flow.default_inputs.as_ref(), &expected_input);
        let input_patterns = input_usage_patterns(&input_keys)?;
        let code = flow.code.as_deref().unwrap_or_default();
        let graph = flow.nodal_graph.as_ref();
        let has_usage = matches_any(&literals, code)
            || graph.is_some_and(|graph| graph_contains(graph, &literals))
            || matches_any(&input_patterns, code)
            || (!input_patterns.is_empty() && graph.is_some_and(|graph| graph_contains(graph, &input_patterns)))
            || has_fixed_node_parameter(graph, &visual_matches);

        if has_usage {
            results.push(json!({
                "flow_id": flow.id,
                "flow_name": flow.name,
                "icon_type": flow.icon_type,
                "icon_value": flow.icon_value,
                "icon_color": flow.icon_color,
                "icon_url": icon_url(flow),
            }));
        }
    }

    Ok(results)
}

fn literal_patterns(id: &str) -> laravel::Result<Vec<Regex>> {
    let escaped = fancy_regex::escape(id);
    let mut patterns = HELPERS
        .iter()
        .map(|helper| Regex::new(&format!(r#"\${helper}\s*\(\s*(["']){escaped}\1"#)))
        .collect::<Result<Vec<_>, _>>()?;
    patterns.push(Regex::new(&fancy_regex::escape(&format!("${{aiModels.{id}}}")))?);

    Ok(patterns)
}

fn input_usage_patterns(input_keys: &[String]) -> laravel::Result<Vec<Regex>> {
    let mut patterns = Vec::new();
    for helper in HELPERS {
        for key in input_keys {
            let escaped = fancy_regex::escape(key);
            let access = format!(r#"(?:\$input\.{escaped}|\$input\[\s*["']{escaped}["']\s*\])"#);
            patterns.push(Regex::new(&format!(r"\${helper}\s*\(\s*{access}(?=\s*,)"))?);
        }
    }

    Ok(patterns)
}

fn matches_any(patterns: &[Regex], value: &str) -> bool {
    patterns.iter().any(|pattern| pattern.is_match(value).unwrap_or(false))
}

fn default_input_keys_with_value(inputs: Option<&Value>, expected: &str) -> Vec<String> {
    match inputs {
        Some(Value::Object(inputs)) => inputs
            .iter()
            .filter(|(key, value)| key.parse::<i64>().is_err() && value.as_str() == Some(expected))
            .map(|(key, _)| key.clone())
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether a string of the graph matches, skipping deactivated nodes.
fn graph_contains(graph: &Value, patterns: &[Regex]) -> bool {
    if let Some(nodes) = graph.get("nodes").filter(|nodes| nodes.is_array() || nodes.is_object()) {
        let nodes: Vec<&Value> = match nodes {
            Value::Array(nodes) => nodes.iter().collect(),
            Value::Object(nodes) => nodes.values().collect(),
            _ => Vec::new(),
        };

        return nodes.into_iter().any(|node| {
            (node.is_object() || node.is_array())
                && node.get("deactivated") != Some(&Value::Bool(true))
                && graph_contains(node, patterns)
        });
    }

    let values: Vec<&Value> = match graph {
        Value::Array(values) => values.iter().collect(),
        Value::Object(values) => values.values().collect(),
        _ => return false,
    };

    values.into_iter().any(|value| match value {
        Value::String(text) => matches_any(patterns, text),
        Value::Array(_) | Value::Object(_) => graph_contains(value, patterns),
        _ => false,
    })
}
