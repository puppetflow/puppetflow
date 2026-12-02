use serde_json::Value;

/// A node parameter holding a fixed resource ID.
pub struct FixedParameter<'a> {
    pub node: &'a str,
    pub parameter: &'a str,
    pub value: &'a str,
}

/// Whether an active node of `graph` sets one of `matches` to its fixed value.
pub fn has_fixed_node_parameter(graph: Option<&Value>, matches: &[FixedParameter<'_>]) -> bool {
    let Some(nodes) = graph.and_then(|graph| graph.get("nodes")).and_then(nodes_of) else {
        return false;
    };
    if matches.is_empty() {
        return false;
    }

    nodes.into_iter().any(|node| {
        if node.get("deactivated") == Some(&Value::Bool(true)) {
            return false;
        }
        let (Some(name), Some(values)) = (node.get("name"), node.get("values").and_then(Value::as_object)) else {
            return false;
        };

        matches.iter().any(|candidate| {
            name.as_str() == Some(candidate.node)
                && values
                    .get(candidate.parameter)
                    .is_some_and(|value| fixed_value_equals(value, candidate.value))
        })
    })
}

fn nodes_of(nodes: &Value) -> Option<Vec<&Value>> {
    match nodes {
        Value::Array(nodes) => Some(nodes.iter().collect()),
        Value::Object(nodes) => Some(nodes.values().collect()),
        _ => None,
    }
}

fn fixed_value_equals(value: &Value, expected: &str) -> bool {
    match value {
        Value::String(value) => value == expected,
        Value::Object(value) => {
            value.get("mode").and_then(Value::as_str) == Some("fixed")
                && value.get("value").and_then(Value::as_str) == Some(expected)
        }
        _ => false,
    }
}
