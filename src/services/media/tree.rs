use std::collections::HashMap;

use laravel::db::Builder;
use serde_json::{Map, Value, json};

use crate::models::{MediaAsset, MediaFolder, User};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{self, SharedColumns};
use crate::proprietary::models::WorkspaceTeam;
use crate::services::explorer::{ExplorerFolder, access, build_tree, group_items};
use crate::services::media::projector;

impl ExplorerFolder for MediaFolder {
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

impl MediaFolder {
    pub fn personal(query: Builder<Self>) -> Builder<Self> {
        query
            .filter(Self::visibility.eq("owner"))
            .filter(Self::team_id.is_null())
    }

    pub fn workspace_scope(query: Builder<Self>) -> Builder<Self> {
        query
            .filter(Self::visibility.eq("workspace"))
            .filter(Self::team_id.is_null())
    }

    /// The folder contract shared with flow folders, with the owner when `owner_name` is known.
    pub fn to_explorer_folder(&self, owner_name: Option<&str>) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "parent_id": self.parent_id,
            "sort_order": self.sort_order,
            "is_shared": self.visibility != "owner",
            "visibility": self.visibility,
            "team_id": self.team_id,
            "owner_id": self.user_id,
            "owner": owner_name.map(|name| json!({ "id": self.user_id, "name": name })),
        })
    }
}

/// The actor's personal folder tree.
pub async fn personal(workspace_id: &str, user: &User) -> laravel::Result<Vec<Value>> {
    let context = AuthorizationContext::for_workspace(user, workspace_id).await?;
    let folders = folders(&context)
        .scope(MediaFolder::personal)
        .filter(MediaFolder::user_id.eq(&user.id))
        .get()
        .await?;
    if folders.is_empty() {
        return Ok(Vec::new());
    }

    let folder_ids: Vec<&str> = folders.iter().map(|folder| folder.id.as_str()).collect();
    let assets = assets(&context)
        .filter(MediaAsset::visibility.is_in(access::owner_fallback_visibilities().await?))
        .filter(MediaAsset::user_id.eq(&user.id))
        .filter(MediaAsset::folder_id.is_in(folder_ids))
        .get()
        .await?;

    Ok(tree(&folders, assets, None))
}

/// The personal spaces of the other members, for instance admins only.
pub async fn users(workspace_id: &str, user: &User) -> laravel::Result<Vec<Value>> {
    let context = AuthorizationContext::for_workspace(user, workspace_id).await?;
    if !context.is_instance_admin() {
        return Ok(Vec::new());
    }

    let folders = folders(&context)
        .scope(MediaFolder::personal)
        .filter(MediaFolder::user_id.ne(&user.id))
        .get()
        .await?;
    let assets = assets(&context)
        .filter(MediaAsset::visibility.is_in(access::owner_fallback_visibilities().await?))
        .filter(MediaAsset::user_id.ne(&user.id))
        .get()
        .await?;

    let mut owner_ids: Vec<&str> = folders
        .iter()
        .map(|folder| folder.user_id.as_str())
        .chain(assets.iter().map(|asset| asset.user_id.as_str()))
        .filter(|id| !id.is_empty())
        .collect();
    owner_ids.sort_unstable();
    owner_ids.dedup();
    let owners = User::query()
        .filter(User::id.is_in(owner_ids))
        .order_by(User::name.asc())
        .get()
        .await?;

    Ok(owners
        .into_iter()
        .map(|owner| {
            let owner_folders: Vec<MediaFolder> = folders
                .iter()
                .filter(|folder| folder.user_id == owner.id)
                .cloned()
                .collect();
            let (in_folders, at_root): (Vec<MediaAsset>, Vec<MediaAsset>) = assets
                .iter()
                .filter(|asset| asset.user_id == owner.id)
                .cloned()
                .partition(|asset| asset.folder_id.is_some());
            let in_owner_folders = in_folders
                .into_iter()
                .filter(|asset| {
                    owner_folders
                        .iter()
                        .any(|folder| asset.folder_id.as_deref() == Some(folder.id.as_str()))
                })
                .collect();

            json!({
                "id": owner.id,
                "name": owner.name,
                "tree": tree(&owner_folders, in_owner_folders, None),
                "rootItems": items(&at_root),
            })
        })
        .collect())
}

