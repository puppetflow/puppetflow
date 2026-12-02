use fancy_regex::Regex;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{Flow, User};
use crate::proprietary::policies::FlowPolicy;
use crate::services::flow::nodal_parameter_matcher::{FixedParameter, has_fixed_node_parameter};
use crate::services::flow::serialization::icon_url;

/// The flows of the workspace, visible to `actor`, that notify one of the channels.
pub(crate) async fn find_flows_using_channels(
    channel_ids: &[String],
    workspace_id: &str,
    actor: &User,
) -> laravel::Result<Vec<Value>> {
    let flows = Flow::query()
        .filter(Flow::workspace_id.eq(workspace_id))
        .filter(Flow::code.is_not_null() | Flow::nodal_graph.expr().is_not_null())
        .get()
        .await?;

    let mut patterns = Vec::new();
    for id in channel_ids {
        patterns.extend(channel_id_patterns(id)?);
    }

    let mut results: Vec<Value> = Vec::new();
    for flow in &flows {
        if !actor.can(FlowPolicy::view, flow).await? {
            continue;
        }

        let graph = match flow.nodal_graph.as_ref() {
            Some(graph @ (Value::Object(_) | Value::Array(_))) => Some(graph),
            _ => None,
        };
        let encoded_graph = match graph {
            Some(graph) => serde_json::to_string(graph)?,
            None => String::new(),
        };
        let has_visual_usage = graph.is_some()
            && channel_ids.iter().any(|id| {
                has_fixed_node_parameter(
                    graph,
                    &[
                        FixedParameter {
                            node: "$notify",
                            parameter: "channelId",
                            value: id,
                        },
                        FixedParameter {
                            node: "$waitHumanValidation",
                            parameter: "channelId",
                            value: id,
                        },
                    ],
                )
            });
        let code = flow.code.as_deref().unwrap_or_default();
        let matches = |pattern: &Regex, text: &str| pattern.is_match(text).unwrap_or(false);

        let used = patterns.iter().any(|pattern| {
            has_visual_usage
                || matches(pattern, code)
                || (!encoded_graph.is_empty() && matches(pattern, &encoded_graph))
        });
        if used && !results.iter().any(|result| result["flow_id"] == flow.id.as_str()) {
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

fn channel_id_patterns(id: &str) -> laravel::Result<[Regex; 3]> {
    let id = fancy_regex::escape(id);

    Ok([
        Regex::new(&format!(r#"\$notify\s*\(\s*(["']){id}\1"#))?,
        Regex::new(&format!(r#"\$waitHumanValidation\s*\([^\n]*?,\s*(["']){id}\1"#))?,
        Regex::new(&format!(r"\$\{{channels\.{id}(?=[}}.])"))?,
    ])
}
