use laravel::db;
use laravel::http::StatusCode;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Sometimes, ValidatesRequest, invalid};
use serde_json::{Value, json};

use crate::http::CurrentContext;
use crate::http::handlers::ai_models::summary::BulkIds;
use crate::models::{Snippet, User};
use crate::proprietary::authorization::assignment;
use crate::proprietary::policies::SnippetPolicy;
use crate::proprietary::services::feature_flags;
use crate::rules::{AllowedScope, PhpArray, PhpNullableString, PhpString};
use crate::rules::{NodalGraphContext, nodal_catalog_entries, validate_nodal_graph};
use crate::services::explorer::ownership;
use crate::services::snippet::{self, arguments, has_unpublished_changes, is_library_locked, versions};
use crate::support::ids;
use crate::support::json::with_leading_keys;
use crate::support::json_column::{self, JsonText};

use super::concurrency::{Concurrency, ensure_current};
use super::pages::{published, snippet_json};

#[laravel::input]
pub struct StoreSnippet {
    #[validate(required, max_length(255))]
    label: String,
    #[validate(max_length(1000))]
    description: Option<String>,
    #[validate(max_length(255))]
    group: Option<String>,
    #[validate(max_length(500))]
    args: Option<String>,
    code: Option<String>,
    #[validate(one_of("code", "nodal"))]
    snippet_type: Sometimes<String>,
    #[validate(PhpArray)]
    nodal_graph: Option<Value>,
    #[validate(AllowedScope::owner())]
    scope: Sometimes<String>,
    team_id: Option<String>,
    is_active: Sometimes<bool>,
}

impl ValidatesRequest for StoreSnippet {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }
}

#[laravel::input]
pub struct UpdateSnippet {
    #[validate(PhpString, max_length(255))]
    label: Sometimes<String>,
    #[validate(max_length(1000))]
    description: Sometimes<Option<String>>,
    #[validate(max_length(255))]
    group: Sometimes<Option<String>>,
    #[validate(max_length(500))]
    args: Sometimes<Option<String>>,
    code: Sometimes<Option<String>>,
    #[validate(PhpArray)]
    nodal_graph: Sometimes<Option<Value>>,
    #[validate(AllowedScope::owner())]
    scope: Sometimes<String>,
    team_id: Sometimes<Option<String>>,
    #[validate(exists(User::id))]
    user_id: Sometimes<Option<String>>,
    is_active: Sometimes<bool>,
    snippet_type: Sometimes<Option<Value>>,
    #[validate(PhpNullableString)]
    client_updated_at: Sometimes<Option<Value>>,
    force_current_version: Sometimes<bool>,
}

impl ValidatesRequest for UpdateSnippet {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }
}

/// The attribute order of a snippet PHP just inserted and published.
const CREATED_SNIPPET_KEYS: &[&str] = &[
    "workspace_id",
    "user_id",
    "label",
    "description",
    "group",
    "args",
    "code",
    "snippet_type",
    "nodal_graph",
    "scope",
    "team_id",
    "is_active",
    "id",
    "content_updated_at",
    "updated_at",
    "created_at",
    "published_version_id",
    "has_unpublished_changes",
    "owner_workspace_role",
    "library_locked",
    "published_version_number",
    "published_version",
];

