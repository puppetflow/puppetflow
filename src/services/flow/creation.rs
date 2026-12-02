use laravel::auth::Authorizable;
use laravel::db;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use crate::config::puppetflow::Puppetflow;
use crate::models::{Flow, User, Workspace, WorkspaceProxy};
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use};
use crate::proprietary::authorization::{AuthorizationContext, assignment};
use crate::proprietary::policies::FlowPolicy;
use crate::proprietary::services::feature_flags;
use crate::rules::{NodalGraphContext, nodal_catalog_entries, validate_nodal_graph};
use crate::services::flow::attributes::{self, Field};
use crate::services::flow::{persistence, proxy_filters};

pub const FILLABLE: [&str; 62] = [
    "name",
    "description",
    "readme",
    "code",
    "source_type",
    "flow_type",
    "nodal_graph",
    "library_external_id",
    "library_external_key",
    "library_namespace",
    "library_reference",
    "library_source_path",
    "library_source_sha",
    "library_source_url",
    "library_imported_at",
    "manual_input",
    "default_inputs",
    "blueprint_input_definitions",
    "workspace_id",
    "folder_id",
    "workspace_folder_id",
    "team_id",
    "owner_id",
    "is_published",
    "published_version_id",
    "available_in_mcp",
    "queue_index",
    "proxy_mode",
    "workspace_proxy_id",
    "proxy_filter_rules",
    "visibility",
    "timeout_seconds",
    "operator_seconds",
    "max_retries",
    "include_raw_output",
    "include_input_in_output",
    "include_context_in_output",
    "always_success_response",
    "export_artifacts_screenshots",
    "export_artifacts_downloads",
    "export_artifacts_recording",
    "runs_retention_limit",
    "viewport_width",
    "viewport_height",
    "keyboard_speed",
    "user_agent",
    "language",
    "disable_web_security",
    "click_markers_enabled",
    "finally_enabled",
    "last_run_result",
    "last_run_at",
    "manual_run_score",
    "manual_run_production_mode",
    "manual_run_score_state",
    "manual_run_score_updated_at",
    "icon_type",
    "icon_value",
    "icon_color",
    "cover_color",
    "icon_upload_path",
    "content_updated_at",
];

/// Creates a flow for `user` in `workspace` from loosely typed attributes, as the explorer, MCP
/// and the public API submit them. `strict_content` requires the flow's code or graph and leaves
/// the flow unpublished unless asked otherwise.
pub async fn create(
    attributes: &Map<String, Value>,
    user: &User,
    workspace: &Workspace,
    strict_content: bool,
    owner_id: Option<&str>,
) -> laravel::Result<Flow> {
    let owner_id = owner_id.unwrap_or(&user.id).to_owned();
    let attributes = attributes.clone();
    let user = user.clone();
    let workspace = workspace.clone();

    db::transaction(async move |_| {
        create_within_transaction(&attributes, &user, &workspace, strict_content, &owner_id).await
    })
    .await
}

