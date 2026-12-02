use std::collections::HashMap;

use laravel::auth::Authenticated;
use laravel::db;
use laravel::http::StatusCode;
use laravel::model::create;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::input::{self, Rule};
use super::{api_resource, api_workspace, iso8601, json_status, reject_combined_placement, team_names, user_names};
use crate::models::{MediaAsset, MediaFolder, User};
use crate::policies::Ability;
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{self, SharedColumns};
use crate::proprietary::policies::MediaFolderPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::media::placement::{self, FolderChanges, LocationInput};
use crate::services::media::storage;
use crate::support::ids;
use crate::support::like::like;

#[derive(serde::Deserialize)]
pub struct WorkspaceParams {
    workspace: String,
}

#[derive(serde::Deserialize)]
pub struct FolderParams {
    folder: String,
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<WorkspaceParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let workspace = api_workspace(&params.workspace, &user).await?;
    let input = input::all(&request);
    input::validate(
        &input,
        vec![
            ("search", vec![Rule::Sometimes, Rule::String, Rule::Max(128)]),
            ("parent_id", vec![Rule::Sometimes, Rule::Nullable, Rule::String]),
            (
                "visibility",
                vec![
                    Rule::Sometimes,
                    Rule::one_of(feature_flags::allowed_scopes("owner").await?),
                ],
            ),
            ("team_id", vec![Rule::Sometimes, Rule::String]),
            (
                "per_page",
                vec![Rule::Sometimes, Rule::Integer, Rule::Min(1), Rule::Max(100)],
            ),
        ],
    )
    .await?;

    let context = AuthorizationContext::for_workspace(&user, &workspace.id).await?;
    let mut query = MediaFolder::query().filter(visibility::shared_view(
        &context,
        &SharedColumns::of("media_folders").scope("visibility"),
    ));
    if let Some(search) = input::string(&input, "search") {
        query = query.filter(like(MediaFolder::name, format!("%{search}%"))?);
    }
    if input.contains_key("parent_id") {
        query = match input::string(&input, "parent_id").filter(|parent_id| !parent_id.is_empty()) {
            Some(parent_id) => query.filter(MediaFolder::parent_id.eq(parent_id)),
            None => query.filter(MediaFolder::parent_id.is_null()),
        };
    }
    if let Some(visibility) = input::string(&input, "visibility") {
        query = query.filter(MediaFolder::visibility.eq(visibility));
    }
    if let Some(team_id) = input::string(&input, "team_id") {
        query = query.filter(MediaFolder::team_id.eq(team_id));
    }
    let per_page = input::int(&input, "per_page").unwrap_or(50).clamp(1, 100) as u64;

    let page = query
        .order_by(MediaFolder::sort_order.asc())
        .order_by(MediaFolder::name.asc())
        .order_by(MediaFolder::id.asc())
        .paginate(per_page)
        .await?;
    let mut serialized = serialize_many(page.items(), &user).await?.into_iter();
    let page = page.map(|_| serialized.next().unwrap_or(Value::Null));

    Ok(Json(serde_json::to_value(page)?))
}

/// Creates a folder under a parent, at a team / workspace root, or in a member's personal space.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<WorkspaceParams>,
    request: Request,
) -> laravel::Result<Response> {
    let workspace = api_workspace(&params.workspace, &user).await?;
    let input = input::all(&request);
    reject_combined_placement(&input, "parent_id")?;
    let in_workspace = || vec![("workspace_id", workspace.id.clone())];
    input::validate(
        &input,
        vec![
            ("name", vec![Rule::Required, Rule::String, Rule::Max(255)]),
            (
                "parent_id",
                vec![
                    Rule::Nullable,
                    Rule::exists_where("media_folders", "id", in_workspace()),
                ],
            ),
            (
                "team_id",
                vec![
                    Rule::Nullable,
                    Rule::exists_where("workspace_teams", "id", in_workspace()),
                ],
            ),
            (
                "visibility",
                vec![
                    Rule::Sometimes,
                    Rule::one_of(feature_flags::allowed_scopes("owner").await?),
                ],
            ),
            ("is_shared", vec![Rule::Prohibited]),
            (
                "user_id",
                vec![
                    Rule::Sometimes,
                    Rule::Required,
                    Rule::exists_where("user_workspace", "user_id", in_workspace()),
                ],
            ),
        ],
    )
    .await?;

    let location = placement::resolve_location(
        &user,
        &workspace.id,
        &LocationInput {
            folder_id: input::string(&input, "parent_id"),
            team_id: input::string(&input, "team_id"),
            visibility: input::string(&input, "visibility"),
            is_shared: false,
            owner_id: input::string(&input, "user_id"),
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
        name: input::string(&input, "name").unwrap_or_default(),
    })
    .await?;
    let folder = refreshed(&folder.id).await?;

    Ok(json_status(StatusCode::CREATED, serialize(&folder, &user).await?))
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<FolderParams>,
) -> laravel::Result<Json<Value>> {
    let folder = resolve(&params.folder, &user, Ability::View).await?;

    Ok(Json(serialize(&folder, &user).await?))
}

