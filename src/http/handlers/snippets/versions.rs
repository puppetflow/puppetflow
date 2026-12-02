use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::http::CurrentContext;
use crate::models::{Snippet, SnippetVersion, User};
use crate::proprietary::policies::SnippetPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::snippet::{has_unpublished_changes, is_library_locked};
use crate::support::json;
use crate::support::json_column::{self, JsonText};

use super::concurrency::{Concurrency, ensure_current};
use super::publish::locked;

const STALE_DRAFT: &str = "The draft was updated by someone else. Reload the snippet before restoring a version.";

pub async fn index(
    CurrentContext { user, workspace, .. }: CurrentContext,
    snippet: Snippet,
) -> laravel::Result<Json<Value>> {
    authorize(&user, &workspace.id, &snippet, false).await?;

    let versions = SnippetVersion::query()
        .filter(SnippetVersion::snippet_id.eq(&snippet.id))
        .with(SnippetVersion::publisher)
        .latest(SnippetVersion::version)
        .get()
        .await?;

    Ok(Json(json!({
        "current_version_id": snippet.published_version_id,
        "versions": versions.iter().map(metadata).collect::<Vec<_>>(),
    })))
}

pub async fn show(
    CurrentContext { user, workspace, .. }: CurrentContext,
    snippet: Snippet,
    mut snippet_version: SnippetVersion,
) -> laravel::Result<Json<Value>> {
    authorize(&user, &workspace.id, &snippet, false).await?;
    laravel::abort_unless(snippet_version.snippet_id == snippet.id, 404)?;
    snippet_version.load(SnippetVersion::publisher).await?;

    let mut body = metadata(&snippet_version);
    body["args"] = json!(snippet_version.args);
    body["code"] = json!(snippet_version.code);
    body["nodal_graph"] = json!(snippet_version.nodal_graph);

    Ok(Json(body))
}

pub async fn restore(
    CurrentContext { user, workspace, .. }: CurrentContext,
    snippet: Snippet,
    snippet_version: SnippetVersion,
    request: Request,
) -> laravel::Result<Json<Value>> {
    authorize(&user, &workspace.id, &snippet, true).await?;
    laravel::abort_unless(snippet_version.snippet_id == snippet.id, 404)?;
    if is_library_locked(&snippet) {
        return Err(laravel::abort_with(
            423,
            "Duplicate this library snippet before restoring a historical version.",
        ));
    }
    let Concurrency { client_updated_at, .. } = request.validate().await?;
    let concurrency = Concurrency {
        client_updated_at,
        force_current_version: None,
    };

    let snippet = db::transaction_with_attempts(3, async |_| {
        let mut current = locked(&snippet.id).await?;
        ensure_current(&concurrency, &current, STALE_DRAFT)?;

        let args = Some(snippet_version.args.clone().unwrap_or_default());
        let code = snippet_version.code.clone().unwrap_or_default();
        let nodal_graph = if snippet_version.snippet_type == "nodal" {
            snippet_version.nodal_graph.as_ref().cloned()
        } else {
            None
        };
        let changed = args != current.args
            || code != current.code
            || snippet_version.snippet_type != current.snippet_type
            || nodal_graph != *current.nodal_graph;

        json_column::update(&mut current, |current| {
            current.args = args;
            current.code = code;
            current.snippet_type = snippet_version.snippet_type.clone();
            current.nodal_graph = JsonText(nodal_graph);
            if changed {
                current.content_updated_at = Some(laravel::now().timestamp());
            }
        })
        .await?;

        Ok(current)
    })
    .await?;

    Ok(Json(json!({
        "restored_version": snippet_version.version,
        "content_updated_at": snippet.content_updated_at.as_ref().map(json::format),
    })))
}

pub async fn publish(
    CurrentContext { user, workspace, .. }: CurrentContext,
    snippet: Snippet,
    snippet_version: SnippetVersion,
) -> laravel::Result<Json<Value>> {
    authorize(&user, &workspace.id, &snippet, true).await?;
    laravel::abort_unless(snippet_version.snippet_id == snippet.id, 404)?;

    let version_id = snippet_version.id;
    let snippet = db::transaction_with_attempts(3, async |_| {
        let mut current = locked(&snippet.id).await?;
        current.update().published_version_id(Some(version_id)).await?;

        Ok(current)
    })
    .await?;

    Ok(Json(json!({
        "published_version_id": snippet_version.id,
        "published_version": snippet_version.version,
        "has_unpublished_changes": has_unpublished_changes(&snippet, Some(&snippet_version)),
    })))
}

async fn authorize(user: &User, workspace_id: &str, snippet: &Snippet, update: bool) -> laravel::Result<()> {
    feature_flags::abort_if_disabled("snippets_enabled").await?;
    feature_flags::abort_if_stale(snippet.stale)?;
    laravel::abort_unless(snippet.workspace_id == workspace_id, 404)?;

    if update {
        user.authorize(SnippetPolicy::update, snippet).await
    } else {
        user.authorize(SnippetPolicy::view, snippet).await
    }
}

fn metadata(version: &SnippetVersion) -> Value {
    let publisher = version.publisher.try_loaded().and_then(Option::as_ref);

    json!({
        "id": version.id,
        "version": version.version,
        "snippet_type": version.snippet_type,
        "published_at": json::format(&version.published_at),
        "publisher": publisher.map(|publisher| json!({ "id": publisher.id, "name": publisher.name })),
    })
}
