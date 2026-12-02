use std::collections::HashSet;

use serde_json::{Map, Value, json};

use crate::models::{Flow, Folder, User};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility;
use crate::proprietary::models::WorkspaceTeam;
use crate::services::explorer::{ExplorerFolder, access, build_tree, group_items};
use crate::services::flow::serialization::flow_columns;

pub const FLOW_COLUMNS: [&str; 12] = [
    "id",
    "name",
    "visibility",
    "folder_id",
    "workspace_folder_id",
    "owner_id",
    "team_id",
    "icon_type",
    "icon_value",
    "icon_color",
    "icon_upload_path",
    "library_reference",
];

/// A folder of a tree, with `team_id` only when the tree query selects it.
struct TreeFolder {
    id: String,
    name: String,
    parent_id: Option<String>,
    team_id: Option<String>,
    owner_name: Option<String>,
}

impl ExplorerFolder for TreeFolder {
    fn id(&self) -> &str {
        &self.id
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn parent_id(&self) -> Option<&str> {
        self.parent_id.as_deref()
    }

    fn team_id(&self) -> Option<&str> {
        self.team_id.as_deref()
    }
}

impl TreeFolder {
    fn of(folder: &Folder, with_team: bool) -> Self {
        Self {
            id: folder.id.clone(),
            name: folder.name.clone(),
            parent_id: folder.parent_id.clone(),
            team_id: if with_team { folder.team_id.clone() } else { None },
            owner_name: None,
        }
    }
}

/// The personal folders of `user` with their flows.
pub async fn personal(workspace_id: &str, user: &User) -> laravel::Result<Vec<Value>> {
    let context = AuthorizationContext::for_workspace(user, workspace_id).await?;
    let folders = Folder::query()
        .filter(visibility::folders(&context))
        .filter(Folder::is_shared.eq(false))
        .filter(Folder::owner_id.eq(&user.id))
        .order_by(Folder::sort_order)
        .get()
        .await?;
    if folders.is_empty() {
        return Ok(Vec::new());
    }

    let folder_ids: Vec<String> = folders.iter().map(|folder| folder.id.clone()).collect();
    let flows = Flow::query()
        .filter(visibility::flows(&context))
        .filter(Flow::visibility.is_in(access::owner_fallback_visibilities().await?))
        .filter(Flow::owner_id.eq(&user.id))
        .filter(Flow::folder_id.is_in(&folder_ids))
        .order_by(Flow::name)
        .get()
        .await?;
    let folders: Vec<TreeFolder> = folders.iter().map(|folder| TreeFolder::of(folder, false)).collect();

    Ok(tree(&folders, &flows, |flow| flow.folder_id.clone(), false, None))
}

/// For instance admins, the personal spaces of the other members, one entry per owner.
pub async fn users(workspace_id: &str, user: &User) -> laravel::Result<Vec<Value>> {
    let context = AuthorizationContext::for_workspace(user, workspace_id).await?;
    if !context.is_instance_admin() {
        return Ok(Vec::new());
    }

    let folders = Folder::query()
        .filter(visibility::folders(&context))
        .filter(Folder::is_shared.eq(false))
        .filter(Folder::owner_id.ne(&user.id))
        .order_by(Folder::sort_order)
        .get()
        .await?;
    let flows = Flow::query()
        .filter(visibility::flows(&context))
        .filter(Flow::visibility.is_in(access::owner_fallback_visibilities().await?))
        .filter(Flow::owner_id.ne(&user.id))
        .order_by(Flow::name)
        .get()
        .await?;

    let mut owner_ids: Vec<String> = folders
        .iter()
        .filter_map(|folder| folder.owner_id.clone())
        .chain(flows.iter().map(|flow| flow.owner_id.clone()))
        .filter(|id| !id.is_empty())
        .collect();
    owner_ids.sort();
    owner_ids.dedup();
    let owners = User::query()
        .filter(User::id.is_in(&owner_ids))
        .order_by(User::name)
        .get()
        .await?;

    Ok(owners
        .iter()
        .map(|owner| {
            let owner_folders: Vec<TreeFolder> = folders
                .iter()
                .filter(|folder| folder.owner_id.as_deref() == Some(owner.id.as_str()))
                .map(|folder| TreeFolder::of(folder, false))
                .collect();
            let folder_ids: HashSet<&str> = owner_folders.iter().map(|folder| folder.id.as_str()).collect();
            let owner_flows: Vec<&Flow> = flows.iter().filter(|flow| flow.owner_id == owner.id).collect();
            let folder_flows: Vec<&Flow> = owner_flows
                .iter()
                .copied()
                .filter(|flow| flow.folder_id.as_deref().is_some_and(|id| folder_ids.contains(id)))
                .collect();
            let root_flows: Vec<Value> = owner_flows
                .iter()
                .filter(|flow| flow.folder_id.is_none())
                .map(|flow| item(flow))
                .collect();

            json!({
                "id": owner.id,
                "name": owner.name,
                "tree": tree_of_refs(&owner_folders, &folder_flows, |flow| flow.folder_id.clone(), false, None),
                "rootItems": root_flows,
            })
        })
        .collect())
}

/// The shared workspace folders with their flows, each folder carrying its owner's name.
pub async fn workspace(workspace_id: &str, user: &User) -> laravel::Result<Vec<Value>> {
    let context = AuthorizationContext::for_workspace(user, workspace_id).await?;
    let folders = Folder::query()
        .filter(visibility::folders(&context))
        .filter(Folder::is_shared.eq(true))
        .filter(Folder::team_id.is_null())
        .order_by(Folder::sort_order)
        .get()
        .await?;
    if folders.is_empty() {
        return Ok(Vec::new());
    }

    let owner_ids: Vec<String> = folders.iter().filter_map(|folder| folder.owner_id.clone()).collect();
    let owners = User::query().filter(User::id.is_in(&owner_ids)).get().await?;
    let folder_ids: Vec<String> = folders.iter().map(|folder| folder.id.clone()).collect();
    let flows = Flow::query()
        .filter(visibility::flows(&context))
        .filter(Flow::visibility.eq("workspace"))
        .filter(Flow::workspace_folder_id.is_in(&folder_ids))
        .order_by(Flow::name)
        .get()
        .await?;
    let folders: Vec<TreeFolder> = folders
        .iter()
        .map(|folder| TreeFolder {
            owner_name: folder
                .owner_id
                .as_deref()
                .and_then(|owner_id| owners.iter().find(|owner| owner.id == owner_id))
                .map(|owner| owner.name.clone()),
            ..TreeFolder::of(folder, false)
        })
        .collect();

    Ok(tree(
        &folders,
        &flows,
        |flow| flow.workspace_folder_id.clone(),
        true,
        None,
    ))
}

/// One entry per visible team: its root folder, its folder tree and its flows outside subfolders.
pub async fn teams(workspace_id: &str, user: &User, team_ids: &[String]) -> laravel::Result<Vec<Value>> {
    if team_ids.is_empty() {
        return Ok(Vec::new());
    }

    let context = AuthorizationContext::for_workspace(user, workspace_id).await?;
    let teams = WorkspaceTeam::query()
        .filter(WorkspaceTeam::workspace_id.eq(workspace_id))
        .filter(WorkspaceTeam::id.is_in(team_ids))
        .get()
        .await?;
    let visible_team_ids: Vec<String> = teams.iter().map(|team| team.id.clone()).collect();
    let folders = Folder::query()
        .filter(visibility::folders(&context))
        .filter(Folder::is_shared.eq(true))
        .filter(Folder::team_id.is_in(&visible_team_ids))
        .order_by(Folder::sort_order)
        .get()
        .await?;
    let flows = Flow::query()
        .filter(visibility::flows(&context))
        .filter(Flow::visibility.eq("team"))
        .filter(Flow::team_id.is_in(&visible_team_ids))
        .order_by(Flow::name)
        .get()
        .await?;

    Ok(teams
        .iter()
        .map(|team| {
            let team_folders: Vec<TreeFolder> = folders
                .iter()
                .filter(|folder| folder.team_id.as_deref() == Some(team.id.as_str()))
                .map(|folder| TreeFolder::of(folder, true))
                .collect();
            let folder_ids: HashSet<&str> = team_folders.iter().map(|folder| folder.id.as_str()).collect();
            let root = team_folders.iter().find(|folder| folder.parent_id.is_none());
            let team_flows: Vec<&Flow> = flows
                .iter()
                .filter(|flow| {
                    flow.team_id.as_deref() == Some(team.id.as_str())
                        && flow
                            .workspace_folder_id
                            .as_deref()
                            .is_some_and(|id| folder_ids.contains(id))
                })
                .collect();
            let root_flows: Vec<Value> = flows
                .iter()
                .filter(|flow| {
                    flow.team_id.as_deref() == Some(team.id.as_str())
                        && (flow.workspace_folder_id.is_none()
                            || root.is_some_and(|root| flow.workspace_folder_id.as_deref() == Some(root.id.as_str())))
                })
                .map(item)
                .collect();

            json!({
                "id": team.id,
                "name": team.name,
                "root_folder_id": root.map(|root| root.id.clone()),
                "tree": match root {
                    Some(root) => tree_of_refs(
                        &team_folders,
                        &team_flows,
                        |flow| flow.workspace_folder_id.clone(),
                        false,
                        Some(&root.id),
                    ),
                    None => Vec::new(),
                },
                "rootItems": root_flows,
            })
        })
        .collect())
}

/// A flow of a tree, with the columns the tree queries select.
pub fn item(flow: &Flow) -> Value {
    let attributes = flow_columns(flow, &FLOW_COLUMNS);
    let mut item = Map::new();
    for key in [
        "id",
        "name",
        "visibility",
        "folder_id",
        "workspace_folder_id",
        "owner_id",
        "team_id",
        "icon_type",
        "icon_value",
        "icon_color",
        "icon_url",
    ] {
        item.insert(key.to_owned(), attributes.get(key).cloned().unwrap_or(Value::Null));
    }

    Value::Object(item)
}

fn tree(
    folders: &[TreeFolder],
    flows: &[Flow],
    folder_key: impl Fn(&Flow) -> Option<String>,
    include_owner: bool,
    start_parent: Option<&str>,
) -> Vec<Value> {
    let flows: Vec<&Flow> = flows.iter().collect();

    tree_of_refs(folders, &flows, folder_key, include_owner, start_parent)
}

fn tree_of_refs(
    folders: &[TreeFolder],
    flows: &[&Flow],
    folder_key: impl Fn(&Flow) -> Option<String>,
    include_owner: bool,
    start_parent: Option<&str>,
) -> Vec<Value> {
    let grouped = group_items(flows.iter().copied(), |flow| folder_key(flow), item);
    let owner = |folder: &TreeFolder| Map::from_iter([("owner_name".to_owned(), json!(folder.owner_name))]);

    build_tree(
        folders,
        &grouped,
        start_parent,
        if include_owner { Some(&owner) } else { None },
    )
}
