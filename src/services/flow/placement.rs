use laravel::auth::Authorizable;
use laravel::cache;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value};

use crate::models::{Flow, FlowRun, User};
use crate::proprietary::authorization::assignment;
use crate::proprietary::policies::FlowPolicy;
use crate::services::flow::persistence;
use crate::services::storage::{migrations, paths};

#[derive(Debug, Default)]
pub struct VisibilityChange {
    pub visibility: String,
    pub owner_id: Option<String>,
    pub team_id: Option<String>,
    pub folder_id: Option<String>,
    pub workspace_folder_id: Option<String>,
}

#[derive(Debug, Default)]
pub struct Move {
    pub scope: Option<String>,
    pub team_id: Option<String>,
    pub folder_id: Option<String>,
    pub workspace_folder_id: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Placement {
    pub visibility: String,
    pub team_id: Option<String>,
    pub folder_id: Option<String>,
    pub workspace_folder_id: Option<String>,
    pub owner_id: Option<String>,
}

/// Changes who can see the flow and where it is filed, possibly handing it to another owner.
pub async fn update_visibility(flow: &mut Flow, actor: &User, change: VisibilityChange) -> laravel::Result<()> {
    let visibility = change.visibility;
    let owner_id = change.owner_id.unwrap_or_else(|| flow.owner_id.clone());
    let mut placement = Placement {
        visibility: visibility.clone(),
        ..Placement::default()
    };
    match visibility.as_str() {
        "owner" => placement.folder_id = change.folder_id.clone().or_else(|| flow.folder_id.clone()),
        "workspace" => placement.workspace_folder_id = change.workspace_folder_id.clone(),
        "team" => {
            placement.team_id = change.team_id.clone();
            placement.workspace_folder_id = change.workspace_folder_id.clone();
        }
        _ => {}
    }
    if owner_id != flow.owner_id {
        actor.authorize(FlowPolicy::transfer_ownership, &*flow).await?;
        placement.owner_id = Some(owner_id.clone());
        if visibility == "owner" {
            // Never fall back to the previous owner's folder: it would fail assignment
            // validation against the new owner.
            placement.folder_id = change.folder_id;
        }
    }
    if changed(flow, &placement) {
        actor.authorize(FlowPolicy::manage_scope, &*flow).await?;
    }
    assignment::validate(
        &flow.workspace_id,
        &owner_id,
        &visibility,
        placement.team_id.as_deref(),
        placement.folder_id.as_deref(),
        placement.workspace_folder_id.as_deref(),
    )
    .await?;

    update(flow, placement).await
}

/// Files the flow in a folder, changing its visibility to the folder's scope when allowed.
pub async fn move_to(flow: &mut Flow, actor: &User, target: Move, change_visibility: bool) -> laravel::Result<()> {
    let scope = target.scope.unwrap_or_else(|| "owner".to_owned());
    let mismatch = flow.visibility != scope || (scope == "team" && flow.team_id != target.team_id);
    if mismatch && !change_visibility {
        return Err(laravel::abort_with(
            422,
            "Visibility must be changed when moving to a folder with a different scope.",
        ));
    }
    let visibility = if change_visibility {
        scope.clone()
    } else {
        flow.visibility.clone()
    };
    let placement = if matches!(scope.as_str(), "workspace" | "team") {
        Placement {
            workspace_folder_id: target.workspace_folder_id,
            folder_id: if change_visibility {
                None
            } else {
                flow.folder_id.clone()
            },
            team_id: (visibility == "team")
                .then(|| target.team_id.or_else(|| flow.team_id.clone()))
                .flatten(),
            visibility,
            owner_id: None,
        }
    } else {
        Placement {
            folder_id: target.folder_id,
            workspace_folder_id: if change_visibility {
                None
            } else {
                flow.workspace_folder_id.clone()
            },
            team_id: if change_visibility { None } else { flow.team_id.clone() },
            visibility,
            owner_id: None,
        }
    };
    if changed(flow, &placement) {
        actor.authorize(FlowPolicy::manage_scope, &*flow).await?;
    }
    assignment::validate(
        &flow.workspace_id,
        &flow.owner_id,
        &placement.visibility,
        placement.team_id.as_deref(),
        placement.folder_id.as_deref(),
        placement.workspace_folder_id.as_deref(),
    )
    .await?;

    write(flow, &placement).await
}

/// Writes the placement, moving the flow's stored artifacts when its owner changes.
pub async fn update(flow: &mut Flow, placement: Placement) -> laravel::Result<()> {
    let old_owner = flow.owner_id.clone();
    let new_owner = placement.owner_id.clone().unwrap_or_else(|| old_owner.clone());
    if new_owner == old_owner {
        return write(flow, &placement).await;
    }

    let snapshot = flow.clone();
    let updated = cache::lock(&paths::flow_lock_name(&flow.id), 300.seconds())?
        .block(30.seconds())
        .get(async || {
            let mut flow = snapshot.clone();
            let has_active_runs = FlowRun::query()
                .filter(FlowRun::flow_id.eq(&flow.id))
                .filter(FlowRun::status.is_in(["pending", "running"]))
                .exists()
                .await?;
            if has_active_runs {
                return Err(InvalidInput::new()
                    .with(
                        "owner_id",
                        "Flow ownership cannot be transferred while a run is active.",
                    )
                    .into());
            }
            let moved = migrations::move_flow_to_owner(&flow, &old_owner, &new_owner).await?;
            if let Err(error) = write(&mut flow, &placement).await {
                if moved && let Err(rollback) = migrations::move_flow_to_owner(&flow, &new_owner, &old_owner).await {
                    laravel::report(rollback);
                }
                return Err(error);
            }

            Ok(flow)
        })
        .await?;
    *flow = updated;

    Ok(())
}

/// Writes validated flow attributes, moving the flow's stored artifacts when `owner_id` changes it.
pub async fn update_attributes(flow: &mut Flow, attributes: &Map<String, Value>) -> laravel::Result<()> {
    let old_owner = flow.owner_id.clone();
    let new_owner = match attributes.get("owner_id") {
        Some(Value::String(owner_id)) => owner_id.clone(),
        Some(_) => return Err(laravel::Error::msg("Flow owner ID must be a string.")),
        None => old_owner.clone(),
    };
    if new_owner == old_owner {
        return persistence::update(flow, attributes).await;
    }

    let snapshot = flow.clone();
    let attributes = attributes.clone();
    let updated = cache::lock(&paths::flow_lock_name(&flow.id), 300.seconds())?
        .block(30.seconds())
        .get(async || {
            let mut flow = snapshot.clone();
            let has_active_runs = FlowRun::query()
                .filter(FlowRun::flow_id.eq(&flow.id))
                .filter(FlowRun::status.is_in(["pending", "running"]))
                .exists()
                .await?;
            if has_active_runs {
                return Err(InvalidInput::new()
                    .with(
                        "owner_id",
                        "Flow ownership cannot be transferred while a run is active.",
                    )
                    .into());
            }
            let moved = migrations::move_flow_to_owner(&flow, &old_owner, &new_owner).await?;
            if let Err(error) = persistence::update(&mut flow, &attributes).await {
                if moved && let Err(rollback) = migrations::move_flow_to_owner(&flow, &new_owner, &old_owner).await {
                    laravel::report(rollback);
                }
                return Err(error);
            }

            Ok(flow)
        })
        .await?;
    *flow = updated;

    Ok(())
}

async fn write(flow: &mut Flow, placement: &Placement) -> laravel::Result<()> {
    let mut update = flow
        .update()
        .visibility(placement.visibility.clone())
        .team_id(placement.team_id.clone())
        .folder_id(placement.folder_id.clone())
        .workspace_folder_id(placement.workspace_folder_id.clone());
    if let Some(owner_id) = &placement.owner_id {
        update = update.owner_id(owner_id.clone());
    }
    update.await?;

    Ok(())
}

fn changed(flow: &Flow, placement: &Placement) -> bool {
    placement.visibility != flow.visibility
        || placement.team_id != flow.team_id
        || placement.folder_id != flow.folder_id
        || placement.workspace_folder_id != flow.workspace_folder_id
}