/// The columns that a freshly inserted snippet doesn't hold until it's read back.
const UNSET_SNIPPET_KEYS: &[&str] = &[
    "library_external_id",
    "library_external_key",
    "library_namespace",
    "library_reference",
    "library_source_path",
    "library_source_sha",
    "library_source_url",
    "library_imported_at",
    "stale",
];

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("snippets_enabled").await?;
    let input: StoreSnippet = request.validate().await?;
    if let Some(graph) = &input.nodal_graph {
        nodal_graph_errors(graph)?;
    }

    let workspace_id = workspace.id.as_str();
    let team_id = ownership::resolve_workspace_team_id(input.team_id.as_deref(), workspace_id).await?;
    let snippet_type = input
        .snippet_type
        .present()
        .cloned()
        .unwrap_or_else(|| "code".to_owned());
    if snippet_type == "nodal" {
        if input.nodal_graph.is_none() {
            invalid!(nodal_graph => "The nodal graph field is required.");
        }
        arguments::validate(input.args.as_deref().unwrap_or_default())?;
        if input.code.as_deref().unwrap_or_default().trim().is_empty() {
            invalid!(code => "Nodal snippets must include compiled code.");
        }
    }
    let nodal_graph = if snippet_type == "nodal" {
        input.nodal_graph.clone()
    } else {
        None
    };

    let scope = input.scope.present().cloned().unwrap_or_else(|| "owner".to_owned());
    let team_id = if scope == "team" { team_id } else { None };
    assignment::validate(workspace_id, &user.id, &scope, team_id.as_deref(), None, None).await?;

    let snippet = db::transaction_with_attempts(3, async |_| {
        let mut snippet = create!(Snippet {
            id: ids::generate(Snippet::ID_PREFIX),
            workspace_id: workspace_id,
            user_id: Some(user.id.clone()),
            label: &input.label,
            description: input.description.clone(),
            group: input
                .group
                .as_deref()
                .map(str::trim)
                .filter(|group| !group.is_empty())
                .map(str::to_owned),
            args: Some(input.args.clone().unwrap_or_default()),
            code: input.code.clone().unwrap_or_default(),
            snippet_type: &snippet_type,
            nodal_graph: nodal_graph.clone(),
            scope: &scope,
            team_id: team_id.clone(),
            is_active: input.is_active.present().copied().unwrap_or(true),
            content_updated_at: Some(laravel::now()),
        })
        .await?;
        versions::publish(&mut snippet, Some(&user.id)).await?;

        Ok(snippet)
    })
    .await?;

    let snippet = loaded(snippet).await?;
    let roles = ownership::owner_workspace_roles(workspace_id, snippet.user_id.clone()).await?;

    let mut body = snippet_json(&snippet, &roles, false);
    for key in UNSET_SNIPPET_KEYS {
        body.shift_remove(*key);
    }

    Ok((
        StatusCode::CREATED,
        Json(with_leading_keys(Value::Object(body), CREATED_SNIPPET_KEYS)),
    )
        .into_response())
}

