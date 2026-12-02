use laravel::auth::Authorizable;
use laravel::db;
use laravel::http::StatusCode;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::{Sometimes, ValidatesRequest};

use super::{current_workspace_id, given, redirect_back};
use crate::http::CurrentContext;
use crate::models::{MediaFolder, User};
use crate::proprietary::policies::MediaFolderPolicy;
use crate::rules::{AllowedScope, ExistsInWorkspace, PhpBoolean, php_bool};
use crate::services::media::placement::{self, FolderChanges, LocationInput};
use crate::services::media::storage;
use crate::support::ids;
use serde_json::Value;

#[laravel::input]
pub struct StoreMediaFolder {
    #[validate(required, max_length(255))]
    pub name: String,
    #[validate(ExistsInWorkspace::id("media_folders"))]
    pub parent_id: Option<String>,
    #[validate(ExistsInWorkspace::id("workspace_teams"))]
    pub team_id: Option<String>,
    #[validate(AllowedScope::owner())]
    pub visibility: Sometimes<String>,
    #[validate(PhpBoolean)]
    pub is_shared: Sometimes<Value>,
    pub owner_id: Option<String>,
}

impl ValidatesRequest for StoreMediaFolder {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }
}

#[laravel::input]
pub struct UpdateMediaFolder {
    #[validate(required, max_length(255))]
    pub name: Sometimes<String>,
    #[validate(min_value(0))]
    pub sort_order: Sometimes<i32>,
}

impl ValidatesRequest for UpdateMediaFolder {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let folder: MediaFolder = request.model("media_folder").await?;

        Ok(
            folder.workspace_id == current_workspace_id(request)
                && user.can(MediaFolderPolicy::update, &folder).await?,
        )
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct MoveMediaFolder {
    pub parent_id: Option<String>,
    #[validate(one_of("owner", "workspace", "team"))]
    pub scope: Sometimes<String>,
    pub team_id: Option<String>,
    pub owner_id: Option<String>,
    pub change_visibility: Sometimes<bool>,
}

/// Creates a folder in the explorer location: `parent_id`, `team_id` (team root), `is_shared`
/// (workspace root) or `owner_id` (on behalf).
pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    let wants_json = request.wants_json();
    let input: StoreMediaFolder = request.validate().await?;
    let location = placement::resolve_location(
        &user,
        &workspace.id,
        &LocationInput {
            folder_id: input.parent_id,
            team_id: input.team_id,
            visibility: input.visibility.present().cloned(),
            is_shared: input.is_shared.present().is_some_and(php_bool),
            owner_id: input.owner_id,
        },
    )
    .await?;

    let folder = create!(MediaFolder {
        id: ids::generate(MediaFolder::ID_PREFIX),
        workspace_id: &workspace.id,
        user_id: &location.user_id,
        visibility: &location.visibility,
        team_id: location.team_id.clone(),
        parent_id: location.folder_id.clone(),
        name: input.name,
    })
    .await?;

    folder_response(wants_json, &folder, "Folder created.", StatusCode::CREATED).await
}

/// Renames or reorders a folder. Moves go through [`r#move`].
pub async fn update(
    CurrentContext { user, .. }: CurrentContext,
    mut folder: MediaFolder,
    request: Request,
) -> laravel::Result<Response> {
    let wants_json = request.wants_json();
    let input: UpdateMediaFolder = request.validate().await?;
    let changes = FolderChanges {
        name: given(input.name),
        sort_order: given(input.sort_order),
        ..FolderChanges::default()
    };
    placement::update_folder(&user, &mut folder, changes).await?;

    folder_response(wants_json, &folder, "Folder updated.", StatusCode::OK).await
}

pub async fn r#move(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut folder: MediaFolder,
    request: Request,
) -> laravel::Result<Response> {
    authorize_own(&user, &workspace.id, &folder, false).await?;
    let wants_json = request.wants_json();
    let input: MoveMediaFolder = request.validate().await?;
    placement::move_folder(
        &user,
        &mut folder,
        input.parent_id.as_deref(),
        input.scope.present().map(String::as_str),
        input.team_id.as_deref(),
        input.owner_id.as_deref(),
        input.change_visibility.present().copied().unwrap_or(false),
    )
    .await?;

    folder_response(wants_json, &folder, "Folder moved.", StatusCode::OK).await
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    folder: MediaFolder,
    request: Request,
) -> laravel::Result<Response> {
    authorize_own(&user, &workspace.id, &folder, true).await?;
    db::transaction_with_attempts(3, async |_| storage::delete_folder(folder.clone()).await).await?;

    if request.wants_json() {
        return Ok(Json(serde_json::json!({ "message": "Folder deleted." })).into_response());
    }

    Ok(redirect_back("Folder deleted."))
}

async fn authorize_own(user: &User, workspace_id: &str, folder: &MediaFolder, delete: bool) -> laravel::Result<()> {
    if folder.workspace_id != workspace_id {
        return Err(laravel::abort(404));
    }

    if delete {
        user.authorize(MediaFolderPolicy::delete, folder).await
    } else {
        user.authorize(MediaFolderPolicy::update, folder).await
    }
}

async fn folder_response(
    wants_json: bool,
    folder: &MediaFolder,
    message: &str,
    status: StatusCode,
) -> laravel::Result<Response> {
    if !wants_json {
        return Ok(redirect_back(message));
    }

    let folder = MediaFolder::query()
        .filter(MediaFolder::id.eq(&folder.id))
        .first_or_fail()
        .await?;
    let owner_name: Option<String> = User::query()
        .filter(User::id.eq(&folder.user_id))
        .value(User::name)
        .await?;

    Ok((status, Json(folder.to_explorer_folder(owner_name.as_deref()))).into_response())
}
