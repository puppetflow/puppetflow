use laravel::db;
use laravel::model::update;

use crate::models::{DataTable, Flow, Folder, MediaAsset, MediaFolder, StoredUpload, Workspace};
use crate::proprietary::models::WorkspaceTeam;
use crate::services::data_table::schema;
use crate::services::flow::persistence;
use crate::services::storage::uploads;
use crate::support::storage_path;

pub fn storage_dir(workspace_id: &str) -> String {
    format!("workspaces/{}", storage_path::split(workspace_id))
}

pub fn icon_upload_dir(workspace: &Workspace) -> String {
    format!("{}/workspace", storage_dir(&workspace.id))
}

/// Deletes the workspace with its data tables, media assets and flows, and removes its uploads
/// once the transaction commits.
pub async fn delete_workspace(workspace: Workspace) -> laravel::Result<()> {
    let tables = DataTable::query()
        .filter(DataTable::workspace_id.eq(&workspace.id))
        .get()
        .await?;
    for table in &tables {
        schema::delete_data_table(table).await?;
    }

    let assets = MediaAsset::query()
        .filter(MediaAsset::workspace_id.eq(&workspace.id))
        .get()
        .await?;
    for asset in assets {
        delete_media_asset(asset).await?;
    }

    let flows = Flow::query().filter(Flow::workspace_id.eq(&workspace.id)).get().await?;
    for flow in flows {
        persistence::delete(flow).await?;
    }

    let directory = storage_dir(&workspace.id);
    workspace.delete().await?;
    db::after_commit(async move || uploads::delete_directory(&directory).await).await
}

/// Detaches the team's media assets and deletes its media folder tree before the team row goes.
pub async fn delete_team(team: WorkspaceTeam) -> laravel::Result<()> {
    update!(MediaAsset::query().filter(MediaAsset::team_id.eq(&team.id)) {
        team_id: None::<String>,
        folder_id: None::<String>,
        visibility: "owner",
    })
    .await?;

    let roots = MediaFolder::query()
        .filter(MediaFolder::team_id.eq(&team.id))
        .filter(MediaFolder::parent_id.is_null())
        .get()
        .await?;
    for folder in roots {
        delete_media_folder(folder).await?;
    }

    team.delete().await?;

    Ok(())
}

/// Deletes the explorer folder with its subfolders and the flows filed in any of them.
pub async fn delete_folder(folder: Folder) -> laravel::Result<()> {
    let children = Folder::query().filter(Folder::parent_id.eq(&folder.id)).get().await?;
    for child in children {
        Box::pin(delete_folder(child)).await?;
    }

    let flows = Flow::query()
        .filter(Flow::folder_id.eq(&folder.id) | Flow::workspace_folder_id.eq(&folder.id))
        .get()
        .await?;
    for flow in flows {
        persistence::delete(flow).await?;
    }

    folder.delete().await?;

    Ok(())
}

async fn delete_media_folder(folder: MediaFolder) -> laravel::Result<()> {
    let children = MediaFolder::query()
        .filter(MediaFolder::parent_id.eq(&folder.id))
        .get()
        .await?;
    for child in children {
        Box::pin(delete_media_folder(child)).await?;
    }

    let assets = MediaAsset::query()
        .filter(MediaAsset::folder_id.eq(&folder.id))
        .get()
        .await?;
    for asset in assets {
        delete_media_asset(asset).await?;
    }

    folder.delete().await?;

    Ok(())
}

async fn delete_media_asset(asset: MediaAsset) -> laravel::Result<()> {
    let upload_ids: Vec<i64> = std::iter::once(asset.stored_upload_id)
        .chain(asset.thumbnail_stored_upload_id)
        .collect();
    asset.delete().await?;

    let paths: Vec<String> = StoredUpload::query()
        .filter(StoredUpload::id.is_in(&upload_ids))
        .pluck(StoredUpload::path)
        .await?;
    for path in paths.into_iter().filter(|path| !path.is_empty()) {
        db::after_commit(async move || uploads::delete(&path).await).await?;
    }

    Ok(())
}
