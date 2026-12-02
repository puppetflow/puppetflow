use laravel::db::{self, col};
use laravel::model::{create, update};

use crate::models::{Snippet, SnippetVersion};

/// Snapshots the snippet's current draft as its next published version.
pub async fn publish(snippet: &mut Snippet, publisher_id: Option<&str>) -> laravel::Result<SnippetVersion> {
    let latest: Option<i64> = db::table("snippet_versions")
        .filter(col("snippet_id").eq(snippet.id.as_str()))
        .max("version")
        .await?;
    let next_version = i32::try_from(latest.unwrap_or(0) + 1)?;
    let nodal_graph = if snippet.snippet_type == "nodal" {
        snippet.nodal_graph.as_ref().cloned()
    } else {
        None
    };

    let version = create!(SnippetVersion {
        snippet_id: snippet.id.clone(),
        version: next_version,
        args: snippet.args.clone(),
        code: Some(snippet.code.clone()),
        snippet_type: snippet.snippet_type.clone(),
        nodal_graph,
        published_by: publisher_id.map(str::to_owned),
        published_at: laravel::now().timestamp(),
    })
    .await?;
    update!(snippet {
        published_version_id: Some(version.id),
    })
    .await?;

    Ok(version)
}
