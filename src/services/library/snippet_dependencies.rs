use std::collections::{HashSet, VecDeque};

use indexmap::IndexMap;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::Value;

use crate::dto::library::{LibraryBlueprint, LibrarySnippetItem};
use crate::models::{Snippet, User};
use crate::proprietary::authorization::assignment;
use crate::proprietary::policies::SnippetPolicy;
use crate::services::library::install::{self, SnippetDestination, SnippetFields};
use crate::services::library::snippet_references::{self, Rewrites};

/// Installs the blueprint snippets that `code` and `graph` call, directly or through other
/// snippets, and that the workspace doesn't have yet. Returns the conventions of every installed
/// dependency mapped to its snippet ID.
pub async fn ensure_for_resource(
    blueprint: &LibraryBlueprint,
    code: Option<&str>,
    graph: Option<&Value>,
    actor: &User,
    destination: &SnippetDestination<'_>,
    external_id: Option<i64>,
) -> laravel::Result<Rewrites> {
    let mut available: IndexMap<String, &LibrarySnippetItem> = IndexMap::new();
    for item in &blueprint.snippets {
        let convention = snippet_references::convention(namespace_of(item), &item.item.reference);
        if available.contains_key(&convention) {
            return Err(invalid(format!(
                "Multiple snippets resolve to the library reference \"{convention}\"."
            )));
        }
        available.insert(convention, item);
    }

    if available.is_empty() {
        return Ok(Rewrites::new());
    }

    let mut namespaces: Vec<String> = Vec::new();
    for item in &blueprint.snippets {
        let namespace = namespace_of(item).to_owned();
        if !namespaces.contains(&namespace) {
            namespaces.push(namespace);
        }
    }
    let mut installed =
        snippet_references::map_for_workspace(destination.workspace_id, actor, Some(&namespaces), None).await?;
    let library_prefixes: Vec<String> = namespaces
        .iter()
        .map(|namespace| snippet_references::convention(namespace, ""))
        .collect();
    let mut required: IndexMap<String, &LibrarySnippetItem> = IndexMap::new();
    let mut checked: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<String> = snippet_references::references(code, graph).into();

    while let Some(convention) = queue.pop_front() {
        if !checked.insert(convention.clone()) {
            continue;
        }

        if let Some(snippet_id) = installed.get(&convention) {
            if let Some(snippet) = Snippet::find(snippet_id.clone()).await?
                && !covers_destination(&snippet, destination)
            {
                return Err(invalid(format!(
                    "The installed dependency \"{convention}\" is not visible to this flow."
                )));
            }

            continue;
        }

        let Some(dependency) = available.get(&convention).copied() else {
            if library_prefixes
                .iter()
                .any(|prefix| convention.starts_with(prefix.as_str()))
            {
                return Err(invalid(format!(
                    "The library dependency \"{convention}\" is missing from this blueprint."
                )));
            }

            continue;
        };

        queue.extend(snippet_references::references(
            dependency.item.code.as_deref(),
            snippet_references::item_graph(dependency.nodal_graph.as_ref()).as_ref(),
        ));
        required.insert(convention, dependency);
    }

    if required.is_empty() {
        return Ok(installed);
    }

    actor.authorize(SnippetPolicy::create, ()).await?;
    assignment::validate(
        destination.workspace_id,
        destination.owner_id,
        destination.scope,
        destination.team_id,
        None,
        None,
    )
    .await?;

    let team_id = if destination.scope == "team" {
        destination.team_id
    } else {
        None
    };
    let snippet_destination = SnippetDestination {
        team_id,
        ..*destination
    };
    let mut created: Vec<Snippet> = Vec::new();
    for (convention, item) in required {
        install::ensure_nodal_snippet_compiled(item)?;
        let snippet = install::create_snippet(
            item,
            SnippetFields {
                label: item.item.label.clone(),
                description: item.item.description.clone().or_else(|| blueprint.description.clone()),
                group: blueprint.category.clone(),
            },
            &snippet_destination,
            external_id,
        )
        .await?;
        installed.insert(convention, snippet.id.clone());
        created.push(snippet);
    }

    for snippet in &mut created {
        install::rewrite_and_publish(snippet, &installed, &actor.id).await?;
    }

    Ok(installed)
}

/// Whether an installed snippet is usable wherever a resource with this destination is visible.
pub fn covers_destination(snippet: &Snippet, destination: &SnippetDestination<'_>) -> bool {
    if snippet.scope == "workspace" {
        return true;
    }
    if destination.scope == "team" {
        return snippet.scope == "team" && snippet.team_id.as_deref() == destination.team_id;
    }

    destination.scope == "owner" && snippet.scope == "owner" && snippet.user_id.as_deref() == Some(destination.owner_id)
}

pub(crate) fn namespace_of(item: &LibrarySnippetItem) -> &str {
    let namespace = item.item.namespace.as_str();
    if namespace.is_empty() || namespace == "0" {
        "library"
    } else {
        namespace
    }
}

pub(crate) fn invalid(message: String) -> laravel::Error {
    InvalidInput::new().with("library", message).into()
}
