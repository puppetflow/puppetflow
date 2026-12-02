use laravel::db;
use laravel::model::create;

use crate::dto::library::LibrarySnippetItem;
use crate::models::Snippet;
use crate::services::library::snippet_references::{self, Rewrites};
use crate::services::snippet::versions;
use crate::support::json_column::JsonText;
use crate::support::{coerce, ids};

/// Where an installed snippet lands, and who owns it.
#[derive(Clone, Copy, Debug)]
pub struct SnippetDestination<'a> {
    pub workspace_id: &'a str,
    pub owner_id: &'a str,
    pub scope: &'a str,
    pub team_id: Option<&'a str>,
}

pub struct SnippetFields {
    pub label: String,
    pub description: Option<String>,
    pub group: Option<String>,
}

pub fn ensure_nodal_snippet_compiled(item: &LibrarySnippetItem) -> laravel::Result<()> {
    if item.snippet_type == "nodal"
        && (item.nodal_graph.is_none() || coerce::trim(item.item.code.as_deref().unwrap_or_default()).is_empty())
    {
        return Err(laravel::abort_with(
            422,
            "Nodal library snippets must include a graph and compiled code.",
        ));
    }

    Ok(())
}

pub async fn create_snippet(
    item: &LibrarySnippetItem,
    fields: SnippetFields,
    destination: &SnippetDestination<'_>,
    external_id: Option<i64>,
) -> laravel::Result<Snippet> {
    let now = laravel::now().timestamp();
    let nodal_graph = if item.snippet_type == "nodal" {
        snippet_references::item_graph(item.nodal_graph.as_ref())
    } else {
        None
    };

    create!(Snippet {
        id: ids::generate(Snippet::ID_PREFIX),
        workspace_id: destination.workspace_id.to_owned(),
        user_id: Some(destination.owner_id.to_owned()),
        label: fields.label,
        description: fields.description,
        group: fields.group,
        args: Some(item.args.clone()),
        code: item.item.code.clone().unwrap_or_default(),
        snippet_type: item.snippet_type.clone(),
        nodal_graph,
        scope: destination.scope.to_owned(),
        team_id: destination.team_id.map(str::to_owned),
        is_active: true,
        library_external_id: external_id,
        library_external_key: Some(item.item.key.clone()),
        library_namespace: Some(item.item.namespace.clone()),
        library_reference: Some(item.item.reference.clone()),
        library_source_path: Some(item.item.source_path.clone()),
        library_source_sha: Some(item.item.source_sha.clone()),
        library_source_url: Some(item.item.source_url.clone()),
        library_imported_at: Some(now),
        content_updated_at: Some(now),
    })
    .await
}

/// Points an installed snippet's `$$convention` calls at the installed snippets, then publishes it.
pub async fn rewrite_and_publish(
    snippet: &mut Snippet,
    rewrites: &Rewrites,
    publisher_id: &str,
) -> laravel::Result<()> {
    let code = snippet_references::code(&snippet.code, rewrites);
    let nodal_graph = if snippet.snippet_type == "nodal" {
        snippet_references::graph(snippet.nodal_graph.as_ref(), rewrites)
    } else {
        None
    };
    let content_updated_at = if code != snippet.code || nodal_graph != *snippet.nodal_graph {
        Some(laravel::now().timestamp())
    } else {
        snippet.content_updated_at
    };

    if code != snippet.code || nodal_graph != *snippet.nodal_graph {
        snippet
            .update_values(db::values! {
                code: code,
                nodal_graph: JsonText(nodal_graph),
                content_updated_at: content_updated_at,
            })
            .await?;
    }
    versions::publish(snippet, Some(publisher_id)).await?;

    Ok(())
}
