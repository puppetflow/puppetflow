use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::OnceLock;

use laravel::validation::{Field, InputValue, RuleError, ValidationRule};
use serde_json::Value;

use crate::support::coerce::{self, array_get, array_values, get, get_str, is_array, trim};

const MAX_NODES: usize = 2000;
const MAX_EDGES: usize = 5000;
const MAX_PAYLOAD_BYTES: usize = 5 * 1024 * 1024;

const RESERVED_IDENTIFIERS: &[&str] = &[
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "let",
    "new",
    "null",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

const RUNTIME_IDENTIFIERS: &[&str] = &[
    "$",
    "$page",
    "$input",
    "$nodes",
    "$run",
    "$runRoot",
    "$output",
    "$context",
    "$json",
    "$loop",
    "$capture",
    "$vars",
    "$totp",
    "$userOutput",
    "$renderExpression",
    "$keyboardSpeed",
    "$now",
    "$today",
    "$if",
    "$ifEmpty",
    "$max",
    "$min",
    "$sortDates",
    "$parseDates",
    "$currentDate",
    "$currentDateMinusOneMonth",
    "$currentDatePlusOneMonth",
    "$matchSequence",
    "$viewportWidth",
    "$viewportHeight",
];

const CATALOG_PATH: &str = "bootstrap/nodal-compiler/catalog.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodalGraphContext {
    Flow,
    Function,
}

/// Checks a nodal graph a flow or snippet saves: node types against the nodal catalog, function
/// scopes, connections, required parameters, and with `strict_structure` the graph's entry nodes
/// and reachability.
#[derive(Clone, Copy, Debug)]
pub struct ValidNodalGraph {
    pub context: NodalGraphContext,
    pub strict_structure: bool,
}

impl ValidNodalGraph {
    pub const fn flow() -> Self {
        Self {
            context: NodalGraphContext::Flow,
            strict_structure: false,
        }
    }

    pub const fn function() -> Self {
        Self {
            context: NodalGraphContext::Function,
            strict_structure: false,
        }
    }

    pub const fn strict(self) -> Self {
        Self {
            strict_structure: true,
            ..self
        }
    }
}

impl Default for ValidNodalGraph {
    fn default() -> Self {
        Self::flow()
    }
}

impl ValidationRule for ValidNodalGraph {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(value) = field.value.map(input_json) else {
            return Ok(());
        };

        validate_nodal_graph(&value, self.context, self.strict_structure, nodal_catalog_entries()?)
            .map_err(RuleError::invalid)
    }
}

/// Checks only a draft graph's shape and size, so unfinished graphs can be saved.
#[derive(Clone, Copy, Debug, Default)]
pub struct ValidDraftNodalGraph;

impl ValidationRule for ValidDraftNodalGraph {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(value) = field.value.map(input_json) else {
            return Ok(());
        };

        validate_draft_nodal_graph(&value).map_err(RuleError::invalid)
    }
}

pub fn validate_draft_nodal_graph(value: &Value) -> Result<(), String> {
    if !is_array(value) {
        return Ok(());
    }
    let (nodes, edges) = node_and_edge_lists(value)?;

    if nodes.len() > MAX_NODES || edges.len() > MAX_EDGES {
        return Err("The nodal graph is too large to save.".into());
    }
    if nodes.iter().any(|node| !is_array(node)) {
        return Err("Every nodal graph node must be an object.".into());
    }
    if edges.iter().any(|edge| !is_array(edge)) {
        return Err("Every nodal graph edge must be an object.".into());
    }
    if encoded_length(value) > MAX_PAYLOAD_BYTES {
        return Err("The nodal graph payload exceeds the maximum size.".into());
    }

    Ok(())
}

