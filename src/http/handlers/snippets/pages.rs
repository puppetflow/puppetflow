use std::collections::HashMap;

use fancy_regex::Regex;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use crate::http::CurrentContext;
use crate::http::handlers::ai_models::summary;
use crate::models::{Flow, FlowVersion, Snippet, SnippetVersion};
use crate::proprietary::authorization::scope;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use, shared_view};
use crate::proprietary::policies::{FlowPolicy, SnippetPolicy};
use crate::proprietary::services::feature_flags;
use crate::services::explorer::ownership;
use crate::services::flow::serialization::icon_url_versioned;
use crate::services::snippet::{self, has_unpublished_changes, is_library_locked};

pub async fn index(
    CurrentContext {
        workspace,
        authorization,
        ..
    }: CurrentContext,
) -> laravel::Result<Page> {
    let is_admin = scope::is_administrator(&authorization);
    if !feature_flags::enabled("snippets_enabled").await? {
        return Ok(inertia::render(
            "Snippet/Snippets",
            props! {
                snippets => json!([]),
                teams => json!([]),
                isAdmin => is_admin,
                snippetGroups => json!([]),
            },
        ));
    }

    let snippets = Snippet::query()
        .filter(Snippet::stale.eq(false))
        .filter(shared_view(&authorization, &SharedColumns::of("snippets")))
        .with((Snippet::user, Snippet::team, Snippet::published_version))
        .order_by(Snippet::label)
        .get()
        .await?;
    let roles = ownership::owner_workspace_roles(
        &workspace.id,
        snippets.iter().filter_map(|snippet| snippet.user_id.clone()),
    )
    .await?;

    let mut groups: Vec<String> = snippets
        .iter()
        .filter_map(|snippet| snippet.group.clone())
        .filter(|group| !group.is_empty())
        .collect();
    groups.sort();
    groups.dedup();

    let snippets: Vec<Value> = snippets
        .iter()
        .map(|snippet| {
            let mut json = snippet_json(snippet, &roles, has_unpublished_changes(snippet, published(snippet)));
            for key in ["owner_workspace_role", "has_unpublished_changes"] {
                if let Some(value) = json.shift_remove(key) {
                    json.insert(key.to_owned(), value);
                }
            }
            json.insert(
                "user_id".to_owned(),
                json!(
                    snippet
                        .user
                        .try_loaded()
                        .and_then(Option::as_ref)
                        .map(|user| user.id.clone())
                ),
            );
            json.insert("library_latest_source_sha".to_owned(), Value::Null);
            json.insert("library_update_available".to_owned(), Value::Bool(false));
            Value::Object(json)
        })
        .collect();

    Ok(inertia::render(
        "Snippet/Snippets",
        props! {
            snippets => snippets,
            teams => summary::teams(&workspace.id).await?,
            isAdmin => is_admin,
            snippetGroups => groups,
        },
    ))
}

pub async fn suggestions(CurrentContext { authorization, .. }: CurrentContext) -> laravel::Result<Json<Value>> {
    if !feature_flags::enabled("snippets_enabled").await? {
        return Ok(Json(json!([])));
    }

    let snippets = usable_published(&authorization).order_by(Snippet::label).get().await?;
    let suggestions = snippets
        .iter()
        .filter_map(|snippet| {
            let version = published(snippet)?;

            Some(json!({
                "id": snippet.id,
                "label": snippet.label,
                "args": version.args.clone().unwrap_or_default(),
                "version": version.version,
                "has_unpublished_changes": has_unpublished_changes(snippet, Some(version)),
                "description": snippet.description,
                "edit_url": format!("/snippets?s={}", urlencoding(&snippet.id)),
            }))
        })
        .collect();

    Ok(Json(Value::Array(suggestions)))
}

pub async fn groups(CurrentContext { authorization, .. }: CurrentContext) -> laravel::Result<Json<Value>> {
    if !feature_flags::enabled("snippets_enabled").await? {
        return Ok(Json(json!([])));
    }

    let groups: Vec<Option<String>> = Snippet::query()
        .filter(Snippet::stale.eq(false))
        .filter(Snippet::group.is_not_null())
        .filter(Snippet::group.ne(""))
        .filter(shared_view(&authorization, &SharedColumns::of("snippets")))
        .distinct()
        .order_by(Snippet::group)
        .pluck(Snippet::group)
        .await?;

    Ok(Json(json!(groups)))
}

#[laravel::input]
#[validate(authenticated)]
pub struct ExportSnippets {
    #[validate(required, max_items(100), each(required, max_length(100), regex("^[a-zA-Z0-9_]+$")))]
    references: Vec<String>,
}

