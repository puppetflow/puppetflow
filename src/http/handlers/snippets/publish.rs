use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::http::CurrentContext;
use crate::models::{Snippet, User};
use crate::proprietary::policies::SnippetPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::snippet::{is_library_locked, versions};
use crate::support::json;

use super::concurrency::{Concurrency, ensure_current};

const STALE_DRAFT: &str = "This snippet was updated by someone else. Reload the latest version before saving.";

pub async fn publish(
    CurrentContext { user, workspace, .. }: CurrentContext,
    snippet: Snippet,
    request: Request,
) -> laravel::Result<Json<Value>> {
    authorize_draft(&user, &workspace.id, &snippet).await?;
    if is_library_locked(&snippet) {
        return Err(laravel::abort_with(
            423,
            "Duplicate this library snippet before publishing it.",
        ));
    }
    let concurrency: Concurrency = request.validate().await?;

    let version = db::transaction_with_attempts(3, async |_| {
        let mut current = locked(&snippet.id).await?;
        ensure_current(&concurrency, &current, STALE_DRAFT)?;

        versions::publish(&mut current, Some(&user.id)).await
    })
    .await?;

    Ok(Json(json!({
        "published_version_id": version.id,
        "published_version": version.version,
        "published_at": json::format(&version.published_at),
        "has_unpublished_changes": false,
    })))
}

pub async fn unpublish(
    CurrentContext { user, workspace, .. }: CurrentContext,
    snippet: Snippet,
    request: Request,
) -> laravel::Result<Json<Value>> {
    authorize_draft(&user, &workspace.id, &snippet).await?;
    if is_library_locked(&snippet) {
        return Err(laravel::abort_with(
            423,
            "Duplicate this library snippet before unpublishing it.",
        ));
    }
    let concurrency: Concurrency = request.validate().await?;

    db::transaction_with_attempts(3, async |_| {
        let mut current = locked(&snippet.id).await?;
        ensure_current(&concurrency, &current, STALE_DRAFT)?;
        current.update().published_version_id(None::<i64>).await?;

        Ok(())
    })
    .await?;

    Ok(Json(json!({
        "published_version_id": null,
        "published_version": null,
        "has_unpublished_changes": false,
    })))
}

async fn authorize_draft(user: &User, workspace_id: &str, snippet: &Snippet) -> laravel::Result<()> {
    feature_flags::abort_if_disabled("snippets_enabled").await?;
    feature_flags::abort_if_stale(snippet.stale)?;
    laravel::abort_if(snippet.workspace_id != workspace_id, 404)?;

    user.authorize(SnippetPolicy::update, snippet).await
}

pub(super) async fn locked(id: &str) -> laravel::Result<Snippet> {
    Snippet::query()
        .filter(Snippet::id.eq(id))
        .lock_for_update()
        .first()
        .await?
        .or_abort(404)
}
