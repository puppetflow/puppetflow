use laravel::auth::Authorizable;
use laravel::db::{self, col};
use laravel::inertia::{self, Page, Props};
use serde_json::{Map, Value, json};

use crate::dto::library::LibraryFlowItem;
use crate::models::{Flow, FlowVersion, Folder, Integration, User, Workspace, WorkspaceProxy};
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use};
use crate::proprietary::authorization::{AuthorizationContext, scope, visibility};
use crate::proprietary::models::{FlowRepositoryLink, WorkspaceTeam};
use crate::proprietary::policies::{FlowPolicy, WorkspacePolicy};
use crate::services::explorer::ownership;
use crate::services::flow::query::{breadcrumbs, editor_resources, flow_run_projection, tree};
use crate::services::flow::serialization::{self, flow_columns, id_name, insert_flow_attribute};
use crate::services::library::catalog::{self, LibraryChild};
use crate::services::library::input_schemas;
use crate::services::workspace::managed_proxies;
use crate::support::json_column::JsonText;

const SIBLING_COLUMNS: [&str; 8] = [
    "id",
    "name",
    "icon_type",
    "icon_value",
    "icon_color",
    "icon_upload_path",
    "library_reference",
    "updated_at",
];

const FOLDER_COLUMNS: [&str; 6] = ["id", "name", "parent_id", "owner_id", "is_shared", "team_id"];

/// The library update state of a flow imported from a blueprint.
pub struct LibraryState {
    pub item: Option<LibraryFlowItem>,
    /// `library_latest_source_sha`.
    pub latest_source_sha: Option<String>,
    /// `library_update_available`.
    pub update_available: bool,
}