/// Validates a graph against the nodal catalog's entries, returning the first problem found.
pub fn validate_nodal_graph(
    value: &Value,
    context: NodalGraphContext,
    strict_structure: bool,
    catalog_entries: &[Value],
) -> Result<(), String> {
    if !is_array(value) {
        return Ok(());
    }
    let (nodes, edges) = node_and_edge_lists(value)?;

    if nodes.len() > MAX_NODES {
        return Err(format!("The nodal graph exceeds the maximum of {MAX_NODES} nodes."));
    }
    if edges.len() > MAX_EDGES {
        return Err(format!("The nodal graph exceeds the maximum of {MAX_EDGES} edges."));
    }

    let strict = strict_structure;
    let is_flow = context == NodalGraphContext::Flow;
    let catalog: HashMap<&str, &Value> = catalog_entries
        .iter()
        .map(|entry| (get_str(entry, "name").unwrap_or(""), entry))
        .collect();
    let empty = Value::Array(Vec::new());

    let mut node_order: Vec<&str> = Vec::new();
    let mut node_names: HashMap<&str, Option<&str>> = HashMap::new();
    let mut node_labels: HashMap<&str, String> = HashMap::new();
    let mut node_scopes: HashMap<&str, Option<&str>> = HashMap::new();
    let mut node_sticky: HashMap<&str, bool> = HashMap::new();
    let mut node_deactivated: HashMap<&str, bool> = HashMap::new();
    let mut run_roots = 0;
    let mut terminate_roots = 0;
    let mut function_roots = 0;
    let mut local_function_roots: HashMap<&str, &str> = HashMap::new();
    let mut local_function_calls: Vec<(&str, &str)> = Vec::new();
    let mut local_function_names: HashSet<String> = HashSet::new();
    let mut node_output_ports: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut required_flow_parameters: HashMap<&str, Vec<&Value>> = HashMap::new();

    for (index, node) in nodes.iter().copied().enumerate() {
        if !is_array(node) {
            return Err(format!("The nodal graph node at index {index} must be an object."));
        }

        let node_label = node_label(node, index);
        let name = node_name(node);
        let Some(id) = get_str(node, "id").filter(|id| !id.is_empty() && id.len() <= 255) else {
            return Err(format!("The nodal graph node at index {index} has an invalid ID."));
        };
        if node_labels.contains_key(id) {
            let existing = node_labels.get(id).map_or("another node", String::as_str);
            return Err(format!(
                "The {existing} and {node_label} nodes use the same internal identifier."
            ));
        }
        node_order.push(id);
        node_names.insert(id, name);
        node_labels.insert(id, node_label.clone());

        let deactivated = match array_get(node, "deactivated") {
            None => false,
            Some(Value::Bool(deactivated)) => *deactivated,
            Some(_) => return Err(format!("The {node_label} node has an invalid deactivated state.")),
        };
        node_deactivated.insert(id, deactivated);

        let declared_system = get(node, "system");
        let system = match declared_system {
            Some(system) => system.as_str(),
            None => match (context, id, name) {
                (NodalGraphContext::Flow, "__system_run", Some("RUN")) => Some("run"),
                (NodalGraphContext::Flow, "__system_terminate", Some("TERMINATE")) => Some("terminate"),
                (NodalGraphContext::Function, "__system_function", Some("FUNCTION")) => Some("function"),
                _ => None,
            },
        };
        let has_system = declared_system.is_some() || system.is_some();

        let scope_id = match get(node, "scopeId") {
            None => None,
            Some(Value::String(scope_id)) if !scope_id.is_empty() => Some(scope_id.as_str()),
            Some(_) => return Err(format!("The {node_label} node has an invalid function scope.")),
        };
        node_scopes.insert(id, scope_id);
        let local_function_scope = scope_id.filter(|_| system == Some("function"));
        let is_system = match context {
            NodalGraphContext::Function => system == Some("function"),
            NodalGraphContext::Flow => matches!(system, Some("run" | "terminate")) || local_function_scope.is_some(),
        };
        if has_system && !is_system {
            return Err(format!(
                "The {node_label} node is not a valid system node for this graph."
            ));
        }

        if strict && is_flow && system == Some("run") {
            if id != "__system_run" || name != Some("RUN") {
                return Err("The flow must use the canonical RUN entry node.".into());
            }
            run_roots += 1;
        }
        if strict && is_flow && system == Some("terminate") {
            if id != "__system_terminate" || name != Some("TERMINATE") {
                return Err("The flow must use the canonical TERMINATE entry node.".into());
            }
            terminate_roots += 1;
        }

        if system == Some("function") {
            if name != Some("FUNCTION") {
                return Err("Function entry nodes must use the FUNCTION name.".into());
            }

            if let Some(scope_id) = local_function_scope {
                if id != scope_id || local_function_roots.contains_key(scope_id) {
                    return Err("Each private function must have its own valid scope.".into());
                }
                local_function_roots.insert(scope_id, id);

                let values = get(node, "values").unwrap_or(&empty);
                let function_name = parameter_value(values, "name");
                if !is_identifier(&function_name) || RESERVED_IDENTIFIERS.contains(&function_name.as_str()) {
                    return Err(format!(
                        "The {node_label} private function must use a valid JavaScript identifier."
                    ));
                }
                if catalog.contains_key(function_name.as_str())
                    || ["Function", "FUNCTION", "RUN", "TERMINATE"].contains(&function_name.as_str())
                {
                    return Err(format!("The private function name {function_name} is reserved."));
                }
                if !local_function_names.insert(function_name.clone()) {
                    return Err(format!("The private function name {function_name} is already used."));
                }

                let arguments = function_arguments(values);
                let unique: HashSet<&String> = arguments.iter().collect();
                if unique.len() != arguments.len() {
                    return Err(format!(
                        "The private function {function_name} contains duplicate arguments."
                    ));
                }
                let invalid_argument = arguments.iter().any(|argument| {
                    !is_identifier(argument)
                        || RESERVED_IDENTIFIERS.contains(&argument.as_str())
                        || RUNTIME_IDENTIFIERS.contains(&argument.as_str())
                        || argument.starts_with("__pf")
                        || argument.starts_with("nodeResult")
                });
                if invalid_argument {
                    return Err(format!(
                        "The private function {function_name} contains an invalid argument."
                    ));
                }
            } else {
                if id != "__system_function" {
                    return Err("The function graph must use the canonical FUNCTION entry node.".into());
                }
                function_roots += 1;
            }
        }

        let required_system = match name {
            Some("RUN") => Some("run"),
            Some("TERMINATE") => Some("terminate"),
            Some("FUNCTION") => Some("function"),
            _ => None,
        };
        if let Some(required_system) = required_system
            && system != Some(required_system)
        {
            return Err(format!(
                "The {node_label} node must use the {required_system} system type."
            ));
        }

        let is_sticky = get_str(node, "kind") == Some("stickyNote") || name == Some("__sticky_note");
        node_sticky.insert(id, is_sticky);
        let is_snippet = name.is_some_and(is_snippet_name);
        let local_call = get_str(node, "localFunctionId").filter(|function_id| !function_id.is_empty());
        if let Some(function_id) = local_call {
            local_function_calls.push((id, function_id));
        }
        let Some(name) = name else {
            return Err(format!("The {node_label} node has an unknown type."));
        };
        if !is_system && !is_sticky && !is_snippet && local_call.is_none() && !catalog.contains_key(name) {
            return Err(format!("The {node_label} node has an unknown type."));
        }
        if deactivated && (is_system || is_sticky) {
            return Err(format!("The {node_label} node cannot be deactivated."));
        }

        let numeric = |key: &str| get(node, key).is_some_and(coerce::is_numeric);
        if !numeric("x") || !numeric("y") {
            return Err(format!("The {node_label} node must have numeric coordinates."));
        }

        let values = get(node, "values").unwrap_or(&empty);
        if !is_array(values) {
            return Err(format!("The {node_label} node values must be an object."));
        }

        let catalog_entry = catalog.get(name).copied().filter(|entry| is_array(entry));
        let parameters = catalog_entry
            .and_then(|entry| get(entry, "parameters"))
            .map(coerce::array_entries)
            .unwrap_or_default();
        if let Some(entry) = catalog_entry {
            let outputs = get(entry, "ports")
                .filter(|ports| is_array(ports))
                .and_then(|ports| get(ports, "output"))
                .and_then(array_values)
                .map(|outputs| outputs.into_iter().filter_map(Value::as_str).collect())
                .unwrap_or_else(|| vec!["output"]);
            node_output_ports.insert(id, outputs);
            required_flow_parameters.insert(
                id,
                get(entry, "flowParameters")
                    .and_then(array_values)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|definition| is_array(definition) && flag(definition, "required", false))
                    .collect(),
            );
            if name == "$mcpClientTool" {
                node_output_ports.insert(id, vec!["ai_tool"]);
            }
        } else if !is_sticky {
            node_output_ports.insert(id, vec!["output"]);
        }

        if deactivated {
            continue;
        }

        for (parameter, definition) in &parameters {
            let missing = || match array_get(values, parameter) {
                None => true,
                Some(value) => strict && !is_non_empty_parameter_leaf(value),
            };
            if is_array(definition)
                && flag(definition, "required", false)
                && (strict || flag(definition, "validationRequired", true))
                && get_str(definition, "valueType") != Some("flow")
                && missing()
            {
                let parameter_label = get_str(definition, "label").unwrap_or(parameter);
                return Err(format!("{parameter_label} is required for the {node_label} node."));
            }
        }

        let Some(entry) = catalog_entry.filter(|_| strict) else {
            continue;
        };

        let parameter_fields = get(entry, "parameterFields").and_then(array_values).unwrap_or_default();
        for field in parameter_fields {
            if !is_array(field) {
                continue;
            }
            let path = string_path(get(field, "path"));
            if path.len() < 2
                || !flag(field, "required", false)
                || get_str(field, "valueType") == Some("flow")
                || !has_legacy_flow_parameter_value(values, &path[..path.len() - 1])
                || has_legacy_flow_parameter_value(values, &path)
            {
                continue;
            }

            return Err(format!("{} is required for the {node_label} node.", path.join(".")));
        }

        let parameter_one_of = get(entry, "parameterOneOf").and_then(array_values).unwrap_or_default();
        for group in parameter_one_of {
            if !is_array(group) {
                continue;
            }
            let paths: Vec<Vec<&str>> = array_values(group)
                .unwrap_or_default()
                .into_iter()
                .map(|path| string_path(Some(path)))
                .filter(|path| !path.is_empty())
                .collect();
            let Some(first) = paths.first() else {
                continue;
            };
            if has_uninspectable_object_expression(values, &first[..first.len() - 1]) {
                continue;
            }

            let provided = paths
                .iter()
                .filter(|path| has_legacy_flow_parameter_value(values, path))
                .count();
            if provided != 1 {
                let choices: Vec<String> = paths.iter().map(|path| path.join(".")).collect();
                return Err(format!(
                    "Exactly one of {} is required for the {node_label} node.",
                    choices.join(" or ")
                ));
            }
        }
    }

    let label_of =
        |node_id: &str, fallback: &str| node_labels.get(node_id).cloned().unwrap_or_else(|| fallback.to_owned());

    if context == NodalGraphContext::Function && function_roots != 1 {
        return Err("The function graph must contain exactly one FUNCTION entry node.".into());
    }
    if strict && is_flow && (run_roots != 1 || terminate_roots != 1) {
        return Err(
            "The flow graph must contain exactly one canonical RUN node and one canonical TERMINATE node.".into(),
        );
    }
    for node_id in &node_order {
        if let Some(Some(scope_id)) = node_scopes.get(node_id)
            && !local_function_roots.contains_key(scope_id)
        {
            return Err(format!(
                "The {} node belongs to an unknown function scope.",
                label_of(node_id, "Unknown")
            ));
        }
    }
    for (node_id, function_id) in &local_function_calls {
        if !local_function_roots.contains_key(function_id) {
            return Err(format!(
                "The {} node references an unknown private function.",
                label_of(node_id, "Unknown function call")
            ));
        }
    }

    let mut edge_ids: HashSet<&str> = HashSet::new();
    let mut connected_output_ports: HashMap<&str, HashSet<&str>> = HashMap::new();
    let mut adjacency: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut auxiliary_targets: HashMap<&str, Vec<&str>> = HashMap::new();

    for (index, edge) in edges.iter().copied().enumerate() {
        if !is_array(edge) {
            return Err(format!("The nodal graph edge at index {index} must be an object."));
        }

        let Some(id) = get_str(edge, "id").filter(|id| !id.is_empty() && !edge_ids.contains(id)) else {
            return Err(format!(
                "The nodal graph edge at index {index} has an invalid or duplicate ID."
            ));
        };
        edge_ids.insert(id);

        let known = |key: &str| get_str(edge, key).filter(|node_id| node_labels.contains_key(node_id));
        let (Some(source), Some(target)) = (known("sourceNodeId"), known("targetNodeId")) else {
            return Err("A nodal graph connection references an unknown node.".into());
        };
        let source_label = &node_labels[source];
        let target_label = &node_labels[target];

        if node_scopes.get(source) != node_scopes.get(target) {
            return Err(format!(
                "The connection from {source_label} to {target_label} cannot cross function scopes."
            ));
        }
        for port_key in ["sourcePort", "targetPort"] {
            if let Some(port) = get(edge, port_key)
                && !port.as_str().is_some_and(is_port)
            {
                return Err(format!(
                    "The connection from {source_label} to {target_label} has an invalid port."
                ));
            }
        }

        let source_port = get_str(edge, "sourcePort").unwrap_or("output");
        let target_port = get_str(edge, "targetPort").unwrap_or("input");
        let connection_type = match get(edge, "connectionType") {
            Some(connection_type) => connection_type.as_str(),
            None if source_port == "ai_tool" || target_port == "ai_tool" => Some("ai_tool"),
            None => Some("flow"),
        };
        if !matches!(connection_type, Some("flow" | "ai_tool")) {
            return Err(format!(
                "The connection from {source_label} to {target_label} has an invalid type."
            ));
        }

        if connection_type == Some("ai_tool") {
            let source_name = node_names.get(source).copied().flatten();
            let target_name = node_names.get(target).copied().flatten();
            if source_port != "ai_tool"
                || target_port != "ai_tool"
                || source_name != Some("$mcpClientTool")
                || !matches!(target_name, Some("$aiMessage" | "$aiControl"))
            {
                return Err(format!(
                    "The tool connection from {source_label} to {target_label} is incompatible."
                ));
            }
            auxiliary_targets.entry(source).or_default().push(target);
            connected_output_ports.entry(source).or_default().insert(source_port);

            continue;
        }

        if (strict || source_port.starts_with("flow-"))
            && let Some(ports) = node_output_ports.get(source)
            && !ports.contains(&source_port)
        {
            return Err(format!(
                "The connection from {source_label} to {target_label} uses an unknown output port."
            ));
        }
        if strict
            && connected_output_ports
                .get(source)
                .is_some_and(|ports| ports.contains(source_port))
        {
            return Err(format!(
                "The {source_label} node has more than one connection on the {source_port} output."
            ));
        }
        connected_output_ports.entry(source).or_default().insert(source_port);
        adjacency.entry(source).or_default().push(target);
    }

    for node in nodes.iter().copied() {
        let Some(node_id) = get_str(node, "id") else {
            continue;
        };
        if node_deactivated.get(node_id).copied().unwrap_or(false) {
            continue;
        }
        let node_values = get(node, "values").filter(|values| is_array(values)).unwrap_or(&empty);

        for definition in required_flow_parameters.get(node_id).into_iter().flatten() {
            if let Some(port_id) = get_str(definition, "portId")
                && connected_output_ports
                    .get(node_id)
                    .is_some_and(|ports| ports.contains(port_id))
            {
                continue;
            }
            if has_legacy_flow_parameter_value(node_values, &string_path(get(definition, "path"))) {
                continue;
            }

            let label = get_str(definition, "label").unwrap_or("flow");
            return Err(format!(
                "The {} node must connect {label}.",
                label_of(node_id, "Unknown")
            ));
        }
    }

    if strict {
        let roots = match context {
            NodalGraphContext::Function => vec!["__system_function"],
            NodalGraphContext::Flow => vec!["__system_run", "__system_terminate"],
        };
        let mut reachable_by_scope: HashMap<&str, HashSet<&str>> =
            HashMap::from([("", reachable_node_ids(&adjacency, roots))]);
        for (&scope_id, &root_id) in &local_function_roots {
            reachable_by_scope.insert(scope_id, reachable_node_ids(&adjacency, vec![root_id]));
        }

        for &node_id in &node_order {
            if node_sticky.get(node_id).copied().unwrap_or(false) {
                continue;
            }
            let scope = node_scopes.get(node_id).copied().flatten().unwrap_or("");
            let reachable = reachable_by_scope.get(scope);
            let is_reachable = |target: &str| reachable.is_some_and(|reachable| reachable.contains(target));

            if node_names.get(node_id).copied().flatten() == Some("$mcpClientTool")
                && auxiliary_targets
                    .get(node_id)
                    .is_some_and(|targets| targets.iter().any(|target| is_reachable(target)))
            {
                continue;
            }
            if !is_reachable(node_id) {
                return Err(format!(
                    "The {} node is not connected to its graph entry.",
                    node_labels[node_id]
                ));
            }
        }
    }

    if encoded_length(value) > MAX_PAYLOAD_BYTES {
        return Err("The nodal graph payload is too large.".into());
    }

    Ok(())
}