pub async fn update(
    CurrentContext { user, workspace, .. }: CurrentContext,
    snippet: Snippet,
    request: Request,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("snippets_enabled").await?;
    feature_flags::abort_if_stale(snippet.stale)?;
    laravel::abort_if(snippet.workspace_id != workspace.id, 404)?;
    user.authorize(SnippetPolicy::update, &snippet).await?;

    let mut input: UpdateSnippet = request.validate().await?;
    if let Sometimes::Present(snippet_type) = &input.snippet_type
        && snippet_type.as_ref().and_then(Value::as_str) != Some(snippet.snippet_type.as_str())
    {
        return Err(laravel::abort_with(
            422,
            "Snippet type cannot be changed after creation.",
        ));
    }
    if let Sometimes::Present(Some(graph)) = &input.nodal_graph {
        nodal_graph_errors(graph)?;
    }

    if let Sometimes::Present(team_id) = &input.team_id {
        input.team_id =
            Sometimes::Present(ownership::resolve_workspace_team_id(team_id.as_deref(), &snippet.workspace_id).await?);
    }
    if snippet.snippet_type == "nodal"
        && let Sometimes::Present(args) = &input.args
    {
        arguments::validate(args.as_deref().unwrap_or_default())?;
    }
    if snippet.snippet_type == "code" && matches!(input.nodal_graph, Sometimes::Present(Some(_))) {
        return Err(laravel::abort_with(422, "Code snippets cannot contain a nodal graph."));
    }
    if snippet.snippet_type == "nodal" {
        if input.nodal_graph.is_null() {
            invalid!(nodal_graph => "Nodal snippets must keep their nodal graph.");
        }
        if let Sometimes::Present(code) = &input.code
            && code.as_deref().unwrap_or_default().trim().is_empty()
        {
            invalid!(code => "Nodal snippets must include compiled code.");
        }
    }

    let scope_changed = input.scope.present().is_some_and(|scope| *scope != snippet.scope);
    let team_changed = input
        .team_id
        .present()
        .is_some_and(|team_id| *team_id != snippet.team_id);
    if scope_changed || team_changed {
        user.authorize(SnippetPolicy::manage_scope, &snippet).await?;
    }

    let target_scope = input.scope.present().cloned().unwrap_or_else(|| snippet.scope.clone());
    let mut target_team_id = None;
    if target_scope == "team" {
        target_team_id = input
            .team_id
            .present()
            .cloned()
            .flatten()
            .or_else(|| snippet.team_id.clone());
        input.team_id = Sometimes::Present(target_team_id.clone());
    } else if !input.scope.is_missing() || !input.team_id.is_missing() {
        input.team_id = Sometimes::Present(None);
    }

    let fallback_owner = snippet.user_id.clone().unwrap_or_else(|| user.id.clone());
    let owner_id = ownership::resolve_owner_id(
        &user,
        &snippet.workspace_id,
        &fallback_owner,
        input.user_id.present().and_then(Option::as_deref),
        "user_id",
    )
    .await?;

    let mut code = input.code.present().map(|code| code.clone().unwrap_or_default());
    let mut args = input.args.present().cloned();
    let mut nodal_graph = input.nodal_graph.present().cloned();
    if is_library_locked(&snippet) {
        if let Some(locked_code) = code.take()
            && locked_code != snippet.code
        {
            return Err(laravel::abort_with(
                423,
                "Duplicate this library snippet before editing its code.",
            ));
        }
        if let Some(locked_args) = args.take()
            && locked_args.unwrap_or_default() != snippet.args.clone().unwrap_or_default()
        {
            return Err(laravel::abort_with(
                423,
                "Duplicate this library snippet before editing its arguments.",
            ));
        }
        if let Some(locked_graph) = nodal_graph.take()
            && locked_graph != *snippet.nodal_graph
        {
            return Err(laravel::abort_with(
                423,
                "Duplicate this library snippet before editing its graph.",
            ));
        }
    }

    let concurrency = Concurrency {
        client_updated_at: input
            .client_updated_at
            .present()
            .cloned()
            .flatten()
            .and_then(|value| value.as_str().map(str::to_owned)),
        force_current_version: input.force_current_version.present().copied().map(Value::Bool),
    };
    let user_id_present = matches!(input.user_id, Sometimes::Present(Some(_)));
    let snippet_id = snippet.id.clone();
    let snippet = db::transaction_with_attempts(3, async |_| {
        let mut locked = Snippet::query()
            .filter(Snippet::id.eq(&snippet_id))
            .lock_for_update()
            .first()
            .await?
            .or_abort(404)?;
        ensure_current(
            &concurrency,
            &locked,
            "This snippet was updated by someone else. Reload the latest version before saving.",
        )?;
        assignment::validate(
            &locked.workspace_id,
            &owner_id,
            &target_scope,
            target_team_id.as_deref(),
            None,
            None,
        )
        .await?;

        let changed = input.label.present().is_some_and(|label| *label != locked.label)
            || input
                .description
                .present()
                .is_some_and(|description| *description != locked.description)
            || input.group.present().is_some_and(|group| *group != locked.group)
            || args.as_ref().is_some_and(|args| *args != locked.args)
            || code.as_ref().is_some_and(|code| *code != locked.code)
            || nodal_graph
                .as_ref()
                .is_some_and(|nodal_graph| *nodal_graph != *locked.nodal_graph)
            || input.scope.present().is_some_and(|scope| *scope != locked.scope)
            || input
                .team_id
                .present()
                .is_some_and(|team_id| *team_id != locked.team_id)
            || (user_id_present && locked.user_id.as_deref() != Some(owner_id.as_str()))
            || input
                .is_active
                .present()
                .is_some_and(|is_active| *is_active != locked.is_active);

        json_column::update(&mut locked, |locked| {
            if let Sometimes::Present(label) = &input.label {
                locked.label = label.clone();
            }
            if let Sometimes::Present(description) = &input.description {
                locked.description = description.clone();
            }
            if let Sometimes::Present(group) = &input.group {
                locked.group = group.clone();
            }
            if let Some(args) = &args {
                locked.args = args.clone();
            }
            if let Some(code) = &code {
                locked.code = code.clone();
            }
            if let Some(nodal_graph) = &nodal_graph {
                locked.nodal_graph = JsonText(nodal_graph.clone());
            }
            if let Sometimes::Present(scope) = &input.scope {
                locked.scope = scope.clone();
            }
            if let Sometimes::Present(team_id) = &input.team_id {
                locked.team_id = team_id.clone();
            }
            if user_id_present {
                locked.user_id = Some(owner_id.clone());
            }
            if let Sometimes::Present(is_active) = input.is_active {
                locked.is_active = is_active;
            }
            if changed {
                locked.content_updated_at = Some(laravel::now().timestamp());
            }
        })
        .await?;

        Ok(locked)
    })
    .await?;

    let snippet = loaded(snippet).await?;
    let has_changes = has_unpublished_changes(&snippet, published(&snippet));
    let roles = ownership::owner_workspace_roles(&snippet.workspace_id, snippet.user_id.clone()).await?;

    Ok(Json(Value::Object(snippet_json(&snippet, &roles, has_changes))))
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    snippet: Snippet,
) -> laravel::Result<Json<Value>> {
    laravel::abort_if(snippet.workspace_id != workspace.id, 404)?;
    user.authorize(SnippetPolicy::delete, &snippet).await?;

    if snippet::usage_count(&snippet, &[]).await? > 0 {
        return Err(laravel::abort_with(
            422,
            "This snippet cannot be deleted because it is still used by a flow or another snippet.",
        ));
    }
    snippet.delete().await?;

    Ok(Json(json!({ "message": "Snippet deleted." })))
}

