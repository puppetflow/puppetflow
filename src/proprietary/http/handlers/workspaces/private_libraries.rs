// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::db;
use laravel::http::StatusCode;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Rule, Rules, Sometimes, ValidatesRequest};
use serde_json::{Value, json};

use crate::dto::library::LibraryManifest;
use crate::http::CurrentContext;
use crate::http::handlers::workspaces::shared::{iso8601, names, summary, summary_id};
use crate::models::{Flow, Snippet, User, Workspace};
use crate::proprietary::authorization::assignment;
use crate::proprietary::models::PrivateLibrary;
use crate::proprietary::policies::WorkspacePolicy;
use crate::proprietary::services::feature_flags;
use crate::services::explorer::ownership;
use crate::services::flow::persistence;
use crate::services::library::catalog;

#[laravel::input]
pub struct PrivateLibraryForm {
    #[validate(required, max_length(255))]
    label: String,
    #[validate(max_length(1000))]
    description: Sometimes<Option<String>>,
    #[validate(required, max_length(1000), regex(r"github\.com[:/][^/]+/[^/]+"))]
    url: String,
    #[validate(max_length(255), regex(r"\A[A-Za-z0-9._/-]+\n?\z"))]
    branch: Option<String>,
    #[validate(required)]
    visibility: String,
    #[validate(exists(User::id))]
    user_id: Option<String>,
    team_id: Option<String>,
    #[validate(max_length(255))]
    group: Option<String>,
}

impl ValidatesRequest for PrivateLibraryForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        Ok(request.authenticated().await?)
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field(
            "visibility",
            [Rule::one_of(feature_flags::allowed_scopes("owner").await?)],
        ))
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct DestroyPrivateLibrary {
    delete_imports: Sometimes<bool>,
}

pub async fn store(context: CurrentContext, request: Request) -> laravel::Result<Response> {
    abort_if_disabled().await?;
    let CurrentContext { user, workspace, .. } = context;
    user.authorize(WorkspacePolicy::update, &workspace).await?;
    let form: PrivateLibraryForm = request.validate().await?;
    let requested_team_id = ownership::resolve_workspace_team_id(form.team_id.as_deref(), &workspace.id).await?;
    let group = trimmed(form.group.as_deref());
    let branch = trimmed(form.branch.as_deref()).unwrap_or_else(|| "main".to_owned());
    let owner_id =
        ownership::resolve_owner_id(&user, &workspace.id, &user.id, form.user_id.as_deref(), "user_id").await?;
    let team_id = (form.visibility == "team").then_some(requested_team_id).flatten();

    let stored = db::transaction(async |_| {
        assignment::validate(
            &workspace.id,
            &owner_id,
            &form.visibility,
            team_id.as_deref(),
            None,
            None,
        )
        .await?;

        let library = create!(PrivateLibrary {
            label: &form.label,
            description: form.description.present().cloned().flatten(),
            url: &form.url,
            visibility: &form.visibility,
            workspace_id: &workspace.id,
            user_id: Some(owner_id.clone()),
            team_id: team_id.clone(),
            group: group.clone(),
            branch: &branch,
            ..
        })
        .await?;

        catalog::refresh_private_library(library).await
    })
    .await;

    match stored {
        Ok(library) => Ok((StatusCode::CREATED, Json(serialize(&library).await?)).into_response()),
        Err(error) => failure(error),
    }
}

pub async fn update(
    context: CurrentContext,
    private_library: PrivateLibrary,
    request: Request,
) -> laravel::Result<Response> {
    abort_if_disabled().await?;
    feature_flags::abort_if_stale(private_library.stale)?;
    let CurrentContext { user, workspace, .. } = context;
    user.authorize(WorkspacePolicy::update, &workspace).await?;
    abort_unless_current_workspace(&private_library, &workspace)?;

    let workspace_id = private_library.workspace_id.clone();
    let form: PrivateLibraryForm = request.validate().await?;
    let requested_team_id = ownership::resolve_workspace_team_id(form.team_id.as_deref(), &workspace_id).await?;
    let group = trimmed(form.group.as_deref());
    let next_branch =
        trimmed(form.branch.as_deref().or(Some(private_library.branch.as_str()))).unwrap_or_else(|| "main".to_owned());
    let url_changed = form.url != private_library.url;
    let fallback_owner_id = private_library.user_id.clone().unwrap_or_else(|| user.id.clone());
    let owner_id = ownership::resolve_owner_id(
        &user,
        &workspace_id,
        &fallback_owner_id,
        form.user_id.as_deref(),
        "user_id",
    )
    .await?;
    let team_id = if form.visibility == "team" {
        requested_team_id.or_else(|| private_library.team_id.clone())
    } else {
        None
    };
    let current_branch = if private_library.branch.is_empty() {
        "main"
    } else {
        private_library.branch.as_str()
    };
    let branch_changed = next_branch != current_branch;

    let updated = db::transaction(async |_| {
        assignment::validate(
            &workspace_id,
            &owner_id,
            &form.visibility,
            team_id.as_deref(),
            None,
            None,
        )
        .await?;

        let mut library = private_library.clone();
        let description = match form.description.present() {
            Some(description) => description.clone(),
            None => library.description.clone(),
        };
        update!(library {
            label: &form.label,
            description,
            url: &form.url,
            visibility: &form.visibility,
            user_id: Some(owner_id.clone()),
            team_id: team_id.clone(),
            group: group.clone(),
            branch: &next_branch,
        })
        .await?;

        if url_changed || branch_changed {
            catalog::refresh_private_library(library).await
        } else {
            Ok(library)
        }
    })
    .await;

    match updated {
        Ok(library) => {
            let fresh = library.fresh().await?.unwrap_or(library);

            Ok(Json(serialize(&fresh).await?).into_response())
        }
        Err(error) => failure(error),
    }
}

