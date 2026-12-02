use std::sync::LazyLock;

use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Sometimes};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::http::handlers::flows::shared::ensure_current;
use crate::http::{CurrentContext, back_with_success};
use crate::models::{
    DataTable, DataTableColumn, Flow, FlowUserInput, FlowVersion, Mailbox, MailboxWatcher, MailboxWatcherRule,
};
use crate::proprietary::policies::{DataTablePolicy, FlowPolicy, MailboxWatcherPolicy};
use crate::rules::{NodalGraphContext, PhpString, ValidDraftNodalGraph, nodal_catalog_entries, validate_nodal_graph};
use crate::services::flow::persistence;
use crate::services::flow::query::editor;
use crate::services::flow::serialization::{date, is_library_locked};
use crate::services::library::catalog::LibraryChild;
use crate::services::library::install::SnippetDestination;
use crate::services::library::{appearance, catalog, input_schemas, snippet_dependencies, snippet_references};
use crate::services::storage::cookie;
use crate::support::coerce;
use crate::support::json_column::{self, JsonText};

const STALE_DRAFT: &str = "This flow was updated by someone else. Refresh the latest version or force-save yours.";

static DATA_TABLE_REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\$\{dataTables\.([^}]+)\}$").expect("valid regex"));
static MAILBOX_WATCHER_REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\$\{mailboxWatchers\.([^}]+)\}$").expect("valid regex"));
static DATA_TABLE_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^{}_[A-Za-z0-9]{{12}}$", DataTable::ID_PREFIX)).expect("valid regex"));

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateCode {
    #[validate(present, PhpString)]
    code: String,
    #[validate(ValidDraftNodalGraph)]
    nodal_graph: Sometimes<Option<Value>>,
    client_updated_at: Sometimes<Option<String>>,
    force_current_version: Sometimes<bool>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct Publish {
    client_updated_at: Sometimes<Option<String>>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct SaveInput {
    input: Option<Value>,
}

pub async fn version(CurrentContext { user, .. }: CurrentContext, flow: Flow) -> laravel::Result<Json<Value>> {
    user.authorize(FlowPolicy::view, &flow).await?;
    let published_version = match flow.published_version_id {
        Some(id) => FlowVersion::find(id).await?.map(|version| version.version),
        None => None,
    };

    Ok(Json(json!({
        "content_updated_at": date(flow.content_updated_at.as_ref().or(flow.updated_at.as_ref())),
        "updated_at": date(flow.updated_at.as_ref()),
        "code": flow.code,
        "nodal_graph": flow.nodal_graph,
        "flow_type": flow.flow_type,
        "is_published": flow.is_published,
        "published_version": published_version,
    })))
}

pub async fn export_inputs(
    CurrentContext { user, .. }: CurrentContext,
    flow: Flow,
    request: Request,
) -> laravel::Result<Json<Value>> {
    user.authorize(FlowPolicy::view, &flow).await?;
    let inputs = match flow.default_inputs.as_ref() {
        Some(inputs @ (Value::Object(_) | Value::Array(_))) => inputs.clone(),
        _ => Value::Array(Vec::new()),
    };
    let strings: Vec<&str> = match &inputs {
        Value::Object(map) => map.values().filter_map(Value::as_str).collect(),
        Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };

    let query: Map<String, Value> = request.parse()?;
    let requested_ids: Vec<String> = match query.get("data_table_ids") {
        Some(Value::Array(ids)) => ids.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        Some(Value::Object(ids)) => ids.values().filter_map(Value::as_str).map(str::to_owned).collect(),
        Some(Value::String(id)) => vec![id.clone()],
        _ => Vec::new(),
    };
    let mut data_table_ids = references(&strings, &DATA_TABLE_REFERENCE);
    for id in requested_ids {
        if DATA_TABLE_ID.is_match(&id) && !data_table_ids.contains(&id) {
            data_table_ids.push(id);
        }
    }

    let mut data_tables = Vec::new();
    for table in DataTable::query()
        .filter(DataTable::workspace_id.eq(&flow.workspace_id))
        .filter(DataTable::id.is_in(&data_table_ids))
        .get()
        .await?
    {
        if !user.can(DataTablePolicy::view, &table).await? {
            continue;
        }
        let columns: Vec<Value> = DataTableColumn::query()
            .filter(DataTableColumn::data_table_id.eq(&table.id))
            .order_by(DataTableColumn::position)
            .get()
            .await?
            .into_iter()
            .map(|column| json!({ "name": column.name, "type": column.kind }))
            .collect();
        data_tables.push(json!({
            "source_id": table.id,
            "name": table.name,
            "description": table.description,
            "group": table.group,
            "columns": columns,
        }));
    }

    let watcher_ids = references(&strings, &MAILBOX_WATCHER_REFERENCE);
    let mut mailbox_watchers = Vec::new();
    for watcher in MailboxWatcher::query()
        .filter(MailboxWatcher::flow_id.eq(&flow.id))
        .filter(MailboxWatcher::id.is_in(&watcher_ids))
        .get()
        .await?
    {
        if !user.can(MailboxWatcherPolicy::view, &watcher).await? {
            continue;
        }
        let address = Mailbox::query()
            .filter(Mailbox::id.eq(&watcher.mailbox_id))
            .value(Mailbox::address)
            .await?
            .unwrap_or_default();
        let rules: Vec<Value> = MailboxWatcherRule::query()
            .filter(MailboxWatcherRule::mailbox_watcher_id.eq(&watcher.id))
            .get()
            .await?
            .into_iter()
            .map(|rule| {
                json!({
                    "rule_group": rule.rule_group,
                    "field": rule.field.value(),
                    "operator": rule.operator.value(),
                    "value": rule.value,
                })
            })
            .collect();
        mailbox_watchers.push(json!({
            "source_id": watcher.id,
            "name": watcher.name,
            "group": watcher.group,
            "mailbox": { "source_id": watcher.mailbox_id, "address": address },
            "extract_enabled": watcher.extract_enabled,
            "extract_mode": watcher.extract_mode,
            "extract_expression": watcher.extract_expression,
            "is_active": watcher.is_active,
            "timeout": watcher.timeout,
            "rules": rules,
        }));
    }

    Ok(Json(json!({
        "inputs": inputs,
        "data_tables": data_tables,
        "mailbox_watchers": mailbox_watchers,
    })))
}

pub async fn update_code(
    CurrentContext { user, .. }: CurrentContext,
    flow: Flow,
    request: Request,
) -> laravel::Result<Response> {
    user.authorize(FlowPolicy::update, &flow).await?;
    if is_library_locked(&flow) {
        return Err(laravel::abort_with(
            423,
            "Duplicate this library flow before editing its code.",
        ));
    }
    let input: UpdateCode = request.validate().await?;

    let mut data = Map::new();
    data.insert("code".to_owned(), json!(input.code));
    if let Sometimes::Present(graph) = &input.nodal_graph {
        data.insert("nodal_graph".to_owned(), json!(graph));
    }
    let client_updated_at = input.client_updated_at.present().cloned().flatten();
    let force = input.force_current_version.present().copied().unwrap_or(false);

    let flow = db::transaction_with_attempts(3, async |_| {
        let mut locked = lock(&flow.id).await?;
        if !force {
            ensure_current(client_updated_at.as_deref(), &locked, STALE_DRAFT)?;
        }
        persistence::update(&mut locked, &data).await?;

        Ok(locked.fresh().await?.unwrap_or(locked))
    })
    .await?;

    if request.expects_json() {
        let published = match flow.published_version_id {
            Some(id) => FlowVersion::find(id).await?,
            None => None,
        };

        return Ok(Json(json!({
            "content_updated_at": date(flow.content_updated_at.as_ref()),
            "updated_at": date(flow.updated_at.as_ref()),
            "has_unpublished_changes": editor::has_unpublished_changes(&flow, published.as_ref()),
        }))
        .into_response());
    }

    Ok(back_with_success("Draft saved.").into_response())
}

pub async fn publish(
    CurrentContext { user, .. }: CurrentContext,
    flow: Flow,
    request: Request,
) -> laravel::Result<Response> {
    user.authorize(FlowPolicy::update, &flow).await?;
    if is_library_locked(&flow) {
        return Err(laravel::abort_with(
            423,
            "Duplicate this library flow before publishing it.",
        ));
    }
    let input: Publish = request.validate().await?;
    let client_updated_at = input.client_updated_at.present().cloned().flatten();
    let force = request
        .parse::<Map<String, Value>>()?
        .get("force_current_version")
        .is_some_and(coerce::to_bool);

    let version = db::transaction_with_attempts(3, async |_| {
        let mut locked = lock(&flow.id).await?;
        if !force {
            ensure_current(client_updated_at.as_deref(), &locked, STALE_DRAFT)?;
        }
        ensure_publishable(&locked)?;

        let version = create_version(&locked, Some(&user.id)).await?;
        locked
            .update()
            .published_version_id(version.id)
            .is_published(true)
            .await?;

        Ok(version)
    })
    .await?;

    if request.expects_json() {
        return Ok(Json(json!({
            "is_published": true,
            "published_version": version.version,
            "published_at": date(Some(&version.published_at)),
        }))
        .into_response());
    }

    Ok(back_with_success(format!("Flow published as version {}.", version.version)).into_response())
}

pub async fn unpublish(
    CurrentContext { user, .. }: CurrentContext,
    mut flow: Flow,
    request: Request,
) -> laravel::Result<Response> {
    user.authorize(FlowPolicy::update, &flow).await?;
    flow.update().is_published(false).await?;

    if request.expects_json() {
        return Ok(Json(json!({ "is_published": false })).into_response());
    }

    Ok(back_with_success("Flow unpublished.").into_response())
}

pub async fn save_input(
    CurrentContext { user, .. }: CurrentContext,
    flow: Flow,
    request: Request,
) -> laravel::Result<Redirect> {
    user.authorize(FlowPolicy::view, &flow).await?;
    let input: SaveInput = request.validate().await?;
    if input
        .input
        .as_ref()
        .is_some_and(|input| !input.is_object() && !input.is_array())
    {
        return Err(InvalidInput::new()
            .with("input", "The input field must be an array.")
            .into());
    }
    let value = input.input.filter(|input| match input {
        Value::Object(map) => !map.is_empty(),
        Value::Array(items) => !items.is_empty(),
        _ => false,
    });

    let existing = FlowUserInput::query()
        .filter(FlowUserInput::flow_id.eq(&flow.id))
        .filter(FlowUserInput::user_id.eq(&user.id))
        .first()
        .await?;
    match existing {
        Some(mut existing) => {
            json_column::update(&mut existing, |existing| existing.input = JsonText(value)).await?;
        }
        None => {
            create!(FlowUserInput {
                flow_id: &flow.id,
                user_id: &user.id,
                input: value,
            })
            .await?;
        }
    }

    Ok(Redirect::back())
}

pub async fn update_library(CurrentContext { user, .. }: CurrentContext, flow: Flow) -> laravel::Result<Redirect> {
    user.authorize(FlowPolicy::update, &flow).await?;
    let (Some(namespace), Some(reference)) = (filled(&flow.library_namespace), filled(&flow.library_reference)) else {
        return Err(laravel::abort(404));
    };

    let child = catalog::find_child(
        "flow",
        namespace,
        reference,
        true,
        Some(&flow.workspace_id),
        Some(&user.id),
        flow.library_external_key.as_deref(),
    )
    .await?;
    let Some(LibraryChild::Flow(item)) = child else {
        return Err(laravel::abort_with(404, "Library source not found."));
    };
    let blueprint = catalog::find_parent_blueprint(
        namespace,
        flow.library_external_key.as_deref(),
        Some(&flow.workspace_id),
        Some(&user.id),
    )
    .await?;

    let current_inputs = match flow.default_inputs.as_ref() {
        Some(inputs @ (Value::Object(_) | Value::Array(_))) => inputs.clone(),
        _ => Value::Array(Vec::new()),
    };
    let default_inputs = if item.input_definitions.is_empty() {
        let mut merged = match &item.default_inputs {
            Value::Object(defaults) => defaults.clone(),
            _ => Map::new(),
        };
        if let Value::Object(current) = &current_inputs {
            merged.extend(current.clone());
        }
        merged
    } else {
        input_schemas::reconcile(
            &input_schemas::current_definitions(&flow, Some(&item)),
            &item.input_definitions,
            &current_inputs,
        )
    };
    let Some(blueprint) = blueprint else {
        return Err(laravel::abort_with(404, "Library blueprint not found."));
    };

    db::transaction_with_attempts(3, async |_| {
        let mut locked = lock(&flow.id).await?;
        let rewrites = snippet_dependencies::ensure_for_resource(
            &blueprint,
            item.item.code.as_deref(),
            snippet_references::item_graph(item.nodal_graph.as_ref()).as_ref(),
            &user,
            &SnippetDestination {
                workspace_id: &locked.workspace_id,
                owner_id: &locked.owner_id,
                scope: &locked.visibility,
                team_id: locked.team_id.as_deref(),
            },
            locked.library_external_id,
        )
        .await?;
        let code = snippet_references::code(item.item.code.as_deref().unwrap_or_default(), &rewrites);
        let nodal_graph = if item.flow_type == "nodal" {
            snippet_references::graph(
                snippet_references::item_graph(item.nodal_graph.as_ref()).as_ref(),
                &rewrites,
            )
        } else {
            None
        };
        snippet_references::assert_known_references_resolved(&code, nodal_graph.as_ref(), &blueprint.snippets)?;

        let mut changes = Map::new();
        changes.insert("code".to_owned(), json!(code));
        changes.insert("source_type".to_owned(), json!("library"));
        changes.insert("flow_type".to_owned(), json!(item.flow_type));
        changes.insert("nodal_graph".to_owned(), json!(nodal_graph));
        changes.insert(
            "default_inputs".to_owned(),
            if default_inputs.is_empty() {
                Value::Null
            } else {
                Value::Object(default_inputs.clone())
            },
        );
        changes.insert(
            "blueprint_input_definitions".to_owned(),
            serde_json::to_value(&item.input_definitions)?,
        );
        changes.insert(
            "library_source_path".to_owned(),
            json!(non_empty(&item.item.source_path).or(locked.library_source_path.as_deref())),
        );
        changes.insert(
            "library_source_sha".to_owned(),
            json!(non_empty(&item.item.source_sha).or(locked.library_source_sha.as_deref())),
        );
        changes.insert(
            "library_source_url".to_owned(),
            json!(non_empty(&item.item.source_url).or(locked.library_source_url.as_deref())),
        );
        changes.insert("library_imported_at".to_owned(), json!(laravel::now().to_string()));
        persistence::update(&mut locked, &changes).await?;
        let locked = locked.fresh().await?.unwrap_or(locked);
        if !locked.is_published {
            return Ok(());
        }

        let version = create_version(&locked, Some(&user.id)).await?;
        let mut locked = locked;
        locked.update().published_version_id(version.id).await?;

        Ok(())
    })
    .await?;

    let mut fresh = flow.fresh().await?.unwrap_or(flow);
    appearance::apply(&mut fresh, &blueprint).await?;

    Ok(back_with_success("Flow updated to the latest library version."))
}

pub async fn check_library(
    CurrentContext { user, .. }: CurrentContext,
    mut flow: Flow,
) -> laravel::Result<Json<Value>> {
    user.authorize(FlowPolicy::view, &flow).await?;
    if filled(&flow.library_namespace).is_none() || filled(&flow.library_reference).is_none() {
        return Err(laravel::abort(404));
    }

    let state = editor::library_state(&mut flow, Some(&user.id), true).await?;
    let schema_diff = match &state.item {
        Some(item) => serde_json::to_value(input_schemas::diff(
            &input_schemas::current_definitions(&flow, Some(item)),
            &item.input_definitions,
        ))?,
        None => json!({ "added": [], "removed": [], "type_changed": [], "has_changes": false }),
    };

    Ok(Json(json!({
        "library_latest_source_sha": state.latest_source_sha,
        "library_update_available": state.update_available,
        "input_schema_diff": schema_diff,
    })))
}

pub async fn clear_cookies(CurrentContext { user, .. }: CurrentContext, flow: Flow) -> laravel::Result<Redirect> {
    user.authorize(FlowPolicy::update, &flow).await?;
    cookie::clear(&flow).await?;

    Ok(back_with_success("Cookies cleared."))
}

async fn lock(flow_id: &str) -> laravel::Result<Flow> {
    Flow::query()
        .filter(Flow::id.eq(flow_id))
        .lock_for_update()
        .first_or_fail()
        .await
}

pub async fn create_version(flow: &Flow, publisher_id: Option<&str>) -> laravel::Result<FlowVersion> {
    let latest: Option<i32> = FlowVersion::query()
        .filter(FlowVersion::flow_id.eq(&flow.id))
        .max(FlowVersion::version)
        .await?;

    Ok(create!(FlowVersion {
        flow_id: &flow.id,
        version: latest.map_or(1, |latest| latest + 1),
        code: flow.code.clone(),
        nodal_graph: if flow.flow_type == "nodal" {
            flow.nodal_graph.as_ref().cloned()
        } else {
            None
        },
        flow_type: &flow.flow_type,
        published_by: publisher_id.map(str::to_owned),
        published_at: laravel::now(),
    })
    .await?)
}

fn ensure_publishable(flow: &Flow) -> laravel::Result<()> {
    let mut errors = InvalidInput::new();
    let mut failed = false;
    if flow.code.as_deref().is_none_or(|code| code.trim().is_empty()) {
        errors = errors.with("code", "The code field is required.");
        failed = true;
    }
    if flow.flow_type == "nodal" {
        match flow.nodal_graph.as_ref().filter(|graph| !persistence_empty(graph)) {
            None => {
                errors = errors.with("nodal_graph", "The nodal graph field is required.");
                failed = true;
            }
            Some(graph) if !graph.is_object() && !graph.is_array() => {
                errors = errors.with("nodal_graph", "The nodal graph field must be an array.");
                failed = true;
            }
            Some(graph) => {
                if let Err(message) =
                    validate_nodal_graph(graph, NodalGraphContext::Flow, false, nodal_catalog_entries()?)
                {
                    errors = errors.with("nodal_graph", message);
                    failed = true;
                }
            }
        }
    }

    if failed { Err(errors.into()) } else { Ok(()) }
}

fn persistence_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(map) => map.is_empty(),
        _ => false,
    }
}

fn references(values: &[&str], pattern: &Regex) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for value in values {
        if let Some(id) = pattern.captures(value).and_then(|captures| captures.get(1)) {
            let id = id.as_str().to_owned();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }

    ids
}

fn filled(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty() && *value != "0")
}

fn non_empty(value: &str) -> Option<&str> {
    (!value.is_empty() && value != "0").then_some(value)
}
