use std::collections::HashSet;

use laravel::auth::Authorizable;
use laravel::validation::InvalidInput;
use serde_json::Value;

use crate::models::{Snippet, User};
use crate::proprietary::policies::SnippetPolicy;
use crate::services::library::snippet_references::{self, Rewrites};
use crate::services::snippet::{arguments, versions};
use crate::support::ids;
use crate::support::json_column::{self, JsonText};

/// Who owns the snippets an import creates.
pub struct Owner<'a> {
    pub workspace_id: &'a str,
    pub owner_id: &'a str,
    pub scope: &'a str,
    pub team_id: Option<&'a str>,
}

/// Creates the exported snippets a flow archive carries, reusing the ones that still exist and are
/// usable in this workspace. Returns the created snippet id of each source snippet id.
pub async fn import(schemas: &[Value], actor: &User, owner: &Owner<'_>) -> laravel::Result<Rewrites> {
    if schemas.is_empty() {
        return Ok(Rewrites::new());
    }

    let source_ids: Vec<String> = schemas.iter().map(|schema| text(schema.get("source_id"))).collect();
    let candidates = Snippet::query()
        .filter(Snippet::workspace_id.eq(owner.workspace_id))
        .filter(Snippet::is_active.eq(true))
        .filter(Snippet::stale.eq(false))
        .filter(Snippet::published_version_id.is_not_null())
        .filter(Snippet::id.is_in(&source_ids))
        .get()
        .await?;
    let mut reusable = HashSet::new();
    for snippet in candidates {
        if actor.can(SnippetPolicy::r#use, &snippet).await? {
            reusable.insert(snippet.id);
        }
    }
    let missing: Vec<&Value> = schemas
        .iter()
        .filter(|schema| !reusable.contains(&text(schema.get("source_id"))))
        .collect();
    if missing.is_empty() {
        return Ok(Rewrites::new());
    }

    actor.authorize(SnippetPolicy::create, ()).await?;

    let mut rewrites = Rewrites::new();
    let mut created = Vec::new();
    for schema in missing {
        let snippet_type = text(schema.get("snippet_type"));
        let label = text(schema.get("label"));
        let code = text(schema.get("code"));
        let args = text(schema.get("args"));
        let nodal_graph = if snippet_type == "nodal" {
            schema.get("nodal_graph").filter(|graph| !graph.is_null()).cloned()
        } else {
            None
        };
        if snippet_type == "nodal" {
            if nodal_graph.is_none() || code.trim().is_empty() {
                return Err(InvalidInput::new()
                    .with(
                        "snippet_schemas",
                        format!("The nodal snippet \"{label}\" must include a graph and compiled code."),
                    )
                    .into());
            }
            arguments::validate(&args)?;
        }

        let snippet = Snippet::create()
            .id(ids::generate(Snippet::ID_PREFIX))
            .workspace_id(owner.workspace_id.to_owned())
            .user_id(Some(owner.owner_id.to_owned()))
            .label(label)
            .description(schema.get("description").and_then(Value::as_str).map(str::to_owned))
            .group(None::<String>)
            .args(Some(args))
            .code(code)
            .snippet_type(snippet_type)
            .nodal_graph(nodal_graph)
            .scope(owner.scope.to_owned())
            .team_id(
                (owner.scope == "team")
                    .then(|| owner.team_id.map(str::to_owned))
                    .flatten(),
            )
            .is_active(true)
            .content_updated_at(Some(laravel::now().timestamp()))
            .await?;
        rewrites.insert(text(schema.get("source_id")), snippet.id.clone());
        created.push(snippet);
    }

    for mut snippet in created {
        let code = snippet_references::code(&snippet.code, &rewrites);
        let nodal_graph = if snippet.snippet_type == "nodal" {
            snippet_references::graph(snippet.nodal_graph.as_ref(), &rewrites)
        } else {
            None
        };
        let content_changed = code != snippet.code || nodal_graph != *snippet.nodal_graph;
        json_column::update(&mut snippet, |snippet| {
            if content_changed {
                snippet.content_updated_at = Some(laravel::now().timestamp());
            }
            snippet.code = code;
            snippet.nodal_graph = JsonText(nodal_graph);
        })
        .await?;
        versions::publish(&mut snippet, Some(&actor.id)).await?;
    }

    Ok(rewrites)
}

fn text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}