pub async fn refresh(context: CurrentContext, private_library: PrivateLibrary) -> laravel::Result<Response> {
    abort_if_disabled().await?;
    feature_flags::abort_if_stale(private_library.stale)?;
    context
        .user
        .authorize(WorkspacePolicy::update, &context.workspace)
        .await?;
    abort_unless_current_workspace(&private_library, &context.workspace)?;

    match catalog::refresh_private_library(private_library).await {
        Ok(library) => Ok(Json(serialize(&library).await?).into_response()),
        Err(error) => Ok(message(error)),
    }
}

pub async fn destroy(
    context: CurrentContext,
    private_library: PrivateLibrary,
    request: Request,
) -> laravel::Result<Json<Value>> {
    context
        .user
        .authorize(WorkspacePolicy::update, &context.workspace)
        .await?;
    abort_unless_current_workspace(&private_library, &context.workspace)?;
    let form: DestroyPrivateLibrary = request.validate().await?;

    if form.delete_imports.present().copied().unwrap_or(false) {
        let linked_key = format!("private:{}:%", private_library.id);
        let flows = Flow::query()
            .filter(Flow::workspace_id.eq(&private_library.workspace_id))
            .filter(Flow::library_external_key.like(&linked_key))
            .get()
            .await?;
        for flow in flows {
            persistence::delete(flow).await?;
        }
        Snippet::query()
            .filter(Snippet::workspace_id.eq(&private_library.workspace_id))
            .filter(Snippet::library_external_key.like(&linked_key))
            .delete()
            .await?;
    }

    private_library.delete().await?;

    Ok(Json(json!({ "message": "Private library deleted." })))
}

/// The library as the workspace settings page lists it.
pub(crate) async fn serialize_all(libraries: &[PrivateLibrary], count_raw_items: bool) -> laravel::Result<Vec<Value>> {
    let owners = names("users", libraries.iter().map(|library| library.user_id.clone())).await?;
    let teams = names(
        "workspace_teams",
        libraries.iter().map(|library| library.team_id.clone()),
    )
    .await?;

    Ok(libraries
        .iter()
        .map(|library| {
            let items_count = if count_raw_items {
                library
                    .manifest
                    .as_ref()
                    .and_then(|manifest| manifest.get("items"))
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len)
            } else {
                match &library.manifest {
                    Some(manifest) if manifest.is_object() || manifest.is_array() => {
                        LibraryManifest::from_array(manifest).items.len()
                    }
                    _ => LibraryManifest::empty().items.len(),
                }
            };

            json!({
                "id": library.id,
                "label": library.label,
                "description": library.description,
                "url": library.url,
                "visibility": library.visibility,
                "user_id": summary_id(&owners, library.user_id.as_deref()),
                "team_id": summary_id(&teams, library.team_id.as_deref()),
                "group": library.group,
                "repo": library.repo,
                "branch": library.branch,
                "cached_at": library.cached_at.as_ref().map(iso8601),
                "last_error": library.last_error,
                "items_count": items_count,
                "owner": summary(&owners, library.user_id.as_deref()),
                "team": summary(&teams, library.team_id.as_deref()),
            })
        })
        .collect())
}

async fn serialize(library: &PrivateLibrary) -> laravel::Result<Value> {
    Ok(serialize_all(std::slice::from_ref(library), false)
        .await?
        .pop()
        .unwrap_or(Value::Null))
}

/// Validation errors keep their usual response; any other failure becomes a 422 with its message.
fn failure(error: laravel::Error) -> laravel::Result<Response> {
    if error.is::<InvalidInput>() {
        return Err(error);
    }

    Ok(message(error))
}

fn message(error: laravel::Error) -> Response {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({ "message": error.to_string() })),
    )
        .into_response()
}

async fn abort_if_disabled() -> laravel::Result<()> {
    feature_flags::abort_if_disabled("private_libraries_enabled").await
}

fn abort_unless_current_workspace(library: &PrivateLibrary, workspace: &Workspace) -> laravel::Result<()> {
    if library.workspace_id != workspace.id {
        return Err(laravel::abort(404));
    }

    Ok(())
}

fn trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}