/// The flow editor page. `filters` is the request input, for the deferred run history.
pub async fn render(flow: Flow, user: &User, filters: Value) -> laravel::Result<Page> {
    let can_edit = user.can(FlowPolicy::update, &flow).await?;
    let can_view_runs = user.can(FlowPolicy::view_runs, &flow).await?;
    let workspace = Workspace::query()
        .filter(Workspace::id.eq(&flow.workspace_id))
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("Flow workspace could not be resolved."))?;
    managed_proxies::sync_for_workspace(&workspace).await?;
    let mut flow = Flow::query()
        .filter(Flow::id.eq(&flow.id))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(404))?;
    let context = AuthorizationContext::for_workspace(user, &flow.workspace_id).await?;
    let team_ids: Vec<String> = if scope::is_administrator(&context) {
        WorkspaceTeam::query()
            .filter(WorkspaceTeam::workspace_id.eq(&flow.workspace_id))
            .pluck(WorkspaceTeam::id)
            .await?
    } else {
        context.team_ids.clone()
    };

    let published_version = match flow.published_version_id {
        Some(id) => FlowVersion::query().filter(FlowVersion::id.eq(id)).first().await?,
        None => None,
    };
    let owner_workspace_role = ownership::owner_workspace_role(&flow.owner_id, &flow.workspace_id).await?;
    let library = library_state(&mut flow, Some(&user.id), false).await?;
    let latest = flow_run_projection::latest_runs(&flow, user, can_view_runs).await?;

    let mut flow_json = serialization::flow(&flow);
    insert_flow_attribute(
        &mut flow_json,
        "published_version_number",
        json!(published_version.as_ref().map(|version| version.version)),
    );
    insert_flow_attribute(
        &mut flow_json,
        "has_unpublished_changes",
        json!(has_unpublished_changes(&flow, published_version.as_ref())),
    );
    insert_flow_attribute(&mut flow_json, "owner_workspace_role", json!(owner_workspace_role));
    insert_flow_attribute(
        &mut flow_json,
        "library_latest_source_sha",
        json!(library.latest_source_sha),
    );
    insert_flow_attribute(
        &mut flow_json,
        "library_update_available",
        json!(library.update_available),
    );
    insert_flow_attribute(&mut flow_json, "latest_nodal_run", latest.latest_nodal_run);
    flow_json.insert("workspace".to_owned(), Value::Object(workspace.to_array()?));
    flow_json.insert("owner".to_owned(), owner(&flow.owner_id).await?);
    let breadcrumb_folder = if ["workspace", "team"].contains(&flow.visibility.as_str()) {
        flow.workspace_folder_id.as_deref()
    } else {
        flow.folder_id.as_deref()
    };
    flow_json.insert(
        "folder".to_owned(),
        folder(flow.folder_id.as_deref(), breadcrumb_folder).await?,
    );
    flow_json.insert(
        "workspace_folder".to_owned(),
        folder(flow.workspace_folder_id.as_deref(), breadcrumb_folder).await?,
    );
    flow_json.insert("team".to_owned(), team(flow.team_id.as_deref()).await?);
    flow_json.insert("repository_link".to_owned(), repository_link(&flow.id).await?);
    flow_json.insert(
        "published_version".to_owned(),
        published_version.as_ref().map_or(
            Value::Null,
            |version| json!({ "id": version.id, "version": version.version }),
        ),
    );
    flow_json.insert("latest_run".to_owned(), latest.latest_run);

    let mut siblings = Flow::query()
        .filter(visibility::flows(&context))
        .filter(Flow::id.ne(&flow.id))
        .order_by(Flow::name);
    if ["workspace", "team"].contains(&flow.visibility.as_str()) {
        siblings = siblings
            .filter(match &flow.workspace_folder_id {
                Some(folder_id) => Flow::workspace_folder_id.eq(folder_id),
                None => Flow::workspace_folder_id.is_null(),
            })
            .filter(Flow::visibility.eq(&flow.visibility));
        if flow.visibility == "team" {
            siblings = siblings.filter(match &flow.team_id {
                Some(team_id) => Flow::team_id.eq(team_id),
                None => Flow::team_id.is_null(),
            });
        }
    } else {
        siblings = siblings
            .filter(match &flow.folder_id {
                Some(folder_id) => Flow::folder_id.eq(folder_id),
                None => Flow::folder_id.is_null(),
            })
            .filter(Flow::visibility.eq("owner"))
            .filter(Flow::owner_id.eq(&flow.owner_id));
    }
    let siblings: Vec<Value> = siblings
        .get()
        .await?
        .iter()
        .map(|sibling| Value::Object(flow_columns(sibling, &SIBLING_COLUMNS)))
        .collect();

    let resources = editor_resources::get(&flow, user, &context, &team_ids, can_edit).await?;
    let workspace_proxies: Vec<Value> = WorkspaceProxy::query()
        .filter(shared_use(
            &context,
            &SharedColumns::of("workspace_proxies")
                .scope("visibility")
                .always_visible("managed_by_env"),
        ))
        .order_by(WorkspaceProxy::label)
        .get()
        .await?
        .iter()
        .map(|proxy| {
            json!({
                "id": proxy.id,
                "label": proxy.label,
                "country_code": proxy.country_code,
                "group": proxy.group,
            })
        })
        .collect();

    let breadcrumbs = breadcrumbs::flow(&flow).await?;
    let can_manage_workspace_proxies = user.can(WorkspacePolicy::update, &workspace).await?;
    let personal_tree = tree::personal(&flow.workspace_id, user).await?;
    let workspace_tree = tree::workspace(&flow.workspace_id, user).await?;
    let team_trees = tree::teams(&flow.workspace_id, user, &team_ids).await?;

    let mut props = Props::new();
    props.insert("flow", Value::Object(flow_json));
    let (stats_flow, stats_user) = (flow.clone(), user.clone());
    props.insert(
        "stats",
        inertia::defer(async move || flow_run_projection::stats(&stats_flow, &stats_user, can_view_runs).await)
            .group("flow-runs"),
    );
    let (runs_flow, runs_user) = (flow.clone(), user.clone());
    props.insert(
        "runs",
        inertia::defer(async move || {
            flow_run_projection::history_runs(&runs_flow, &runs_user, can_view_runs, &filters).await
        })
        .group("flow-runs"),
    );
    props.insert("breadcrumbs", breadcrumbs);
    props.insert("siblingFlows", siblings);
    props.insert("canEdit", can_edit);
    props.insert("canManageWorkspaceProxies", can_manage_workspace_proxies);
    props.insert("workspaceProxies", workspace_proxies);
    for (key, value) in resources {
        props.insert(key, value);
    }
    props.insert("personalTree", personal_tree);
    props.insert("workspaceTree", workspace_tree);
    props.insert("teamTrees", team_trees);

    Ok(inertia::render("Flow/FlowEditor/FlowEditor", props))
}

