use laravel::db;
use laravel::model::update;
use laravel::prelude::*;
use serde_json::Value;

use crate::models::{MediaAsset, MediaFolder, User};
use crate::proprietary::authorization::{assignment, on_behalf};
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::policies::{MediaAssetPolicy, MediaFolderPolicy};
use crate::proprietary::services::feature_flags;
use crate::services::explorer::ownership;
use crate::services::media::location::MediaLocation;
use crate::support::json_column::{self, JsonText};

const SCOPE_MISMATCH: &str = "Visibility must be changed when moving to a folder with a different scope.";
const TEAM_REQUIRED: &str = "A team is required for team media.";

/// Where the explorer asks to create a folder or upload files.
#[derive(Clone, Debug, Default)]
pub struct LocationInput {
    pub folder_id: Option<String>,
    pub team_id: Option<String>,
    pub visibility: Option<String>,
    pub is_shared: bool,
    pub owner_id: Option<String>,
}

/// The metadata and placement changes of an asset. `None` keeps the current value.
#[derive(Clone, Debug, Default)]
pub struct AssetChanges {
    pub name: Option<String>,
    pub description: Option<Option<String>>,
    pub alt_text: Option<Option<String>>,
    pub tags: Option<Vec<String>>,
    pub visibility: Option<String>,
    pub team_id: Option<Option<String>>,
    pub user_id: Option<String>,
    pub folder_id: Option<Option<String>>,
}

/// The changes of a folder. `None` keeps the current value.
#[derive(Clone, Debug, Default)]
pub struct FolderChanges {
    pub name: Option<String>,
    pub sort_order: Option<i32>,
    pub parent_id: Option<Option<String>>,
    pub visibility: Option<String>,
    pub team_id: Option<Option<String>>,
    pub user_id: Option<String>,
}

/// The explorer's move payload: `folder_id` for the personal space, or `workspace_folder_id`,
/// `scope` and `team_id` for shared spaces.
#[derive(Clone, Debug, Default)]
pub struct AssetMove {
    pub folder_id: Option<String>,
    pub workspace_folder_id: Option<String>,
    pub scope: Option<String>,
    pub team_id: Option<String>,
    pub owner_id: Option<String>,
}

/// The location of a new folder or upload: a parent folder, a team, the shared workspace, a member
/// the actor acts for, or the actor's personal space.
pub async fn resolve_location(
    actor: &User,
    workspace_id: &str,
    input: &LocationInput,
) -> laravel::Result<MediaLocation> {
    if let Some(folder) = folder(actor, workspace_id, input.folder_id.as_deref()).await? {
        return Ok(MediaLocation::from_folder(&folder));
    }

    let team_id = input.team_id.as_deref().filter(|team_id| !team_id.is_empty());
    let visibility = input.visibility.as_deref();
    if team_id.is_some() || visibility == Some("team") {
        let scopes = feature_flags::allowed_scopes("owner").await?;
        if !scopes.iter().any(|scope| scope == "team") {
            return Err(laravel::abort_with(422, "Team media is not available."));
        }
        let Some(team_id) = team_id else {
            return Err(laravel::abort_with(422, TEAM_REQUIRED));
        };
        let team = WorkspaceTeam::query()
            .filter(WorkspaceTeam::workspace_id.eq(workspace_id))
            .filter(WorkspaceTeam::id.eq(team_id))
            .first_or_fail()
            .await?;
        assignment::validate(workspace_id, &actor.id, "team", Some(&team.id), None, None).await?;

        return Ok(MediaLocation::new(&actor.id, "team", Some(team.id), None));
    }

    if input.is_shared || visibility == Some("workspace") {
        let scopes = feature_flags::allowed_scopes("owner").await?;
        if !scopes.iter().any(|scope| scope == "workspace") {
            return Err(laravel::abort_with(422, "Workspace media is not available."));
        }
        assignment::validate(workspace_id, &actor.id, "workspace", None, None, None).await?;

        return Ok(MediaLocation::new(&actor.id, "workspace", None, None));
    }

    if let Some(owner_id) = input
        .owner_id
        .as_deref()
        .filter(|owner_id| !owner_id.is_empty() && *owner_id != actor.id)
    {
        if !ownership::is_workspace_member(workspace_id, owner_id).await? {
            return Err(laravel::abort(404));
        }
        let owner = on_behalf::resolve_owner_or_fail(actor, workspace_id, owner_id).await?;

        return Ok(MediaLocation::new(owner.id, "owner", None, None));
    }

    Ok(MediaLocation::new(&actor.id, "owner", None, None))
}