fn node_and_edge_lists(value: &Value) -> Result<(Vec<&Value>, Vec<&Value>), String> {
    let empty = &[] as &[Value];
    let list = |key: &str| match get(value, key) {
        None => Some(empty.iter().collect()),
        Some(list) if coerce::is_list(list) => array_values(list),
        Some(_) => None,
    };

    let nodes = list("nodes").ok_or("The nodal graph nodes must be a list.")?;
    let edges = list("edges").ok_or("The nodal graph edges must be a list.")?;

    Ok((nodes, edges))
}

fn node_name(node: &Value) -> Option<&str> {
    match get(node, "entry") {
        Some(entry) if is_array(entry) => get_str(entry, "name"),
        _ => get_str(node, "name"),
    }
}

fn node_label(node: &Value, index: usize) -> String {
    if let Some(label) = get_str(node, "label")
        && !trim(label).is_empty()
    {
        return sanitize_node_label(label);
    }

    match get_str(node, "system") {
        Some("run") => return "Run".into(),
        Some("terminate") => return "Finally".into(),
        Some("function") => {
            let values = get(node, "values").filter(|values| is_array(values));
            let function_name = values.map(|values| parameter_value(values, "name")).unwrap_or_default();

            return if function_name.is_empty() {
                "Function".into()
            } else {
                sanitize_node_label(&function_name)
            };
        }
        _ => {}
    }
    if get_str(node, "kind") == Some("stickyNote") {
        return "Sticky note".into();
    }

    let name = match get(node, "entry") {
        Some(entry) if is_array(entry) => get(entry, "name"),
        _ => get(node, "name"),
    };
    if let Some(name) = name.and_then(Value::as_str)
        && !trim(name).is_empty()
    {
        let humanized = trim(name).trim_start_matches('$');

        return sanitize_node_label(&uppercase_first(&words(humanized)));
    }

    format!("Node {}", index + 1)
}

