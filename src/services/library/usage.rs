use std::collections::VecDeque;

use indexmap::IndexMap;
use laravel::url;
use serde_json::{Map, Value, json};

use crate::models::{Flow, Snippet};
use crate::services::library::snippet_references;
use crate::support::coerce;

struct Install {
    count: i64,
    url: String,
}

/// Lists on every flow and snippet of the catalogue the references of the blueprint snippets it
/// calls, directly or through other snippets, so the import modal can show what comes along.
pub fn with_snippet_dependency_lists(mut payload: Value) -> Value {
    let items = list(&payload, "items");
    let items: Vec<Value> = items.into_iter().map(item_with_dependency_lists).collect();
    payload["items"] = Value::Array(items);

    payload
}

/// Adds how often the workspace already uses each blueprint, flow and snippet. The `used` sort
/// keeps only the blueprints in use, most used first, and recounts the categories.
pub async fn with_local_usage(mut payload: Value, sort: &str, workspace_id: &str) -> laravel::Result<Value> {
    let items = list(&payload, "items");
    let namespaces: Vec<String> = items
        .iter()
        .filter_map(|item| coerce::get(item, "namespace"))
        .filter(|namespace| coerce::truthy(namespace))
        .filter_map(coerce::scalar_string)
        .collect();

    if workspace_id.is_empty() || namespaces.is_empty() {
        return Ok(payload);
    }

    let mut flow_installs: IndexMap<String, Install> = IndexMap::new();
    let flows = Flow::query()
        .filter(Flow::workspace_id.eq(workspace_id))
        .filter(Flow::library_namespace.is_in(&namespaces))
        .get()
        .await?;
    for flow in flows {
        let key = install_key(flow.library_namespace.as_deref(), flow.library_reference.as_deref());
        flow_installs
            .entry(key)
            .or_insert_with(|| Install {
                count: 0,
                url: url::to(&format!("/flows/{}", flow.id)),
            })
            .count += 1;
    }

    let mut snippet_installs: IndexMap<String, Install> = IndexMap::new();
    let snippets = Snippet::query()
        .filter(Snippet::workspace_id.eq(workspace_id))
        .filter(Snippet::stale.eq(false))
        .filter(Snippet::library_namespace.is_in(&namespaces))
        .get()
        .await?;
    for snippet in snippets {
        let key = install_key(
            snippet.library_namespace.as_deref(),
            snippet.library_reference.as_deref(),
        );
        snippet_installs
            .entry(key)
            .or_insert_with(|| Install {
                count: 0,
                url: format!("{}?s={}", url::to("/snippets"), snippet.id),
            })
            .count += 1;
    }

    let mut items: Vec<Value> = items
        .into_iter()
        .map(|item| item_with_usage(item, &flow_installs, &snippet_installs))
        .collect();

    if sort == "used" {
        items.retain(|item| used_count(item) > 0);
        items.sort_by_key(|item| std::cmp::Reverse(used_count(item)));

        let mut categories: Vec<String> = Vec::new();
        for category in items.iter().filter_map(|item| coerce::get(item, "category")) {
            if !coerce::truthy(category) {
                continue;
            }
            if let Some(category) = coerce::scalar_string(category)
                && !categories.contains(&category)
            {
                categories.push(category);
            }
        }
        categories.sort();

        let mut category_counts: Map<String, Value> = Map::new();
        for item in &items {
            let category = coerce::get_str(item, "category").unwrap_or("Uncategorized").to_owned();
            let count = category_counts.get(&category).and_then(Value::as_i64).unwrap_or(0);
            category_counts.insert(category, json!(count + 1));
        }

        payload["categories"] = json!(categories);
        payload["category_counts"] = Value::Object(category_counts);
        payload["total_count"] = json!(items.len());
    }

    payload["items"] = Value::Array(items);

    Ok(payload)
}

