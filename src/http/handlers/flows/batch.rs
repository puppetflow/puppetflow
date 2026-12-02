use laravel::db;
use laravel::prelude::*;
use laravel::validation::Sometimes;

use crate::http::{CurrentContext, back_with_error, back_with_success};
use crate::models::{Flow, Folder};
use crate::proprietary::policies::{FlowPolicy, FolderPolicy};
use crate::rules::DistinctItem;
use crate::services::flow::persistence;
use crate::services::workspace::cascade;

#[laravel::input]
#[validate(authenticated)]
pub struct DestroyBatch {
    #[validate(each(DistinctItem))]
    ids: Sometimes<Vec<String>>,
    #[validate(each(DistinctItem))]
    folder_ids: Sometimes<Vec<String>>,
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Redirect> {
    let input: DestroyBatch = request.validate().await?;
    let flow_ids = input.ids.present().cloned().unwrap_or_default();
    let folder_ids = input.folder_ids.present().cloned().unwrap_or_default();
    if flow_ids.is_empty() && folder_ids.is_empty() {
        return Ok(back_with_error("No items selected."));
    }

    let flows = Flow::query()
        .filter(Flow::id.is_in(&flow_ids))
        .filter(Flow::workspace_id.eq(&workspace.id))
        .get()
        .await?;
    let folders = Folder::query()
        .filter(Folder::id.is_in(&folder_ids))
        .filter(Folder::workspace_id.eq(&workspace.id))
        .get()
        .await?;
    for flow in &flows {
        user.authorize(FlowPolicy::delete, flow).await?;
    }
    for folder in &folders {
        user.authorize(FolderPolicy::delete, folder).await?;
        if folder.team_id.is_some() && folder.parent_id.is_none() {
            return Ok(back_with_error("Team root folders cannot be deleted directly."));
        }
    }

    let ids: Vec<String> = flows.iter().map(|flow| flow.id.clone()).collect();
    if persistence::has_active_runs(&ids).await? {
        return Ok(back_with_error(
            "Cannot delete a flow with an active or cancellation-requested run.",
        ));
    }

    let count = flows.len() + folders.len();
    db::transaction_with_attempts(3, async |_| {
        for flow in &flows {
            persistence::delete(flow.clone()).await?;
        }
        for folder in &folders {
            cascade::delete_folder(folder.clone()).await?;
        }

        Ok(())
    })
    .await?;

    Ok(back_with_success(format!("Deleted {count} item(s).")))
}
