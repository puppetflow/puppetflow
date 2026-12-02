use serde_json::{Value, json};

use crate::models::{Flow, Folder};
use crate::proprietary::models::WorkspaceTeam;
use crate::services::explorer::breadcrumb_chain;

/// The breadcrumbs of an explorer folder, root first.
pub async fn folders(folder: Option<Folder>) -> laravel::Result<Vec<Value>> {
    breadcrumb_chain(folder, crumb, async |folder: &Folder| match &folder.parent_id {
        Some(parent_id) => Folder::find(parent_id).await,
        None => Ok(None),
    })
    .await
}

/// The breadcrumbs of the flow editor: the flow's space, its folders, and each folder's siblings.
pub async fn flow(flow: &Flow) -> laravel::Result<Vec<Value>> {
    if matches!(flow.visibility.as_str(), "workspace" | "team") {
        let folder = match &flow.workspace_folder_id {
            Some(id) => Folder::find(id).await?,
            None => None,
        };
        let mut crumbs = folders(folder).await?;
        for crumb in &mut crumbs {
            let folder_id = crumb.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
            set(
                crumb,
                "href",
                json!(format!("/flows?view=workspace&folder_id={folder_id}")),
            );
        }

        let workspace =
            json!({ "id": null, "name": "Workspace", "href": "/flows?view=workspace", "icon": "workspace" });
        let team = match (&flow.visibility[..], &flow.team_id) {
            ("team", Some(team_id)) => WorkspaceTeam::find(team_id).await?,
            _ => None,
        };
        if let Some(team) = team {
            let starts_with_team_folder = crumbs
                .first()
                .and_then(|crumb| crumb.get("team_id"))
                .is_some_and(|team_id| !team_id.is_null() && team_id.as_str() != Some(""));
            let href = if starts_with_team_folder {
                let root = crumbs.remove(0);
                root.get("href").cloned().unwrap_or(Value::Null)
            } else {
                json!("/flows?view=workspace")
            };
            let team = json!({ "id": null, "name": team.name, "href": href, "icon": "team" });
            crumbs.splice(0..0, [workspace, team]);
        } else {
            crumbs.insert(0, workspace);
        }
        siblings(&mut crumbs, &flow.workspace_id, true).await?;

        return Ok(crumbs);
    }

    let folder = match &flow.folder_id {
        Some(id) => Folder::find(id).await?,
        None => None,
    };
    let mut crumbs = folders(folder).await?;
    crumbs.insert(
        0,
        json!({ "id": null, "name": "Personal", "href": "/flows", "icon": "personal" }),
    );
    siblings(&mut crumbs, &flow.workspace_id, false).await?;

    Ok(crumbs)
}

fn crumb(folder: &Folder) -> Value {
    json!({
        "id": folder.id,
        "name": folder.name,
        "team_id": folder.team_id,
        "is_shared": folder.is_shared,
        "parent_id": folder.parent_id,
        "owner_id": folder.owner_id,
    })
}

async fn siblings(crumbs: &mut [Value], workspace_id: &str, workspace_view: bool) -> laravel::Result<()> {
    for crumb in crumbs {
        let Some(id) = crumb.get("id").and_then(Value::as_str).map(str::to_owned) else {
            set(crumb, "siblingFolders", json!([]));
            continue;
        };
        let text = |key: &str| crumb.get(key).and_then(Value::as_str).map(str::to_owned);
        let (parent_id, team_id, owner_id) = (text("parent_id"), text("team_id"), text("owner_id"));

        let mut query = Folder::query()
            .filter(Folder::workspace_id.eq(workspace_id))
            .filter(match &parent_id {
                Some(parent_id) => Folder::parent_id.eq(parent_id),
                None => Folder::parent_id.is_null(),
            })
            .filter(Folder::id.ne(&id))
            .order_by(Folder::sort_order);
        if workspace_view {
            query = match team_id.filter(|team_id| !team_id.is_empty()) {
                Some(team_id) => query.filter(Folder::team_id.eq(team_id)),
                None => query
                    .filter(Folder::team_id.is_null())
                    .filter(Folder::is_shared.eq(true)),
            };
        } else {
            query = query.filter(Folder::is_shared.eq(false)).filter(match &owner_id {
                Some(owner_id) => Folder::owner_id.eq(owner_id),
                None => Folder::owner_id.is_null(),
            });
        }
        let siblings: Vec<Value> = query
            .get()
            .await?
            .into_iter()
            .map(|sibling| {
                let href = if workspace_view {
                    format!("/flows?view=workspace&folder_id={}", sibling.id)
                } else {
                    format!("/flows?folder_id={}", sibling.id)
                };
                json!({ "id": sibling.id, "name": sibling.name, "href": href })
            })
            .collect();
        set(crumb, "siblingFolders", Value::Array(siblings));
    }

    Ok(())
}

fn set(crumb: &mut Value, key: &str, value: Value) {
    if let Some(crumb) = crumb.as_object_mut() {
        crumb.insert(key.to_owned(), value);
    }
}