fn item_with_dependency_lists(mut item: Value) -> Value {
    let snippets = list(&item, "snippets");
    let mut by_convention: IndexMap<String, Value> = IndexMap::new();
    for snippet in &snippets {
        let namespace = coerce::get_str(snippet, "namespace")
            .filter(|namespace| !namespace.is_empty())
            .unwrap_or("library");
        let reference = coerce::get_str(snippet, "reference").unwrap_or_default();
        by_convention.insert(snippet_references::convention(namespace, reference), snippet.clone());
    }

    let dependencies_of = |child: &Value| -> Vec<String> {
        let mut found: IndexMap<String, String> = IndexMap::new();
        let mut queue: VecDeque<String> = child_references(child).into();
        while let Some(convention) = queue.pop_front() {
            let Some(dependency) = by_convention.get(&convention) else {
                continue;
            };
            if found.contains_key(&convention) {
                continue;
            }
            let reference = coerce::get_str(dependency, "reference").map_or_else(|| convention.clone(), str::to_owned);
            found.insert(convention, reference);
            queue.extend(child_references(dependency));
        }

        found.into_values().collect()
    };

    let flows: Vec<Value> = list(&item, "flows")
        .into_iter()
        .map(|mut flow| {
            let dependencies = dependencies_of(&flow);
            flow["snippet_dependencies"] = json!(dependencies);
            flow
        })
        .collect();
    let snippets: Vec<Value> = snippets
        .into_iter()
        .map(|mut snippet| {
            let reference = coerce::get_str(&snippet, "reference").unwrap_or_default().to_owned();
            let dependencies: Vec<String> = dependencies_of(&snippet)
                .into_iter()
                .filter(|dependency| *dependency != reference)
                .collect();
            snippet["snippet_dependencies"] = json!(dependencies);
            snippet
        })
        .collect();

    item["flows"] = Value::Array(flows);
    item["snippets"] = Value::Array(snippets);

    item
}

fn item_with_usage(
    mut item: Value,
    flow_installs: &IndexMap<String, Install>,
    snippet_installs: &IndexMap<String, Install>,
) -> Value {
    let namespace = coerce::get_str(&item, "namespace").unwrap_or_default().to_owned();
    let with_usage = |children: Vec<Value>, installs: &IndexMap<String, Install>| -> Vec<Value> {
        children
            .into_iter()
            .map(|mut child| {
                let reference = coerce::get_str(&child, "reference").unwrap_or_default();
                let install = installs.get(&format!("{namespace}:{reference}"));
                let count = install.map_or(0, |install| install.count);
                child["used_count"] = json!(count);
                child["is_installed"] = json!(count > 0);
                child["installed_url"] = json!(install.map(|install| install.url.clone()));
                child
            })
            .collect()
    };

    let flows = with_usage(list(&item, "flows"), flow_installs);
    let snippets = with_usage(list(&item, "snippets"), snippet_installs);
    let used_flows: i64 = flows.iter().map(used_count).sum();
    let used_snippets: i64 = snippets.iter().map(used_count).sum();
    let is_installed = flows
        .iter()
        .chain(&snippets)
        .any(|child| child.get("is_installed") == Some(&Value::Bool(true)));

    item["flows"] = Value::Array(flows);
    item["snippets"] = Value::Array(snippets);
    item["used_flows_count"] = json!(used_flows);
    item["used_snippets_count"] = json!(used_snippets);
    item["used_count"] = json!(used_flows + used_snippets);
    item["is_installed"] = json!(is_installed);

    item
}

fn child_references(child: &Value) -> Vec<String> {
    let code = coerce::get_str(child, "code");
    let graph = coerce::get(child, "nodal_graph").filter(|graph| coerce::is_array(graph));

    snippet_references::references(code, graph)
}

fn install_key(namespace: Option<&str>, reference: Option<&str>) -> String {
    format!("{}:{}", namespace.unwrap_or_default(), reference.unwrap_or_default())
}

fn used_count(item: &Value) -> i64 {
    coerce::get(item, "used_count").and_then(Value::as_i64).unwrap_or(0)
}

fn list(value: &Value, key: &str) -> Vec<Value> {
    coerce::get(value, key)
        .and_then(coerce::array_values)
        .unwrap_or_default()
        .into_iter()
        .cloned()
        .collect()
}