pub async fn destroy_batch(
    CurrentContext { user, workspace, .. }: CurrentContext,
    Valid(input): Valid<BulkIds>,
) -> laravel::Result<Json<Value>> {
    input.ensure_exist("snippets", &workspace.id).await?;

    let snippets = Snippet::query()
        .filter(Snippet::id.is_in(&input.ids))
        .order_by(Snippet::id)
        .get()
        .await?;
    for snippet in &snippets {
        user.authorize(SnippetPolicy::delete, snippet).await?;
    }

    let selected: Vec<String> = snippets.iter().map(|snippet| snippet.id.clone()).collect();
    for snippet in &snippets {
        if snippet::usage_count(snippet, &selected).await? > 0 {
            return Err(laravel::abort_with(
                422,
                format!(
                    "The snippet \"{}\" cannot be deleted because it is still in use.",
                    snippet.label
                ),
            ));
        }
    }

    let count = snippets.len();
    db::transaction_with_attempts(3, async |_| {
        for snippet in snippets.clone() {
            snippet.delete().await?;
        }

        Ok(())
    })
    .await?;

    let message = if count == 1 {
        "Snippet deleted.".to_owned()
    } else {
        format!("{count} snippets deleted.")
    };

    Ok(Json(json!({ "message": message })))
}

/// Reports the nodal graph errors of the function graph rule.
fn nodal_graph_errors(graph: &Value) -> laravel::Result<()> {
    if !graph.is_object() && !graph.is_array() {
        invalid!(nodal_graph => "The nodal graph field must be an array.");
    }
    if let Err(message) = validate_nodal_graph(graph, NodalGraphContext::Function, false, nodal_catalog_entries()?) {
        return Err(InvalidInput::new().with("nodal_graph", message).into());
    }

    Ok(())
}

pub(super) async fn loaded(snippet: Snippet) -> laravel::Result<Snippet> {
    let mut snippet = snippet.fresh().await?.unwrap_or(snippet);
    snippet
        .load((Snippet::user, Snippet::team, Snippet::published_version))
        .await?;

    Ok(snippet)
}
