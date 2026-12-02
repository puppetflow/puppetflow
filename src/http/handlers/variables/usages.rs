use fancy_regex::Regex;
use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::http::CurrentContext;
use crate::models::{Flow, FlowTrigger, FlowUserInput, User, UserVariable};
use crate::proprietary::policies::{FlowPolicy, UserVariablePolicy};
use crate::proprietary::services::feature_flags;
use crate::services::flow::serialization::icon_url;

pub async fn usages(
    CurrentContext { user, .. }: CurrentContext,
    variable: UserVariable,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_stale(variable.stale)?;
    user.authorize(UserVariablePolicy::update, &variable).await?;

    Ok(Json(Value::Array(find_usages(&variable, &user).await?)))
}

async fn find_usages(variable: &UserVariable, actor: &User) -> laravel::Result<Vec<Value>> {
    let id = variable.id.as_str();
    let workspace_id = variable.workspace_id.as_str();
    let pattern = format!("${{vars.{id}");
    let escaped = fancy_regex::escape(id);
    let code_patterns = [
        Regex::new(&format!(r#"\$vars\s*\(\s*(["']){escaped}(?=\1|\.)"#))?,
        Regex::new(&format!(r#"\$totp\s*\(\s*(["']){escaped}(?=\1)"#))?,
    ];
    let matches_code = |code: &str| {
        code_patterns
            .iter()
            .any(|pattern| pattern.is_match(code).unwrap_or(false))
    };

    let mut flows = FlowUsages::default();
    let candidates = Flow::query()
        .filter(Flow::workspace_id.eq(workspace_id))
        .filter(
            Flow::default_inputs.expr().is_not_null()
                | Flow::code.is_not_null()
                | Flow::nodal_graph.expr().is_not_null(),
        )
        .get()
        .await?;
    for flow in &candidates {
        if !actor.can(FlowPolicy::view, flow).await? {
            continue;
        }

        let inputs = serde_json::to_string(&flow.default_inputs.as_ref().cloned().unwrap_or_else(|| json!([])))?;
        let mut types = Vec::new();
        if inputs.contains(&pattern) {
            types.push("default_input");
        }
        if matches_code(flow.code.as_deref().unwrap_or_default()) {
            types.push("code");
        }
        let graph = match flow.nodal_graph.as_ref() {
            Some(graph @ (Value::Object(_) | Value::Array(_))) => serde_json::to_string(graph)?,
            _ => String::new(),
        };
        if !graph.is_empty() && (graph.contains(&pattern) || matches_code(&graph)) {
            types.push("visual");
        }

        if !types.is_empty() {
            flows.insert(flow, &types);
        }
    }

    let in_workspace = db::raw!("flow_id in (select id from flows where workspace_id = {workspace_id})");
    let mut triggers = FlowTrigger::query()
        .filter(in_workspace.clone())
        .with(FlowTrigger::flow);
    if variable.scope == "user" {
        triggers = triggers.filter(FlowTrigger::user_id.eq(&variable.user_id));
    }
    for trigger in triggers.get().await? {
        let template = serde_json::to_string(&trigger.input_template.as_ref().cloned().unwrap_or_else(|| json!([])))?;
        if let Some(flow) = trigger.flow.try_loaded()
            && template.contains(&pattern)
            && actor.can(FlowPolicy::view, flow).await?
        {
            flows.insert(flow, &["trigger"]);
        }
    }

    let mut inputs = FlowUserInput::query().filter(in_workspace).with(FlowUserInput::flow);
    if variable.scope == "user" {
        inputs = inputs.filter(FlowUserInput::user_id.eq(&variable.user_id));
    }
    for input in inputs.get().await? {
        let encoded = match input.input.as_ref() {
            Some(Value::String(input)) => input.clone(),
            Some(input @ (Value::Object(_) | Value::Array(_))) => serde_json::to_string(input)?,
            _ => String::new(),
        };
        if let Some(flow) = input.flow.try_loaded()
            && encoded.contains(&pattern)
            && actor.can(FlowPolicy::view, flow).await?
        {
            flows.insert(flow, &["input"]);
        }
    }

    let mut others = UserVariable::query()
        .filter(UserVariable::workspace_id.eq(workspace_id))
        .filter(UserVariable::stale.eq(false))
        .filter(UserVariable::id.ne(id));
    if variable.scope == "user" {
        others = others.filter(UserVariable::user_id.eq(&variable.user_id));
    }

    let mut usages = flows.into_values();
    for other in others.get().await? {
        if actor.can(UserVariablePolicy::view, &other).await? && other.value.contains(&pattern) {
            usages.push(json!({ "type": "variable", "id": other.id, "label": other.key }));
        }
    }

    Ok(usages)
}

/// Flows in the order they were first found, each with the ways it uses the variable.
#[derive(Default)]
struct FlowUsages(Vec<(String, Value)>);

impl FlowUsages {
    fn insert(&mut self, flow: &Flow, types: &[&str]) {
        let position = match self.0.iter().position(|(id, _)| *id == flow.id) {
            Some(position) => position,
            None => {
                self.0.push((
                    flow.id.clone(),
                    json!({
                        "flow_id": flow.id,
                        "flow_name": flow.name,
                        "icon_type": flow.icon_type,
                        "icon_value": flow.icon_value,
                        "icon_color": flow.icon_color,
                        "icon_url": icon_url(flow),
                        "types": [],
                    }),
                ));
                self.0.len() - 1
            }
        };

        if let Some(Value::Array(existing)) = self.0[position].1.get_mut("types") {
            for kind in types {
                if !existing.iter().any(|existing| existing == kind) {
                    existing.push(json!(kind));
                }
            }
        }
    }

    fn into_values(self) -> Vec<Value> {
        self.0.into_iter().map(|(_, usage)| usage).collect()
    }
}
