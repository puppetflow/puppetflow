use laravel::db;
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use crate::http::CurrentContext;
use crate::models::{Snippet, User};
use crate::proprietary::policies::SnippetPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::explorer::ownership;
use crate::services::library::catalog::{self, LibraryChild};
use crate::services::library::snippet_references;
use crate::services::snippet::versions;
use crate::support::json_column::{self, JsonText};

use super::write::loaded;
use super::{pages::snippet_json, publish::locked};

pub async fn update_library_source(
    CurrentContext { user, workspace, .. }: CurrentContext,
    snippet: Snippet,
) -> laravel::Result<Json<Value>> {
    authorize(&user, &workspace.id, &snippet).await?;
    let (namespace, reference) = library_source(&snippet)?;

    let item = match latest(&snippet, &namespace, &reference, true, &user).await? {
        Some(item) => item,
        None => return Err(laravel::abort_with(404, "Library source not found.")),
    };
    let blueprint = catalog::find_parent_blueprint(
        &namespace,
        snippet.library_external_key.as_deref(),
        Some(&snippet.workspace_id),
        Some(&user.id),
    )
    .await?;
    let item_graph = snippet_references::item_graph(item.nodal_graph.as_ref());
    if item.snippet_type == "nodal"
        && (item_graph.is_none() || item.item.code.as_deref().unwrap_or_default().trim().is_empty())
    {
        return Err(laravel::abort_with(
            422,
            "Nodal library snippets must include a graph and compiled code.",
        ));
    }
    let conventions = snippet_references::references(item.item.code.as_deref(), item_graph.as_ref());
    let rewrites =
        snippet_references::map_for_workspace(&snippet.workspace_id, &user, None, Some(&conventions)).await?;
    let code = snippet_references::code(item.item.code.as_deref().unwrap_or_default(), &rewrites);
    let nodal_graph = if item.snippet_type == "nodal" {
        snippet_references::graph(item_graph.as_ref(), &rewrites)
    } else {
        None
    };
    snippet_references::assert_known_references_resolved(
        &code,
        nodal_graph.as_ref(),
        blueprint
            .as_ref()
            .map_or(&[], |blueprint| blueprint.snippets.as_slice()),
    )?;

    let snippet = db::transaction_with_attempts(3, async |_| {
        let mut current = locked(&snippet.id).await?;
        let args = Some(item.args.clone());
        let changed = args != current.args
            || code != current.code
            || item.snippet_type != current.snippet_type
            || nodal_graph != *current.nodal_graph;
        let source_path = filled_or(&item.item.source_path, &current.library_source_path);
        let source_sha = filled_or(&item.item.source_sha, &current.library_source_sha);
        let source_url = filled_or(&item.item.source_url, &current.library_source_url);

        json_column::update(&mut current, |current| {
            let now = laravel::now().timestamp();
            current.args = args;
            current.code = code.clone();
            current.snippet_type = item.snippet_type.clone();
            current.nodal_graph = JsonText(nodal_graph.clone());
            current.library_source_path = source_path;
            current.library_source_sha = source_sha;
            current.library_source_url = source_url;
            current.library_imported_at = Some(now);
            if changed {
                current.content_updated_at = Some(now);
            }
        })
        .await?;
        versions::publish(&mut current, Some(&user.id)).await?;

        Ok(current)
    })
    .await?;

    let snippet = loaded(snippet).await?;
    let roles = ownership::owner_workspace_roles(&snippet.workspace_id, snippet.user_id.clone()).await?;
    let mut json = snippet_json(&snippet, &roles, false);
    let latest_sha = latest(&snippet, &namespace, &reference, false, &user)
        .await?
        .map(|item| item.item.source_sha);
    insert_update_state(&mut json, &snippet, latest_sha);

    Ok(Json(Value::Object(json)))
}

pub async fn check_library_source_update(
    CurrentContext { user, workspace, .. }: CurrentContext,
    snippet: Snippet,
) -> laravel::Result<Json<Value>> {
    authorize(&user, &workspace.id, &snippet).await?;
    let (namespace, reference) = library_source(&snippet)?;

    let latest_sha = latest(&snippet, &namespace, &reference, true, &user)
        .await?
        .map(|item| item.item.source_sha);
    let mut json = Map::new();
    insert_update_state(&mut json, &snippet, latest_sha);

    Ok(Json(Value::Object(json)))
}

async fn authorize(user: &User, workspace_id: &str, snippet: &Snippet) -> laravel::Result<()> {
    feature_flags::abort_if_disabled("snippets_enabled").await?;
    feature_flags::abort_if_stale(snippet.stale)?;
    laravel::abort_unless(snippet.workspace_id == workspace_id, 404)?;

    user.authorize(SnippetPolicy::update, snippet).await
}

fn library_source(snippet: &Snippet) -> laravel::Result<(String, String)> {
    match (filled(&snippet.library_namespace), filled(&snippet.library_reference)) {
        (Some(namespace), Some(reference)) => Ok((namespace.to_owned(), reference.to_owned())),
        _ => Err(laravel::abort(404)),
    }
}

async fn latest(
    snippet: &Snippet,
    namespace: &str,
    reference: &str,
    refresh: bool,
    user: &User,
) -> laravel::Result<Option<crate::dto::library::LibrarySnippetItem>> {
    let child = catalog::find_child(
        "snippet",
        namespace,
        reference,
        refresh,
        Some(&snippet.workspace_id),
        Some(&user.id),
        snippet.library_external_key.as_deref(),
    )
    .await?;

    Ok(match child {
        Some(LibraryChild::Snippet(item)) => Some(item),
        _ => None,
    })
}

fn insert_update_state(json: &mut Map<String, Value>, snippet: &Snippet, latest_sha: Option<String>) {
    let update_available = match (filled(&latest_sha), filled(&snippet.library_source_sha)) {
        (Some(latest), Some(current)) => latest != current,
        _ => false,
    };
    json.insert("library_latest_source_sha".to_owned(), json!(latest_sha));
    json.insert("library_update_available".to_owned(), Value::Bool(update_available));
}

fn filled(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty())
}

fn filled_or(value: &str, fallback: &Option<String>) -> Option<String> {
    if value.is_empty() {
        fallback.clone()
    } else {
        Some(value.to_owned())
    }
}