/// Splits camelCase words and turns runs of `_` and `-` into spaces.
fn words(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut split = String::with_capacity(name.len());
    let mut index = 0;
    while index < chars.len() {
        let current = chars[index];
        split.push(current);
        if (current.is_ascii_lowercase() || current.is_ascii_digit())
            && chars.get(index + 1).is_some_and(char::is_ascii_uppercase)
        {
            split.push(' ');
            split.push(chars[index + 1]);
            index += 1;
        }
        index += 1;
    }

    let mut words = String::with_capacity(split.len());
    let mut in_separator = false;
    for c in split.chars() {
        if c == '_' || c == '-' {
            if !in_separator {
                words.push(' ');
            }
            in_separator = true;
        } else {
            words.push(c);
            in_separator = false;
        }
    }

    words
}

fn uppercase_first(value: &str) -> String {
    let mut chars = value.chars();

    match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

fn sanitize_node_label(label: &str) -> String {
    let mut sanitized = String::with_capacity(label.len());
    let mut in_space = false;
    for c in trim(label).chars() {
        if c.is_control() && (c as u32) < 0x80 || c.is_whitespace() {
            if !in_space {
                sanitized.push(' ');
            }
            in_space = true;
        } else {
            sanitized.push(c);
            in_space = false;
        }
    }

    if sanitized.is_empty() {
        return "Unknown".into();
    }
    if sanitized.chars().count() > 80 {
        return sanitized.chars().take(77).collect::<String>() + "...";
    }

    sanitized
}

fn parameter_value(values: &Value, key: &str) -> String {
    let value = match get(values, key) {
        Some(value) if is_array(value) => get(value, "value"),
        value => value,
    };

    value.and_then(Value::as_str).map(trim).unwrap_or("").to_owned()
}

fn function_arguments(values: &Value) -> Vec<String> {
    if let Some(arguments) = get(values, "arguments").filter(|arguments| is_array(arguments))
        && get_str(arguments, "mode") == Some("object")
    {
        if get_str(arguments, "inputMode") == Some("form") {
            return get(arguments, "fields")
                .and_then(array_values)
                .unwrap_or_default()
                .into_iter()
                .map(|field| match get_str(field, "key") {
                    Some(key) if is_array(field) => trim(key),
                    _ => "",
                })
                .filter(|key| !key.is_empty() && *key != "0")
                .map(str::to_owned)
                .collect();
        }

        let decoded = serde_json::from_str::<Value>(get_str(arguments, "value").unwrap_or("{}"));
        return match decoded {
            Ok(decoded) if !coerce::is_list(&decoded) => decoded
                .as_object()
                .map(|object| object.keys().cloned().collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
    }

    parameter_value(values, "arguments")
        .split(',')
        .map(trim)
        .filter(|argument| !argument.is_empty() && *argument != "0")
        .map(str::to_owned)
        .collect()
}

/// Graphs saved before dedicated flow output ports existed configured flow parameters inline, such
/// as a login recipe stored as a function value. The compiler still honors those values, so they
/// satisfy the connection requirement; the editor's validation.ts mirrors this check.
fn has_legacy_flow_parameter_value(values: &Value, path: &[&str]) -> bool {
    let Some((key, segments)) = path.split_first() else {
        return false;
    };
    let Some(first) = array_get(values, key) else {
        return false;
    };

    let mut current = first.clone();
    for segment in segments {
        if !is_array(&current) {
            return false;
        }

        if get_str(&current, "mode") == Some("object") {
            let next = if get_str(&current, "inputMode") == Some("json") {
                if get_str(&current, "jsonMode") == Some("expression") {
                    return true;
                }
                serde_json::from_str::<Value>(get_str(&current, "value").unwrap_or(""))
                    .ok()
                    .filter(is_array)
                    .and_then(|decoded| get(&decoded, segment).cloned())
            } else {
                get(&current, "fields")
                    .and_then(array_values)
                    .unwrap_or_default()
                    .into_iter()
                    .find(|field| is_array(field) && get_str(field, "key") == Some(segment))
                    .and_then(|field| get(field, "value"))
                    .cloned()
            };
            current = next.unwrap_or(Value::Null);

            continue;
        }

        if get(&current, "mode").is_some() {
            // A scalar expression covers the whole object and can't be inspected, so assume it provides the value...
            return get_str(&current, "value").is_some_and(|value| !trim(value).is_empty());
        }

        let next = get(&current, segment).cloned().unwrap_or(Value::Null);
        current = next;
    }

    is_non_empty_parameter_leaf(&current)
}

fn has_uninspectable_object_expression(values: &Value, path: &[&str]) -> bool {
    let [key] = path else {
        return false;
    };
    let Some(value) = get(values, key).filter(|value| is_array(value)) else {
        return false;
    };
    let mode = get_str(value, "mode");

    (mode == Some("object")
        && get_str(value, "inputMode") == Some("json")
        && get_str(value, "jsonMode") == Some("expression"))
        || (mode != Some("object") && get_str(value, "value").is_some_and(|value| !trim(value).is_empty()))
}

fn is_non_empty_parameter_leaf(value: &Value) -> bool {
    match value {
        Value::Array(_) | Value::Object(_) => {
            if get(value, "mode").is_none() {
                return !coerce::is_empty_array(value);
            }

            if get_str(value, "mode") == Some("if-condition") {
                let Some(rules) = get(value, "rules").filter(|rules| is_array(rules)) else {
                    return false;
                };
                if coerce::is_empty_array(rules) {
                    return false;
                }

                return array_values(rules).unwrap_or_default().into_iter().all(|rule| {
                    get(rule, "left")
                        .filter(|left| is_array(rule) && is_array(left))
                        .and_then(|left| get_str(left, "value"))
                        .is_some_and(|left| !trim(left).is_empty())
                });
            }

            match get(value, "value") {
                Some(Value::String(inner)) => !trim(inner).is_empty(),
                inner => {
                    inner.is_some_and(|inner| !coerce::is_empty_array(inner))
                        || get(value, "fields").is_some_and(|fields| !coerce::is_empty_array(fields))
                }
            }
        }
        Value::String(text) => !trim(text).is_empty(),
        Value::Null => false,
        _ => true,
    }
}

fn reachable_node_ids<'a>(adjacency: &HashMap<&'a str, Vec<&'a str>>, roots: Vec<&'a str>) -> HashSet<&'a str> {
    let mut reachable = HashSet::new();
    let mut queue: VecDeque<&str> = roots.into();
    while let Some(node_id) = queue.pop_front() {
        if !reachable.insert(node_id) {
            continue;
        }
        queue.extend(adjacency.get(node_id).into_iter().flatten().copied());
    }

    reachable
}

/// The truthiness of `key`, or `default` when it's missing or `null`.
fn flag(value: &Value, key: &str, default: bool) -> bool {
    get(value, key).map_or(default, coerce::truthy)
}

fn string_path(path: Option<&Value>) -> Vec<&str> {
    path.filter(|path| is_array(path))
        .and_then(array_values)
        .unwrap_or_default()
        .into_iter()
        .filter_map(Value::as_str)
        .collect()
}

fn is_identifier(value: &str) -> bool {
    let value = value.strip_suffix('\n').unwrap_or(value);
    let mut chars = value.chars();

    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_' || first == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn is_snippet_name(name: &str) -> bool {
    name.strip_prefix("$$").is_some_and(is_identifier)
}

fn is_port(port: &str) -> bool {
    let port = port.strip_suffix('\n').unwrap_or(port);

    (1..=64).contains(&port.len())
        && port
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// The graph's size once encoded with escaped slashes and `\u` escapes for non-ASCII text, as stored.
fn encoded_length(value: &Value) -> usize {
    let encoded = serde_json::to_string(value).unwrap_or_default();

    encoded
        .chars()
        .map(|c| match c {
            '/' => 2,
            c if c.is_ascii() => 1,
            c if (c as u32) > 0xFFFF => 12,
            _ => 6,
        })
        .sum()
}

fn input_json(value: &InputValue) -> Value {
    match value {
        InputValue::Null | InputValue::File(_) => Value::Null,
        InputValue::Bool(flag) => Value::Bool(*flag),
        InputValue::Number(number) => Value::Number(number.clone()),
        InputValue::String(text) => Value::String(text.clone()),
        InputValue::Array(items) => Value::Array(items.iter().map(input_json).collect()),
        InputValue::Object(object) => Value::Object(
            object
                .iter()
                .map(|(key, item)| (key.clone(), input_json(item)))
                .collect(),
        ),
    }
}

/// The flow entries of the generated nodal catalog, loaded once.
pub fn nodal_catalog_entries() -> laravel::Result<&'static [Value]> {
    static ENTRIES: OnceLock<Vec<Value>> = OnceLock::new();

    if let Some(entries) = ENTRIES.get() {
        return Ok(entries);
    }

    let path = laravel::config().app.base_path.join(CATALOG_PATH);
    if !path.exists() {
        return Err(laravel::Error::msg(
            "The generated nodal catalog is missing. Run npm run build:nodal-compiler.",
        ));
    }
    let decoded: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    let flow = get(&decoded, "flow").and_then(array_values);
    let (Some(flow), true) = (flow, get(&decoded, "code").is_some_and(is_array)) else {
        return Err(laravel::Error::msg(
            "The generated nodal catalog has an invalid structure.",
        ));
    };
    let entries = flow.into_iter().cloned().collect();

    Ok(ENTRIES.get_or_init(|| entries))
}
