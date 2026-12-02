use laravel::db;
use laravel::model::{create, update};
use serde_json::Value;

use crate::dto::library::{LibraryFlowItem, LibrarySnippetItem};
use crate::models::{Flow, FlowVersion, Snippet};
use crate::services::library::snippet_references::{self, Rewrites};
use crate::services::library::snippet_versions;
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

pub struct FlowFields<'a> {
    pub name: String,
    pub description: Option<String>,
    pub code: String,
    pub nodal_graph: Option<Value>,
    pub default_inputs: Option<Value>,
    pub workspace_id: &'a str,
    pub owner_id: &'a str,
    pub visibility: &'a str,
    pub team_id: Option<&'a str>,
    pub folder_id: Option<&'a str>,
    pub workspace_folder_id: Option<&'a str>,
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

    Ok(create!(Snippet {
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
    .await?)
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
    let content_updated_at = if code != snippet.code || nodal_graph != snippet.nodal_graph {
        Some(laravel::now().timestamp())
    } else {
        snippet.content_updated_at
    };

    update!(snippet {
        code,
        nodal_graph,
        content_updated_at,
    })
    .await?;
    snippet_versions::publish(snippet, Some(publisher_id)).await?;

    Ok(())
}

/// Inserts a library flow as published, with its first version.
pub async fn create_flow(
    item: &LibraryFlowItem,
    fields: FlowFields<'_>,
    external_id: Option<i64>,
) -> laravel::Result<Flow> {
    let now = laravel::now().timestamp();
    let mut flow = create!(Flow {
        id: ids::generate(Flow::ID_PREFIX),
        name: fields.name,
        description: fields.description,
        code: Some(fields.code),
        source_type: "library".to_owned(),
        flow_type: item.flow_type.clone(),
        nodal_graph: fields.nodal_graph,
        default_inputs: fields.default_inputs,
        blueprint_input_definitions: Some(serde_json::to_value(&item.input_definitions)?),
        workspace_id: fields.workspace_id.to_owned(),
        owner_id: fields.owner_id.to_owned(),
        visibility: fields.visibility.to_owned(),
        team_id: fields.team_id.map(str::to_owned),
        folder_id: fields.folder_id.map(str::to_owned),
        workspace_folder_id: fields.workspace_folder_id.map(str::to_owned),
        is_published: true,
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
    .await?;

    let version = create!(FlowVersion {
        flow_id: flow.id.clone(),
        version: 1,
        code: flow.code.clone(),
        nodal_graph: if flow.flow_type == "nodal" {
            flow.nodal_graph.clone()
        } else {
            None
        },
        flow_type: flow.flow_type.clone(),
        published_by: Some(flow.owner_id.clone()),
        published_at: now,
    })
    .await?;
    Flow::query()
        .filter(Flow::id.eq(&flow.id))
        .update_values(db::values! { published_version_id: version.id })
        .await?;
    flow.published_version_id = Some(version.id);

    Ok(flow)
}