pub async fn update_asset(actor: &User, asset: &mut MediaAsset, changes: AssetChanges) -> laravel::Result<()> {
    let folder = match &changes.folder_id {
        Some(folder_id) => folder(actor, &asset.workspace_id, folder_id.as_deref()).await?,
        None => None,
    };
    let target = match folder {
        Some(folder) => MediaLocation::from_folder(&folder),
        None => {
            let visibility = changes.visibility.clone().unwrap_or_else(|| asset.visibility.clone());
            let team_id = if visibility == "team" {
                changes.team_id.clone().flatten().or_else(|| asset.team_id.clone())
            } else {
                None
            };
            let folder_id = if changes.folder_id.is_some() {
                None
            } else {
                asset.folder_id.clone()
            };

            MediaLocation::new(
                changes.user_id.clone().unwrap_or_else(|| asset.user_id.clone()),
                visibility,
                team_id,
                folder_id,
            )
        }
    };

    place_asset(actor, asset, &target, true, Some(&changes)).await
}

pub async fn update_folder(actor: &User, folder: &mut MediaFolder, changes: FolderChanges) -> laravel::Result<()> {
    if let Some(parent_id) = &changes.parent_id {
        move_folder(actor, folder, parent_id.as_deref(), None, None, None, true).await?;
    } else {
        let visibility = changes.visibility.clone().unwrap_or_else(|| folder.visibility.clone());
        let team_id = if visibility == "team" {
            changes.team_id.clone().flatten().or_else(|| folder.team_id.clone())
        } else {
            None
        };
        let target = MediaLocation::new(
            changes.user_id.clone().unwrap_or_else(|| folder.user_id.clone()),
            visibility,
            team_id,
            None,
        );
        if !target.matches_folder(folder) {
            place_folder(actor, folder, &target, true, Some(None)).await?;
        }
    }

    let mut update = folder.update();
    if let Some(name) = &changes.name {
        update = update.name(name);
    }
    if let Some(sort_order) = changes.sort_order {
        update = update.sort_order(sort_order);
    }
    update.await?;

    Ok(())
}

pub async fn move_asset(
    actor: &User,
    asset: &mut MediaAsset,
    payload: &AssetMove,
    confirmed: bool,
) -> laravel::Result<()> {
    let scope = payload.scope.clone().unwrap_or_else(|| "owner".to_owned());
    let folder_id = if scope == "owner" {
        payload.folder_id.as_deref()
    } else {
        payload.workspace_folder_id.as_deref()
    };
    let target = match folder(actor, &asset.workspace_id, folder_id).await? {
        Some(folder) => MediaLocation::from_folder(&folder),
        None => {
            let team_id = if scope == "team" { payload.team_id.clone() } else { None };
            if scope == "team" && team_id.is_none() {
                return Err(laravel::abort_with(422, TEAM_REQUIRED));
            }
            let owner_id = match (&scope[..], &payload.owner_id) {
                ("owner", Some(owner_id)) => owner_id.clone(),
                _ => asset.user_id.clone(),
            };

            MediaLocation::new(owner_id, scope, team_id, None)
        }
    };

    place_asset(actor, asset, &target, confirmed, None).await
}

/// Moves a folder under a parent, or to the root of an owner, the workspace or a team.
pub async fn move_folder(
    actor: &User,
    folder: &mut MediaFolder,
    parent_id: Option<&str>,
    scope: Option<&str>,
    team_id: Option<&str>,
    owner_id: Option<&str>,
    confirmed: bool,
) -> laravel::Result<()> {
    let parent = self::folder(actor, &folder.workspace_id, parent_id).await?;
    let Some(parent) = parent else {
        let visibility = scope.map(str::to_owned).unwrap_or_else(|| folder.visibility.clone());
        let target_team_id = if visibility != "team" {
            None
        } else if scope.is_none() {
            folder.team_id.clone()
        } else {
            team_id.map(str::to_owned)
        };
        if visibility == "team" && target_team_id.as_deref().is_none_or(str::is_empty) {
            return Err(laravel::abort_with(422, TEAM_REQUIRED));
        }
        let user_id = match owner_id {
            Some(owner_id) if visibility == "owner" => owner_id.to_owned(),
            _ => folder.user_id.clone(),
        };
        let target = MediaLocation::new(user_id, visibility, target_team_id, None);

        return place_folder(actor, folder, &target, confirmed, Some(None)).await;
    };

    if is_self_or_descendant(folder, &parent).await? {
        return Err(laravel::abort_with(
            422,
            "Cannot move a folder into itself or one of its descendants.",
        ));
    }
    let target = MediaLocation::from_folder(&parent);

    place_folder(actor, folder, &target, confirmed, Some(Some(parent.id.clone()))).await
}

