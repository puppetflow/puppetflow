use std::collections::HashSet;

use serde_json::{Map, Value};

use crate::models::{MediaAsset, User};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{self, SharedColumns};
use crate::services::explorer::access;
use crate::services::media::tree;

/// The media selector trees, limited to the assets the user may use.
pub async fn data(workspace_id: &str, user: &User) -> laravel::Result<Map<String, Value>> {
    let context = AuthorizationContext::for_workspace(user, workspace_id).await?;
    let team_ids = access::visible_team_ids(&context, workspace_id).await?;
    let workspace_allowed = access::workspace_allowed(&context).await?;
    let usable: HashSet<String> = MediaAsset::query()
        .filter(visibility::shared_use(
            &context,
            &SharedColumns::of("media_assets").scope("visibility"),
        ))
        .pluck(MediaAsset::id)
        .await?
        .into_iter()
        .collect();

    let root_items = tree::items(
        &tree::assets(&context)
            .filter(MediaAsset::visibility.is_in(access::owner_fallback_visibilities().await?))
            .filter(MediaAsset::user_id.eq(&user.id))
            .filter(MediaAsset::folder_id.is_null())
            .get()
            .await?,
    );
    let workspace_root_items = if workspace_allowed {
        tree::items(
            &tree::assets(&context)
                .filter(MediaAsset::visibility.eq("workspace"))
                .filter(MediaAsset::folder_id.is_null())
                .get()
                .await?,
        )
    } else {
        Vec::new()
    };
    let team_trees = tree::teams(workspace_id, user, &team_ids)
        .await?
        .into_iter()
        .map(|team| filter_section(team, &usable))
        .collect::<Vec<_>>();
    let user_trees = tree::users(workspace_id, user)
        .await?
        .into_iter()
        .map(|owner| filter_section(owner, &usable))
        .collect::<Vec<_>>();

    Ok(Map::from_iter([
        (
            "folderTree".to_owned(),
            filter_trees(tree::personal(workspace_id, user).await?, &usable).into(),
        ),
        ("rootItems".to_owned(), filter_items(root_items, &usable).into()),
        (
            "workspaceTree".to_owned(),
            filter_trees(tree::workspace(workspace_id, user).await?, &usable).into(),
        ),
        (
            "workspaceRootItems".to_owned(),
            filter_items(workspace_root_items, &usable).into(),
        ),
        ("teamTrees".to_owned(), team_trees.into()),
        ("userTrees".to_owned(), user_trees.into()),
    ]))
}

/// A team or user section with its tree and root items limited to usable assets.
fn filter_section(mut section: Value, usable: &HashSet<String>) -> Value {
    if let Value::Object(section) = &mut section {
        let tree = take_list(section, "tree");
        let root_items = take_list(section, "rootItems");
        section.insert("tree".to_owned(), filter_trees(tree, usable).into());
        section.insert("rootItems".to_owned(), filter_items(root_items, usable).into());
    }

    section
}

fn filter_trees(trees: Vec<Value>, usable: &HashSet<String>) -> Vec<Value> {
    trees
        .into_iter()
        .filter_map(|folder| {
            let Value::Object(mut folder) = folder else {
                return None;
            };
            let items = take_list(&mut folder, "items");
            let children = take_list(&mut folder, "children");
            folder.insert("items".to_owned(), filter_items(items, usable).into());
            folder.insert("children".to_owned(), filter_trees(children, usable).into());

            Some(Value::Object(folder))
        })
        .collect()
}

fn filter_items(items: Vec<Value>, usable: &HashSet<String>) -> Vec<Value> {
    items
        .into_iter()
        .filter(|item| {
            item.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| usable.contains(id))
        })
        .collect()
}

fn take_list(object: &mut Map<String, Value>, key: &str) -> Vec<Value> {
    match object.remove(key) {
        Some(Value::Array(list)) => list,
        _ => Vec::new(),
    }
}
