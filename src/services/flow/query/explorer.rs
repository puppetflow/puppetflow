use std::collections::HashMap;

use laravel::auth::Authorizable;
use laravel::db::{self, Builder, Condition, Expr, col};
use laravel::inertia::{self, Page, props};
use serde_json::{Map, Value, json};

use crate::models::{Flow, FlowAction, FlowTrigger, Folder, User};
use crate::proprietary::authorization::on_behalf::resolve_owner_or_fallback;
use crate::proprietary::authorization::{AuthorizationContext, visibility};
use crate::proprietary::policies::FolderPolicy;
use crate::services::explorer::{ExplorerFilters, access, ownership};
use crate::services::flow::query::{breadcrumbs, owner_roles, tree};
use crate::services::flow::serialization::{flow_columns, insert_flow_attribute, folder as folder_attributes};
use crate::services::runs::search::like;

const COLUMNS: [&str; 17] = [
    "id",
    "name",
    "description",
    "workspace_id",
    "folder_id",
    "workspace_folder_id",
    "owner_id",
    "is_published",
    "last_run_at",
    "updated_at",
    "visibility",
    "team_id",
    "icon_type",
    "icon_value",
    "icon_color",
    "icon_upload_path",
    "library_reference",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Relations {
    TeamOnly,
    Personal,
    Shared,
}

/// The flow explorer page: the flows and folders of the selected space or folder, and the trees
/// of every space the user may browse.
pub async fn render(filters: ExplorerFilters, workspace_id: &str, user: &User) -> laravel::Result<Page> {
    let context = AuthorizationContext::for_workspace(user, workspace_id).await?;
    let team_ids = access::visible_team_ids(&context, workspace_id).await?;
    let workspace_allowed = access::workspace_allowed(&context).await?;
    let search = filters.search.clone();
    let view = filters.view.clone();
    let everywhere = filters.everywhere;

    let current_folder = match &filters.folder_id {
        Some(folder_id) => Some(
            Folder::query()
                .filter(Folder::workspace_id.eq(workspace_id))
                .filter(Folder::id.eq(folder_id))
                .first()
                .await?
                .ok_or_else(|| laravel::abort(404))?,
        ),
        None => None,
    };
    if let Some(folder) = &current_folder
        && !user.can(FolderPolicy::view, folder).await?
    {
        return Err(laravel::abort(404));
    }
    let folder_id = current_folder.as_ref().map(|folder| folder.id.clone());

    let mut personal_owner = user.clone();
    if view != "workspace" {
        let mut requested_owner_id = current_folder
            .as_ref()
            .filter(|folder| !folder.is_shared)
            .and_then(|folder| folder.owner_id.clone());
        if requested_owner_id.is_none() {
            requested_owner_id = filters.owner_id.clone();
        }
        if let Some(owner_id) = &requested_owner_id
            && !ownership::is_workspace_member(workspace_id, owner_id).await?
        {
            return Err(laravel::abort(404));
        }
        personal_owner = resolve_owner_or_fallback(user, workspace_id, requested_owner_id.as_deref()).await?;
    }

    let mut flows = Flow::query().filter(visibility::flows(&context));
    let relations;
    let folders;
    if everywhere {
        relations = Relations::Shared;
        flows = flows.filter(search_condition(&search)?);
        folders = if view == "workspace" {
            workspace_folders(&context, user, &team_ids, folder_id.as_deref(), workspace_allowed).await?
        } else {
            personal_folders(&context, &personal_owner.id, folder_id.as_deref()).await?
        };
    } else if view == "workspace" {
        relations = Relations::Shared;
        flows = flows.filter(Flow::visibility.is_in(["workspace", "team"]));
        if let Some(folder_id) = &folder_id {
            flows = flows.filter(Flow::workspace_folder_id.eq(folder_id));
        } else if search.is_empty() {
            flows = flows.filter(Flow::workspace_folder_id.is_null());
        }
        if !search.is_empty() {
            flows = flows.filter(search_condition(&search)?);
        }
        folders = workspace_folders(&context, user, &team_ids, folder_id.as_deref(), workspace_allowed).await?;
    } else if view == "users" {
        relations = Relations::TeamOnly;
        flows = flows.filter(db::raw!("1 = 0"));
        folders = Vec::new();
    } else {
        relations = Relations::Personal;
        flows = flows
            .filter(Flow::visibility.is_in(access::owner_fallback_visibilities().await?))
            .filter(Flow::owner_id.eq(&personal_owner.id));
        if let Some(folder_id) = &folder_id {
            flows = flows.filter(Flow::folder_id.eq(folder_id));
        } else if search.is_empty() {
            flows = flows.filter(Flow::folder_id.is_null());
        }
        if !search.is_empty() {
            flows = flows.filter(search_condition(&search)?);
        }
        folders = personal_folders(&context, &personal_owner.id, folder_id.as_deref()).await?;
    }

    let paginated = flows
        .order_by(Flow::updated_at.desc())
        .paginate(20)
        .await?
        .with_query_string();
    let items = explorer_items(paginated.items(), relations).await?;
    let can_reuse_personal_page = view != "workspace"
        && view != "users"
        && !everywhere
        && personal_owner.id == user.id
        && folder_id.is_none()
        && search.is_empty()
        && paginated.current_page() == 1
        && paginated.total() <= paginated.per_page();

    let personal_tree = tree::personal(workspace_id, user).await?;
    let mut user_trees = tree::users(workspace_id, user).await?;
    let workspace_tree = tree::workspace(workspace_id, user).await?;
    let team_trees = tree::teams(workspace_id, user, &team_ids).await?;

    let mut items = items;
    let mut root_flows = if can_reuse_personal_page {
        let mut sorted = items.clone();
        sorted.sort_by(|left, right| name_of(left).cmp(name_of(right)));
        sorted
    } else {
        personal_root_flows(&context, user).await?
    };
    let mut workspace_root_flows = if workspace_allowed {
        workspace_root_flows(&context).await?
    } else {
        Vec::new()
    };

    let workspace_count = workspace_tree.len();
    let mut combined: Vec<Value> = workspace_tree.into_iter().chain(team_trees).collect();
    owner_roles::project_trees(
        workspace_id,
        &mut combined,
        &mut [&mut items, &mut root_flows, &mut workspace_root_flows],
    )
    .await?;
    let team_trees = combined.split_off(workspace_count);
    let workspace_tree = combined;
    owner_roles::project_trees(workspace_id, &mut user_trees, &mut []).await?;

    let mut items = items.into_iter();
    let paginated = paginated.map(|_| items.next().unwrap_or(Value::Null));
    let current_folder_value = match &current_folder {
        Some(folder) => current_folder_json(folder).await?,
        None => Value::Null,
    };
    let breadcrumbs = breadcrumbs::folders(current_folder.clone()).await?;
    let filters_payload = filters.to_payload(
        current_folder.as_ref().map(|folder| folder.id.as_str()),
        (personal_owner.id != user.id).then_some(personal_owner.id.as_str()),
        None,
    );

    Ok(inertia::render(
        "Flow/FlowExplorer/FlowExplorer",
        props! {
            "items" => paginated,
            "folders" => folders,
            "currentFolder" => current_folder_value,
            "breadcrumbs" => breadcrumbs,
            "folderTree" => personal_tree,
            "userTrees" => user_trees,
            "workspaceTree" => workspace_tree,
            "teamTrees" => team_trees,
            "rootItems" => root_flows,
            "workspaceRootItems" => workspace_root_flows,
            "filters" => filters_payload,
            "personalOwner" => json!({ "id": personal_owner.id, "name": personal_owner.name }),
        },
    ))
}

fn search_condition(search: &str) -> laravel::Result<Condition> {
    let driver = db::default_connection()?.driver();
    let pattern = format!("%{search}%");

    Ok(db::any([
        like(driver, Expr::from(col("flows.name")), pattern.clone()),
        like(driver, Expr::from(col("flows.description")), pattern.clone()),
        like(driver, Expr::from(col("flows.id")), pattern),
    ]))
}

async fn explorer_items(flows: &[Flow], relations: Relations) -> laravel::Result<Vec<Value>> {
    if flows.is_empty() {
        return Ok(Vec::new());
    }

    let flow_ids: Vec<String> = flows.iter().map(|flow| flow.id.clone()).collect();
    let trigger_counts = counts(
        FlowTrigger::query()
            .filter(FlowTrigger::flow_id.is_in(&flow_ids))
            .pluck(FlowTrigger::flow_id)
            .await?,
    );
    let action_counts = counts(
        FlowAction::query()
            .filter(FlowAction::flow_id.is_in(&flow_ids))
            .pluck(FlowAction::flow_id)
            .await?,
    );
    let owner_ids: Vec<String> = flows.iter().map(|flow| flow.owner_id.clone()).collect();
    let owners: HashMap<String, String> = User::query()
        .filter(User::id.is_in(&owner_ids))
        .get()
        .await?
        .into_iter()
        .map(|owner| (owner.id, owner.name))
        .collect();
    let folder_ids: Vec<String> = flows
        .iter()
        .flat_map(|flow| [flow.folder_id.clone(), flow.workspace_folder_id.clone()])
        .flatten()
        .collect();
    let folders: HashMap<String, Folder> = Folder::query()
        .filter(Folder::id.is_in(&folder_ids))
        .get()
        .await?
        .into_iter()
        .map(|folder| (folder.id.clone(), folder))
        .collect();

    Ok(flows
        .iter()
        .map(|flow| {
            let mut item = flow_columns(flow, &COLUMNS);
            insert_flow_attribute(
                &mut item,
                "triggers_count",
                json!(trigger_counts.get(&flow.id).unwrap_or(&0)),
            );
            insert_flow_attribute(
                &mut item,
                "actions_count",
                json!(action_counts.get(&flow.id).unwrap_or(&0)),
            );
            item.insert(
                "team".to_owned(),
                flow.team_id
                    .as_ref()
                    .map_or(Value::Null, |team_id| json!({ "id": team_id })),
            );
            if relations != Relations::TeamOnly {
                item.insert(
                    "owner".to_owned(),
                    owners
                        .get(&flow.owner_id)
                        .map_or(Value::Null, |name| {
                            json!({ "id": flow.owner_id, "name": name, "icon_url": null })
                        }),
                );
                item.insert(
                    "folder".to_owned(),
                    flow.folder_id
                        .as_ref()
                        .and_then(|id| folders.get(id))
                        .map_or(Value::Null, |folder| json!({ "id": folder.id, "name": folder.name })),
                );
                item.insert(
                    "workspace_folder".to_owned(),
                    flow.workspace_folder_id
                        .as_ref()
                        .and_then(|id| folders.get(id))
                        .map_or(Value::Null, |folder| {
                            let mut summary =
                                json!({ "id": folder.id, "name": folder.name, "team_id": folder.team_id });
                            if relations == Relations::Shared {
                                summary["team"] = folder
                                    .team_id
                                    .as_ref()
                                    .map_or(Value::Null, |team_id| json!({ "id": team_id }));
                            }
                            summary
                        }),
                );
            }

            Value::Object(item)
        })
        .collect())
}

fn counts(flow_ids: Vec<String>) -> HashMap<String, i64> {
    let mut counts = HashMap::new();
    for flow_id in flow_ids {
        *counts.entry(flow_id).or_insert(0) += 1;
    }

    counts
}

async fn personal_folders(
    context: &AuthorizationContext,
    owner_id: &str,
    parent_id: Option<&str>,
) -> laravel::Result<Vec<Value>> {
    let folders = Folder::query()
        .filter(visibility::folders(context))
        .filter(Folder::is_shared.eq(false))
        .filter(Folder::owner_id.eq(owner_id))
        .filter(match parent_id {
            Some(parent_id) => Folder::parent_id.eq(parent_id),
            None => Folder::parent_id.is_null(),
        })
        .order_by(Folder::sort_order)
        .get()
        .await?;

    Ok(folders.iter().map(|folder| folder_json(folder, None)).collect())
}

async fn workspace_folders(
    context: &AuthorizationContext,
    user: &User,
    team_ids: &[String],
    folder_id: Option<&str>,
    workspace_allowed: bool,
) -> laravel::Result<Vec<Value>> {
    if let Some(folder_id) = folder_id {
        let folder = Folder::query()
            .filter(visibility::folders(context))
            .filter(Folder::id.eq(folder_id))
            .first()
            .await?;
        if let Some(folder) = folder
            && let Some(team_id) = &folder.team_id
        {
            if !user.can(FolderPolicy::view, &folder).await? {
                return Ok(Vec::new());
            }
            let children = shared_children(context, folder_id)
                .filter(Folder::team_id.eq(team_id))
                .order_by(Folder::sort_order)
                .get()
                .await?;
            return Ok(children.iter().map(|folder| folder_json(folder, None)).collect());
        }

        if !workspace_allowed {
            return Ok(Vec::new());
        }
        let children = shared_children(context, folder_id)
            .filter(Folder::team_id.is_null())
            .order_by(Folder::sort_order)
            .get()
            .await?;
        return with_owners(&children).await;
    }

    let workspace = if workspace_allowed {
        let folders = Folder::query()
            .filter(visibility::folders(context))
            .filter(Folder::is_shared.eq(true))
            .filter(Folder::team_id.is_null())
            .filter(Folder::parent_id.is_null())
            .order_by(Folder::sort_order)
            .get()
            .await?;
        with_owners(&folders).await?
    } else {
        Vec::new()
    };
    let teams = Folder::query()
        .filter(visibility::folders(context))
        .filter(Folder::is_shared.eq(true))
        .filter(Folder::team_id.is_not_null())
        .filter(Folder::team_id.is_in(team_ids))
        .filter(Folder::parent_id.is_null())
        .order_by(Folder::name)
        .get()
        .await?;

    Ok(teams
        .iter()
        .map(|folder| folder_json(folder, None))
        .chain(workspace)
        .collect())
}

fn shared_children(context: &AuthorizationContext, parent_id: &str) -> Builder<Folder> {
    Folder::query()
        .filter(visibility::folders(context))
        .filter(Folder::is_shared.eq(true))
        .filter(Folder::parent_id.eq(parent_id))
}

async fn with_owners(folders: &[Folder]) -> laravel::Result<Vec<Value>> {
    let owner_ids: Vec<String> = folders.iter().filter_map(|folder| folder.owner_id.clone()).collect();
    let owners: HashMap<String, User> = User::query()
        .filter(User::id.is_in(&owner_ids))
        .get()
        .await?
        .into_iter()
        .map(|owner| (owner.id.clone(), owner))
        .collect();

    Ok(folders
        .iter()
        .map(|folder| {
            let owner = folder.owner_id.as_ref().and_then(|id| owners.get(id));
            folder_json(folder, Some(owner))
        })
        .collect())
}

/// A folder with its `team` (`{id}`), and its `owner` (`{id, name}`) when loaded.
fn folder_json(folder: &Folder, owner: Option<Option<&User>>) -> Value {
    let mut attributes = folder_attributes(folder);
    attributes.insert(
        "team".to_owned(),
        folder
            .team_id
            .as_ref()
            .map_or(Value::Null, |team_id| json!({ "id": team_id })),
    );
    if let Some(owner) = owner {
        attributes.insert(
            "owner".to_owned(),
            owner.map_or(Value::Null, |owner| json!({ "id": owner.id, "name": owner.name })),
        );
    }

    Value::Object(attributes)
}

async fn current_folder_json(folder: &Folder) -> laravel::Result<Value> {
    let owner = match &folder.owner_id {
        Some(owner_id) => User::find(owner_id).await?,
        None => None,
    };
    let mut attributes: Map<String, Value> = folder_attributes(folder);
    attributes.insert(
        "owner".to_owned(),
        owner.map_or(Value::Null, |owner| json!({ "id": owner.id, "name": owner.name })),
    );
    attributes.insert(
        "team".to_owned(),
        folder
            .team_id
            .as_ref()
            .map_or(Value::Null, |team_id| json!({ "id": team_id })),
    );

    Ok(Value::Object(attributes))
}

async fn personal_root_flows(context: &AuthorizationContext, user: &User) -> laravel::Result<Vec<Value>> {
    let flows = Flow::query()
        .filter(visibility::flows(context))
        .filter(Flow::visibility.is_in(access::owner_fallback_visibilities().await?))
        .filter(Flow::owner_id.eq(&user.id))
        .filter(Flow::folder_id.is_null())
        .order_by(Flow::name)
        .get()
        .await?;

    Ok(flows
        .iter()
        .map(|flow| Value::Object(flow_columns(flow, &tree::FLOW_COLUMNS)))
        .collect())
}

async fn workspace_root_flows(context: &AuthorizationContext) -> laravel::Result<Vec<Value>> {
    let flows = Flow::query()
        .filter(visibility::flows(context))
        .filter(Flow::visibility.eq("workspace"))
        .filter(Flow::workspace_folder_id.is_null())
        .order_by(Flow::name)
        .get()
        .await?;

    Ok(flows
        .iter()
        .map(|flow| Value::Object(flow_columns(flow, &tree::FLOW_COLUMNS)))
        .collect())
}

fn name_of(item: &Value) -> &str {
    item.get("name").and_then(Value::as_str).unwrap_or_default()
}