/// Puts an asset in a location: scope and ownership changes are authorized and validated, and the
/// destination folder must match the location.
pub async fn place_asset(
    actor: &User,
    asset: &mut MediaAsset,
    target: &MediaLocation,
    confirmed: bool,
    metadata: Option<&AssetChanges>,
) -> laravel::Result<()> {
    let assignment_changes =
        asset.user_id != target.user_id || asset.visibility != target.visibility || asset.team_id != target.team_id;
    if assignment_changes {
        if !confirmed {
            return Err(laravel::abort_with(422, SCOPE_MISMATCH));
        }
        actor.authorize(MediaAssetPolicy::manage_scope, &*asset).await?;
        if asset.user_id != target.user_id {
            actor.authorize(MediaAssetPolicy::transfer_ownership, &*asset).await?;
        }
    }
    assignment::validate(
        &asset.workspace_id,
        &target.user_id,
        &target.visibility,
        target.team_id.as_deref(),
        None,
        None,
    )
    .await?;
    if let Some(folder_id) = &target.folder_id {
        let folder = MediaFolder::query()
            .filter(MediaFolder::workspace_id.eq(&asset.workspace_id))
            .filter(MediaFolder::id.eq(folder_id))
            .first_or_fail()
            .await?;
        if !target.matches_folder(&folder) {
            return Err(laravel::abort_with(
                422,
                "The destination folder must match the owner and visibility.",
            ));
        }
    }

    let current = &*asset;
    *asset = db::transaction_with_attempts(3, async |_| {
        let mut asset = current.clone();
        json_column::update(&mut asset, |asset| {
            asset.folder_id = target.folder_id.clone();
            asset.user_id = target.user_id.clone();
            asset.visibility = target.visibility.clone();
            asset.team_id = target.team_id.clone();
            if let Some(metadata) = metadata {
                if let Some(name) = &metadata.name {
                    asset.name = name.clone();
                }
                if let Some(description) = &metadata.description {
                    asset.description = description.clone();
                }
                if let Some(alt_text) = &metadata.alt_text {
                    asset.alt_text = alt_text.clone();
                }
                if let Some(tags) = &metadata.tags {
                    asset.tags = JsonText(Some(Value::from(tags.clone())));
                }
            }
        })
        .await?;

        Ok(asset)
    })
    .await?;

    Ok(())
}

/// Puts a folder in a location and carries the new owner and scope down to its content.
/// `parent_id` is saved along with it when given.
pub async fn place_folder(
    actor: &User,
    folder: &mut MediaFolder,
    target: &MediaLocation,
    confirmed: bool,
    parent_id: Option<Option<String>>,
) -> laravel::Result<()> {
    let assignment_changes =
        folder.user_id != target.user_id || folder.visibility != target.visibility || folder.team_id != target.team_id;
    if assignment_changes {
        if !confirmed {
            return Err(laravel::abort_with(422, SCOPE_MISMATCH));
        }
        actor.authorize(MediaFolderPolicy::manage_scope, &*folder).await?;
        if folder.user_id != target.user_id {
            actor.authorize(MediaFolderPolicy::transfer_ownership, &*folder).await?;
        }
    }
    assignment::validate(
        &folder.workspace_id,
        &target.user_id,
        &target.visibility,
        target.team_id.as_deref(),
        None,
        None,
    )
    .await?;

    let current = &*folder;
    *folder = db::transaction_with_attempts(3, async |_| {
        let mut folder = current.clone();
        let mut update = folder
            .update()
            .user_id(&target.user_id)
            .visibility(&target.visibility)
            .team_id(target.team_id.clone());
        if let Some(parent_id) = &parent_id {
            update = update.parent_id(parent_id.clone());
        }
        update.await?;
        if assignment_changes {
            propagate_assignment(&folder.id, target).await?;
        }

        Ok(folder)
    })
    .await?;

    Ok(())
}

async fn propagate_assignment(folder_id: &str, target: &MediaLocation) -> laravel::Result<()> {
    update!(MediaAsset::query().filter(MediaAsset::folder_id.eq(folder_id)) {
        user_id: &target.user_id,
        visibility: &target.visibility,
        team_id: target.team_id.clone(),
    })
    .await?;

    let children = MediaFolder::query()
        .filter(MediaFolder::parent_id.eq(folder_id))
        .order_by(MediaFolder::sort_order.asc())
        .order_by(MediaFolder::name.asc())
        .get()
        .await?;
    for mut child in children {
        update!(child {
            user_id: &target.user_id,
            visibility: &target.visibility,
            team_id: target.team_id.clone(),
        })
        .await?;
        Box::pin(propagate_assignment(&child.id, target)).await?;
    }

    Ok(())
}

async fn is_self_or_descendant(folder: &MediaFolder, destination: &MediaFolder) -> laravel::Result<bool> {
    let mut current = Some(destination.clone());
    while let Some(candidate) = current {
        if candidate.id == folder.id {
            return Ok(true);
        }
        current = match &candidate.parent_id {
            Some(parent_id) => {
                MediaFolder::query()
                    .filter(MediaFolder::id.eq(parent_id))
                    .first()
                    .await?
            }
            None => None,
        };
    }

    Ok(false)
}

/// A workspace folder the actor may view, or `None` when no folder is given.
async fn folder(actor: &User, workspace_id: &str, folder_id: Option<&str>) -> laravel::Result<Option<MediaFolder>> {
    let Some(folder_id) = folder_id.filter(|folder_id| !folder_id.is_empty()) else {
        return Ok(None);
    };
    let folder = MediaFolder::query()
        .filter(MediaFolder::workspace_id.eq(workspace_id))
        .filter(MediaFolder::id.eq(folder_id))
        .first_or_fail()
        .await?;
    actor.authorize(MediaFolderPolicy::view, &folder).await?;

    Ok(Some(folder))
}