/// Looks the flow's blueprint up in the library and backfills the input schema of flows created
/// before it was stored.
pub async fn library_state(flow: &mut Flow, user_id: Option<&str>, refresh: bool) -> laravel::Result<LibraryState> {
    let namespace = filled(flow.library_namespace.as_deref());
    let mut item = None;
    if let (Some(namespace), Some(reference)) = (namespace, filled(flow.library_reference.as_deref())) {
        let child = catalog::find_child(
            "flow",
            namespace,
            reference,
            refresh,
            Some(&flow.workspace_id),
            user_id,
            flow.library_external_key.as_deref(),
        )
        .await?;
        if let Some(LibraryChild::Flow(flow_item)) = child {
            item = Some(flow_item);
        }
    }
    let sha = item.as_ref().map(|item| item.item.source_sha.clone());

    if namespace.is_some() && flow.blueprint_input_definitions.is_none() {
        let source_sha = filled(flow.library_source_sha.as_deref());
        let schema_is_known = flow.flow_type == "code"
            || item
                .as_ref()
                .is_some_and(|item| source_sha.is_some_and(|sha| sha == item.item.source_sha));
        if schema_is_known {
            let definitions = serde_json::to_value(input_schemas::current_definitions(flow, item.as_ref()))?;
            db::table("flows")
                .filter(col("id").eq(&flow.id))
                .update(db::values! { blueprint_input_definitions: JsonText(definitions.clone()) })
                .await?;
            flow.blueprint_input_definitions = Some(definitions).into();
        }
    }

    let update_available = match (
        sha.as_deref().and_then(|sha| filled(Some(sha))),
        filled(flow.library_source_sha.as_deref()),
    ) {
        (Some(latest), Some(current)) => latest != current,
        _ => false,
    };

    Ok(LibraryState {
        item,
        latest_source_sha: sha,
        update_available,
    })
}

/// Whether the draft differs from the published snapshot (type, code, or nodal graph).
pub fn has_unpublished_changes(flow: &Flow, version: Option<&FlowVersion>) -> bool {
    let Some(version) = version else {
        return false;
    };

    version.flow_type != flow.flow_type
        || version.code.as_deref().unwrap_or_default() != flow.code.as_deref().unwrap_or_default()
        || (flow.flow_type == "nodal" && version.nodal_graph != flow.nodal_graph)
}

/// PHP truthiness of an optional string: neither empty nor `"0"`.
fn filled(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty() && *value != "0")
}

async fn owner(owner_id: &str) -> laravel::Result<Value> {
    Ok(User::query().filter(User::id.eq(owner_id)).first().await?.map_or(
        Value::Null,
        |user| json!({ "id": user.id, "name": user.name, "icon_url": null }),
    ))
}

/// The folder loaded with `FOLDER_COLUMNS`. The breadcrumbs walk the `breadcrumb_folder`'s
/// parents, which leaves the whole parent chain loaded on it.
async fn folder(folder_id: Option<&str>, breadcrumb_folder: Option<&str>) -> laravel::Result<Value> {
    let Some(folder_id) = folder_id else {
        return Ok(Value::Null);
    };
    let Some(folder) = Folder::query().filter(Folder::id.eq(folder_id)).first().await? else {
        return Ok(Value::Null);
    };
    let mut all = serialization::folder(&folder);
    let mut attributes: Map<String, Value> = FOLDER_COLUMNS
        .iter()
        .map(|column| ((*column).to_owned(), all.remove(*column).unwrap_or(Value::Null)))
        .collect();
    if breadcrumb_folder == Some(folder_id) {
        attributes.insert("parent".to_owned(), parent_chain(folder.parent_id.as_deref()).await?);
    }

    Ok(Value::Object(attributes))
}

async fn parent_chain(parent_id: Option<&str>) -> laravel::Result<Value> {
    let mut chain = Vec::new();
    let mut next = parent_id.map(str::to_owned);
    while let Some(id) = next.take() {
        let Some(parent) = Folder::query().filter(Folder::id.eq(&id)).first().await? else {
            break;
        };
        next = parent.parent_id.clone();
        chain.push(serialization::folder(&parent));
    }

    Ok(chain.into_iter().rev().fold(Value::Null, |parent, mut folder| {
        folder.insert("parent".to_owned(), parent);
        Value::Object(folder)
    }))
}

async fn team(team_id: Option<&str>) -> laravel::Result<Value> {
    let Some(team_id) = team_id else {
        return Ok(Value::Null);
    };

    Ok(WorkspaceTeam::query()
        .filter(WorkspaceTeam::id.eq(team_id))
        .first()
        .await?
        .map_or(Value::Null, |team| id_name(&team.id, &team.name)))
}

async fn repository_link(flow_id: &str) -> laravel::Result<Value> {
    let Some(link) = FlowRepositoryLink::query()
        .filter(FlowRepositoryLink::flow_id.eq(flow_id))
        .first()
        .await?
    else {
        return Ok(Value::Null);
    };
    let integration = match &link.integration_id {
        Some(id) => Integration::query().filter(Integration::id.eq(id)).first().await?,
        None => None,
    };
    let mut array = serialization::model(
        &link,
        &["flow", "integration"],
        &["last_synced_at", "created_at", "updated_at"],
    );
    array.insert(
        "integration".to_owned(),
        integration.map_or(Value::Null, |integration| Value::Object(integration.to_array())),
    );

    Ok(Value::Object(array))
}