async fn create_within_transaction(
    attributes: &Map<String, Value>,
    user: &User,
    workspace: &Workspace,
    strict_content: bool,
    owner_id: &str,
) -> laravel::Result<Flow> {
    user.authorize(FlowPolicy::create, ()).await?;

    let queues = laravel::config().section::<Puppetflow>().queues_counter;
    let fields = [
        Field::string("name").required().max(128),
        Field::string("description").nullable(),
        Field::string("code").required_when(strict_content).nullable(),
        Field::any("flow_type").sometimes().one_of(["code", "nodal"]),
        Field::array("nodal_graph").sometimes().nullable(),
        Field::any("visibility")
            .sometimes()
            .one_of(feature_flags::allowed_scopes("owner").await?),
        Field::string("team_id").nullable(),
        Field::string("folder_id").nullable(),
        Field::string("workspace_folder_id").nullable(),
        Field::boolean("is_published").sometimes(),
        Field::boolean("available_in_mcp").sometimes(),
        Field::boolean("finally_enabled").sometimes(),
        Field::integer("queue_index").sometimes().nullable().min(1).max(queues),
        Field::any("proxy_mode")
            .sometimes()
            .one_of(["none", "auto", "specific"]),
        Field::integer("workspace_proxy_id")
            .nullable()
            .required_if("proxy_mode", "specific"),
    ];
    let mut extra = Vec::new();
    if let Some(graph) = attributes
        .get("nodal_graph")
        .filter(|graph| graph.is_object() || graph.is_array())
        && let Err(message) = validate_nodal_graph(graph, NodalGraphContext::Flow, false, nodal_catalog_entries()?)
    {
        extra.push(("nodal_graph".to_owned(), message));
    }
    if let Some(proxy_id) = attributes.get("workspace_proxy_id").and_then(attributes::integer)
        && !WorkspaceProxy::query()
            .filter(WorkspaceProxy::id.eq(proxy_id))
            .filter(WorkspaceProxy::workspace_id.eq(&workspace.id))
            .exists()
            .await?
    {
        extra.push((
            "workspace_proxy_id".to_owned(),
            "The selected workspace proxy id is invalid.".to_owned(),
        ));
    }
    let validated = attributes::validate_with(attributes, &fields, extra)?;

    let mut data: Map<String, Value> = attributes
        .iter()
        .filter(|(key, _)| FILLABLE.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    data.extend(validated.clone());
    data.insert(
        "proxy_filter_rules".to_owned(),
        proxy_filters::normalize_json(data.get("proxy_filter_rules"))?,
    );

    let flow_type = validated
        .get("flow_type")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| workspace.default_flow_type.clone());
    let flow_type = if flow_type.is_empty() {
        "nodal".to_owned()
    } else {
        flow_type
    };
    data.insert("flow_type".to_owned(), json!(flow_type));
    if data.get("proxy_mode").is_none_or(Value::is_null) {
        data.insert("proxy_mode".to_owned(), json!("none"));
    }
    if data.get("proxy_mode").and_then(Value::as_str) != Some("specific") {
        data.insert("workspace_proxy_id".to_owned(), Value::Null);
    } else {
        ensure_proxy_usable(user, &workspace.id, data.get("workspace_proxy_id")).await?;
    }

    if flow_type == "nodal"
        && !data.contains_key("nodal_graph")
        && let Some(graph) = workspace
            .default_flow_nodal_graph
            .as_ref()
            .filter(|graph| graph.is_object() || graph.is_array())
    {
        data.insert("nodal_graph".to_owned(), graph.clone());
    }
    if flow_type == "code"
        && !data.contains_key("code")
        && let Some(code) = &workspace.default_flow_code
    {
        data.insert("code".to_owned(), json!(code));
    }
    if strict_content && flow_type == "nodal" && validated.get("nodal_graph").is_none_or(is_php_empty) {
        return Err(InvalidInput::new()
            .with("nodal_graph", "The nodal graph field is required.")
            .into());
    }

    let visibility = data
        .get("visibility")
        .map(persistence::text)
        .unwrap_or_else(|| "owner".to_owned());
    let present = |key: &str| data.get(key).filter(|value| !value.is_null()).map(persistence::text);
    let team_id = (visibility == "team").then(|| present("team_id")).flatten();
    let folder_id = (visibility == "owner").then(|| present("folder_id")).flatten();
    let workspace_folder_id = matches!(visibility.as_str(), "workspace" | "team")
        .then(|| present("workspace_folder_id"))
        .flatten();

    assignment::validate(
        &workspace.id,
        owner_id,
        &visibility,
        team_id.as_deref(),
        folder_id.as_deref(),
        workspace_folder_id.as_deref(),
    )
    .await?;

    let is_published = data
        .get("is_published")
        .filter(|value| !value.is_null())
        .map(persistence::flag)
        .unwrap_or(!strict_content);
    let available_in_mcp = data
        .get("available_in_mcp")
        .filter(|value| !value.is_null())
        .is_some_and(persistence::flag);
    data.insert("source_type".to_owned(), json!("code"));
    data.insert("workspace_id".to_owned(), json!(workspace.id));
    data.insert("owner_id".to_owned(), json!(owner_id));
    data.insert("visibility".to_owned(), json!(visibility));
    data.insert("team_id".to_owned(), json!(team_id));
    data.insert("folder_id".to_owned(), json!(folder_id));
    data.insert("workspace_folder_id".to_owned(), json!(workspace_folder_id));
    data.insert("is_published".to_owned(), json!(is_published));
    data.insert("available_in_mcp".to_owned(), json!(available_in_mcp));

    persistence::create(&data).await
}

/// Fails unless `user` may route runs through the workspace proxy.
pub async fn ensure_proxy_usable(user: &User, workspace_id: &str, proxy_id: Option<&Value>) -> laravel::Result<()> {
    let context = AuthorizationContext::for_workspace(user, workspace_id).await?;
    let proxy_id = proxy_id.and_then(attributes::integer).unwrap_or_default();
    let usable = WorkspaceProxy::query()
        .filter(WorkspaceProxy::id.eq(proxy_id))
        .filter(shared_use(
            &context,
            &SharedColumns::of("workspace_proxies")
                .scope("visibility")
                .always_visible("managed_by_env"),
        ))
        .lock_for_update()
        .first()
        .await?
        .is_some();
    if !usable {
        return Err(InvalidInput::new()
            .with("workspace_proxy_id", "The selected proxy is not available to you.")
            .into());
    }

    Ok(())
}

pub fn is_php_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(value) => !value,
        Value::Number(number) => number.as_f64() == Some(0.0),
        Value::String(text) => text.is_empty() || text == "0",
        Value::Array(items) => items.is_empty(),
        Value::Object(items) => items.is_empty(),
    }
}