/// Renames, reorders or moves a folder (parent_id, or visibility / team_id / user_id for a scope root).
pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<FolderParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let mut folder = resolve(&params.folder, &user, Ability::Update).await?;
    let input = input::all(&request);
    reject_combined_placement(&input, "parent_id")?;
    let in_workspace = || vec![("workspace_id", folder.workspace_id.clone())];
    input::validate(
        &input,
        vec![
            (
                "name",
                vec![Rule::Sometimes, Rule::Required, Rule::String, Rule::Max(255)],
            ),
            ("sort_order", vec![Rule::Sometimes, Rule::Integer, Rule::Min(0)]),
            (
                "parent_id",
                vec![
                    Rule::Sometimes,
                    Rule::Nullable,
                    Rule::exists_where("media_folders", "id", in_workspace()),
                ],
            ),
            (
                "visibility",
                vec![
                    Rule::Sometimes,
                    Rule::one_of(feature_flags::allowed_scopes("owner").await?),
                ],
            ),
            (
                "team_id",
                vec![
                    Rule::Sometimes,
                    Rule::Nullable,
                    Rule::exists_where("workspace_teams", "id", in_workspace()),
                ],
            ),
            (
                "user_id",
                vec![
                    Rule::Sometimes,
                    Rule::Required,
                    Rule::exists_where("user_workspace", "user_id", in_workspace()),
                ],
            ),
        ],
    )
    .await?;

    let changes = FolderChanges {
        name: input::string(&input, "name"),
        sort_order: input::int(&input, "sort_order").map(|sort_order| sort_order as i32),
        parent_id: input
            .contains_key("parent_id")
            .then(|| input::string(&input, "parent_id")),
        visibility: input::string(&input, "visibility"),
        team_id: input.contains_key("team_id").then(|| input::string(&input, "team_id")),
        user_id: input::string(&input, "user_id"),
    };
    placement::update_folder(&user, &mut folder, changes).await?;
    let folder = refreshed(&folder.id).await?;

    Ok(Json(serialize(&folder, &user).await?))
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<FolderParams>,
) -> laravel::Result<Json<Value>> {
    let folder = resolve(&params.folder, &user, Ability::Delete).await?;
    db::transaction_with_attempts(3, async |_| storage::delete_folder(folder.clone()).await).await?;

    Ok(Json(json!({ "message": "Media folder deleted." })))
}

async fn resolve(identifier: &str, user: &User, ability: Ability) -> laravel::Result<MediaFolder> {
    api_resource(
        MediaFolder::find(identifier.to_owned()).await?,
        user,
        ability,
        "Media folder",
    )
    .await
}

async fn refreshed(id: &str) -> laravel::Result<MediaFolder> {
    MediaFolder::query()
        .filter(MediaFolder::id.eq(id))
        .first_or_fail()
        .await
}

async fn serialize(folder: &MediaFolder, user: &User) -> laravel::Result<Value> {
    Ok(serialize_many(std::slice::from_ref(folder), user).await?.remove(0))
}

async fn serialize_many(folders: &[MediaFolder], user: &User) -> laravel::Result<Vec<Value>> {
    let users = user_names(folders.iter().map(|folder| folder.user_id.as_str())).await?;
    let teams = team_names(folders.iter().filter_map(|folder| folder.team_id.as_deref())).await?;
    let folder_ids: Vec<&str> = folders.iter().map(|folder| folder.id.as_str()).collect();
    let children = if folder_ids.is_empty() {
        Vec::new()
    } else {
        MediaFolder::query()
            .filter(MediaFolder::parent_id.is_in(folder_ids.clone()))
            .pluck(MediaFolder::parent_id)
            .await?
    };
    let assets = if folder_ids.is_empty() {
        Vec::new()
    } else {
        MediaAsset::query()
            .filter(MediaAsset::folder_id.is_in(folder_ids))
            .pluck(MediaAsset::folder_id)
            .await?
    };
    let children = tally(children);
    let assets = tally(assets);

    let mut serialized = Vec::with_capacity(folders.len());
    for folder in folders {
        serialized.push(json!({
            "id": folder.id,
            "workspace_id": folder.workspace_id,
            "user_id": folder.user_id,
            "user_name": users.get(&folder.user_id),
            "team_id": folder.team_id,
            "team_name": folder.team_id.as_ref().and_then(|team_id| teams.get(team_id)),
            "parent_id": folder.parent_id,
            "name": folder.name,
            "visibility": folder.visibility,
            "sort_order": folder.sort_order,
            "children_count": children.get(&folder.id).copied().unwrap_or(0),
            "assets_count": assets.get(&folder.id).copied().unwrap_or(0),
            "can_manage": user.can(MediaFolderPolicy::update, folder).await?,
            "created_at": iso8601(folder.created_at.as_ref()),
            "updated_at": iso8601(folder.updated_at.as_ref()),
        }));
    }

    Ok(serialized)
}

fn tally(keys: Vec<Option<String>>) -> HashMap<String, i64> {
    let mut counts = HashMap::new();
    for key in keys.into_iter().flatten() {
        *counts.entry(key).or_insert(0) += 1;
    }

    counts
}