/// The folders shared with the whole workspace.
pub async fn workspace(workspace_id: &str, user: &User) -> laravel::Result<Vec<Value>> {
    let context = AuthorizationContext::for_workspace(user, workspace_id).await?;
    let folders = folders(&context).scope(MediaFolder::workspace_scope).get().await?;
    if folders.is_empty() {
        return Ok(Vec::new());
    }

    let folder_ids: Vec<&str> = folders.iter().map(|folder| folder.id.as_str()).collect();
    let assets = assets(&context)
        .filter(MediaAsset::visibility.eq("workspace"))
        .filter(MediaAsset::folder_id.is_in(folder_ids))
        .get()
        .await?;
    let owner_names = owner_names(&folders).await?;
    let extra =
        |folder: &MediaFolder| Map::from_iter([("owner_name".to_owned(), json!(owner_names.get(&folder.user_id)))]);

    Ok(tree(&folders, assets, Some(&extra)))
}

/// One tree per team. Media folders have no team root folder: every top-level folder of the team
/// scope is a root, and `root_folder_id` is `null`.
pub async fn teams(workspace_id: &str, user: &User, team_ids: &[String]) -> laravel::Result<Vec<Value>> {
    if team_ids.is_empty() {
        return Ok(Vec::new());
    }

    let context = AuthorizationContext::for_workspace(user, workspace_id).await?;
    let teams = WorkspaceTeam::query()
        .filter(WorkspaceTeam::workspace_id.eq(workspace_id))
        .filter(WorkspaceTeam::id.is_in(team_ids))
        .order_by(WorkspaceTeam::name.asc())
        .get()
        .await?;
    let ids: Vec<&str> = teams.iter().map(|team| team.id.as_str()).collect();
    let folders = folders(&context)
        .filter(MediaFolder::visibility.eq("team"))
        .filter(MediaFolder::team_id.is_in(ids.clone()))
        .get()
        .await?;
    let assets = assets(&context)
        .filter(MediaAsset::visibility.eq("team"))
        .filter(MediaAsset::team_id.is_in(ids))
        .get()
        .await?;

    Ok(teams
        .into_iter()
        .map(|team| {
            let team_folders: Vec<MediaFolder> = folders
                .iter()
                .filter(|folder| folder.team_id.as_deref() == Some(team.id.as_str()))
                .cloned()
                .collect();
            let (in_folders, at_root): (Vec<MediaAsset>, Vec<MediaAsset>) = assets
                .iter()
                .filter(|asset| asset.team_id.as_deref() == Some(team.id.as_str()))
                .cloned()
                .partition(|asset| asset.folder_id.is_some());

            json!({
                "id": team.id,
                "name": team.name,
                "root_folder_id": null,
                "tree": tree(&team_folders, in_folders, None),
                "rootItems": items(&at_root),
            })
        })
        .collect())
}

/// The folders the actor may see, ordered for display.
pub fn folders(context: &AuthorizationContext) -> Builder<MediaFolder> {
    MediaFolder::query()
        .filter(visibility::shared_view(
            context,
            &SharedColumns::of("media_folders").scope("visibility"),
        ))
        .order_by(MediaFolder::sort_order.asc())
        .order_by(MediaFolder::name.asc())
}

/// The assets the actor may see, unordered.
pub fn visible_assets(context: &AuthorizationContext) -> Builder<MediaAsset> {
    MediaAsset::query().filter(visibility::shared_view(
        context,
        &SharedColumns::of("media_assets").scope("visibility"),
    ))
}

/// The assets the actor may see with their upload, ordered by name.
pub fn assets(context: &AuthorizationContext) -> Builder<MediaAsset> {
    visible_assets(context)
        .with(MediaAsset::stored_upload)
        .order_by(MediaAsset::name.asc())
}

pub fn items(assets: &[MediaAsset]) -> Vec<Value> {
    assets.iter().map(projector::compact).collect()
}

fn tree(
    folders: &[MediaFolder],
    assets: Vec<MediaAsset>,
    extra: Option<&dyn Fn(&MediaFolder) -> Map<String, Value>>,
) -> Vec<Value> {
    let grouped = group_items(
        assets,
        |asset| asset.folder_id.clone(),
        |asset| projector::compact(&asset),
    );
    let node_extra = |folder: &MediaFolder| {
        let mut node = Map::from_iter([
            ("owner_id".to_owned(), json!(folder.user_id)),
            ("is_shared".to_owned(), json!(folder.visibility != "owner")),
            ("visibility".to_owned(), json!(folder.visibility)),
        ]);
        if let Some(extra) = extra {
            node.extend(extra(folder));
        }

        node
    };

    build_tree(folders, &grouped, None, Some(&node_extra))
}

/// The names of folder owners, for [`MediaFolder::to_explorer_folder`].
pub async fn owner_names(folders: &[MediaFolder]) -> laravel::Result<HashMap<String, String>> {
    let mut ids: Vec<&str> = folders.iter().map(|folder| folder.user_id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }

    let users = User::query().filter(User::id.is_in(ids)).get().await?;

    Ok(users.into_iter().map(|user| (user.id, user.name)).collect())
}
