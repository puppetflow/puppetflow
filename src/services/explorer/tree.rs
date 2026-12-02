use std::collections::HashMap;

use serde_json::{Map, Value};

/// A folder that the explorer tree nests by `parent_id`.
pub trait ExplorerFolder {
    fn id(&self) -> &str;

    fn name(&self) -> &str;

    fn parent_id(&self) -> Option<&str>;

    fn team_id(&self) -> Option<&str>;
}

/// The nested folder tree shared by every explorer: `{ id, name, parent_id, children, items, ...extra }`.
pub fn build_tree<F: ExplorerFolder>(
    folders: &[F],
    items_by_folder: &HashMap<String, Vec<Value>>,
    start_parent: Option<&str>,
    extra: Option<&dyn Fn(&F) -> Map<String, Value>>,
) -> Vec<Value> {
    let mut by_parent: HashMap<&str, Vec<&F>> = HashMap::new();
    for folder in folders {
        by_parent
            .entry(folder.parent_id().unwrap_or(""))
            .or_default()
            .push(folder);
    }

    nodes(&by_parent, items_by_folder, start_parent.unwrap_or(""), extra)
}

/// Groups projected items by the folder that holds them, with `""` for items outside folders.
pub fn group_items<T>(
    items: impl IntoIterator<Item = T>,
    folder_id: impl Fn(&T) -> Option<String>,
    project: impl Fn(T) -> Value,
) -> HashMap<String, Vec<Value>> {
    let mut grouped: HashMap<String, Vec<Value>> = HashMap::new();
    for item in items {
        let key = folder_id(&item).unwrap_or_default();
        grouped.entry(key).or_default().push(project(item));
    }

    grouped
}

/// Walks a folder and its parents into the breadcrumb list shared by every explorer, root first.
pub async fn breadcrumb_chain<F>(
    folder: Option<F>,
    project: impl Fn(&F) -> Value,
    parent: impl AsyncFn(&F) -> laravel::Result<Option<F>>,
) -> laravel::Result<Vec<Value>> {
    let mut breadcrumbs = Vec::new();
    let mut current = folder;
    while let Some(folder) = current {
        breadcrumbs.push(project(&folder));
        current = parent(&folder).await?;
    }
    breadcrumbs.reverse();

    Ok(breadcrumbs)
}

fn nodes<F: ExplorerFolder>(
    by_parent: &HashMap<&str, Vec<&F>>,
    items_by_folder: &HashMap<String, Vec<Value>>,
    parent_id: &str,
    extra: Option<&dyn Fn(&F) -> Map<String, Value>>,
) -> Vec<Value> {
    let Some(children) = by_parent.get(parent_id) else {
        return Vec::new();
    };

    children
        .iter()
        .map(|folder| {
            let mut node = Map::new();
            node.insert("id".to_owned(), folder.id().into());
            node.insert("name".to_owned(), folder.name().into());
            node.insert("parent_id".to_owned(), folder.parent_id().into());
            node.insert(
                "children".to_owned(),
                nodes(by_parent, items_by_folder, folder.id(), extra).into(),
            );
            node.insert(
                "items".to_owned(),
                items_by_folder.get(folder.id()).cloned().unwrap_or_default().into(),
            );
            if let Some(team_id) = folder.team_id() {
                node.insert("team_id".to_owned(), team_id.into());
            }
            if let Some(extra) = extra {
                node.extend(extra(folder));
            }

            Value::Object(node)
        })
        .collect()
}