pub async fn export(
    CurrentContext { authorization, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Json<Value>> {
    if !feature_flags::enabled("snippets_enabled").await? {
        return Ok(Json(json!([])));
    }

    let input: ExportSnippets = request.validate().await?;
    let mut references = input.references;
    let mut seen = Vec::new();
    references.retain(|reference| {
        let first = !seen.contains(reference);
        seen.push(reference.clone());
        first
    });

    let snippets = usable_published(&authorization)
        .filter(Snippet::id.is_in(&references))
        .get()
        .await?;

    let exported = references
        .iter()
        .filter_map(|reference| snippets.iter().find(|snippet| snippet.id == *reference))
        .filter_map(|snippet| {
            let version = published(snippet)?;

            Some(json!({
                "id": snippet.id,
                "label": snippet.label,
                "args": version.args.clone().unwrap_or_default(),
                "description": snippet.description,
                "code": version.code.clone().unwrap_or_default(),
                "snippet_type": version.snippet_type,
                "nodal_graph": version.nodal_graph,
            }))
        })
        .collect();

    Ok(Json(Value::Array(exported)))
}

pub async fn usages(
    CurrentContext { user, workspace, .. }: CurrentContext,
    snippet: Snippet,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_stale(snippet.stale)?;
    laravel::abort_if(snippet.workspace_id != workspace.id, 404)?;
    user.authorize(SnippetPolicy::update, &snippet).await?;

    let patterns = snippet::reference_patterns(&snippet.id)?;
    let mut usages = Vec::new();

    let flows = Flow::query()
        .filter(Flow::workspace_id.eq(&snippet.workspace_id))
        .filter(Flow::code.is_not_null() | Flow::nodal_graph.expr().is_not_null())
        .with(Flow::published_version)
        .get()
        .await?;
    for flow in &flows {
        if !user.can(FlowPolicy::view, flow).await? {
            continue;
        }
        let published: Option<&FlowVersion> = flow.published_version.try_loaded().and_then(Option::as_ref);
        if uses(
            &patterns,
            flow.code.as_deref(),
            flow.nodal_graph.as_ref(),
            published.and_then(|version| version.code.as_deref()),
            published.and_then(|version| version.nodal_graph.as_ref()),
        )? {
            usages.push(json!({
                "type": "flow",
                "flow_id": flow.id,
                "flow_name": flow.name,
                "icon_type": flow.icon_type,
                "icon_value": flow.icon_value,
                "icon_color": flow.icon_color,
                "icon_url": icon_url_versioned(flow, 0),
            }));
        }
    }

    let others = Snippet::query()
        .filter(Snippet::workspace_id.eq(&snippet.workspace_id))
        .filter(Snippet::id.ne(&snippet.id))
        .filter(Snippet::stale.eq(false))
        .with(Snippet::published_version)
        .get()
        .await?;
    for other in &others {
        if !user.can(SnippetPolicy::view, other).await? {
            continue;
        }
        let version = published(other);
        if uses(
            &patterns,
            Some(&other.code),
            other.nodal_graph.as_ref(),
            version.and_then(|version| version.code.as_deref()),
            version.and_then(|version| version.nodal_graph.as_ref()),
        )? {
            usages.push(json!({ "type": "snippet", "id": other.id, "label": other.label }));
        }
    }

    Ok(Json(Value::Array(usages)))
}

fn uses(
    patterns: &[Regex],
    code: Option<&str>,
    graph: Option<&Value>,
    published_code: Option<&str>,
    published_graph: Option<&Value>,
) -> laravel::Result<bool> {
    Ok(snippet::contains_reference(code, graph, patterns)?
        || snippet::contains_reference(published_code, published_graph, patterns)?)
}

fn usable_published(
    authorization: &crate::proprietary::authorization::AuthorizationContext,
) -> laravel::db::Builder<Snippet> {
    Snippet::query()
        .filter(Snippet::is_active.eq(true))
        .filter(Snippet::stale.eq(false))
        .filter(Snippet::published_version_id.is_not_null())
        .filter(shared_use(authorization, &SharedColumns::of("snippets")))
        .with(Snippet::published_version)
}

pub(super) fn published(snippet: &Snippet) -> Option<&SnippetVersion> {
    snippet.published_version.try_loaded().and_then(Option::as_ref)
}

fn urlencoding(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// A snippet as the snippets page receives it, with its owner, team and published version loaded.
pub(super) fn snippet_json(
    snippet: &Snippet,
    roles: &HashMap<String, String>,
    has_unpublished_changes: bool,
) -> Map<String, Value> {
    let mut map = summary::attributes(
        snippet,
        &["user", "team", "published_version"],
        &[
            ("created_at", snippet.created_at.as_ref()),
            ("updated_at", snippet.updated_at.as_ref()),
            ("library_imported_at", snippet.library_imported_at.as_ref()),
            ("content_updated_at", snippet.content_updated_at.as_ref()),
        ],
    );
    map.insert(
        "has_unpublished_changes".to_owned(),
        Value::Bool(has_unpublished_changes),
    );
    summary::with_owner_role(&mut map, roles, snippet.user_id.as_deref());
    map.insert("library_locked".to_owned(), Value::Bool(is_library_locked(snippet)));
    map.insert(
        "published_version_number".to_owned(),
        json!(published(snippet).map(|version| version.version)),
    );
    map.insert(
        "user".to_owned(),
        summary::user(snippet.user.try_loaded().and_then(Option::as_ref)),
    );
    map.insert(
        "team".to_owned(),
        summary::team(snippet.team.try_loaded().and_then(Option::as_ref)),
    );
    map.insert(
        "published_version".to_owned(),
        published(snippet).map_or(Value::Null, version_json),
    );

    map
}

fn version_json(version: &SnippetVersion) -> Value {
    Value::Object(summary::attributes(
        version,
        &["snippet", "publisher"],
        &[
            ("published_at", Some(&version.published_at)),
            ("created_at", version.created_at.as_ref()),
            ("updated_at", version.updated_at.as_ref()),
        ],
    ))
}
