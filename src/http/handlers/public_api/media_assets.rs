use laravel::auth::Authenticated;
use laravel::http::{StatusCode, UploadedFile};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Rule as FileRule, Rules, ValidatesRequest, ValidationError};
use serde_json::{Value, json};

use super::input::{self, Rule};
use super::{api_resource, api_workspace, iso8601, json_status, reject_combined_placement, team_names, user_names};
use crate::support::like::like;
use crate::config::puppetflow::Puppetflow;
use crate::models::{MediaAsset, StoredUpload, User};
use crate::policies::Ability;
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{self, SharedColumns};
use crate::proprietary::policies::MediaAssetPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::media::placement::{self, AssetChanges, LocationInput};
use crate::services::media::{preview, projector, storage};

const DEFAULT_MIME_TYPE: &str = "application/octet-stream";

#[derive(serde::Deserialize)]
pub struct WorkspaceParams {
    workspace: String,
}

#[derive(serde::Deserialize)]
pub struct MediaParams {
    media: String,
}

/// The uploaded `files[]`, with the upload limits of `StoreMediaRequest`.
#[laravel::input]
pub struct MediaFiles {
    #[validate(required.message("Select at least one file to upload."), min_items(1))]
    pub files: Vec<UploadedFile>,
}

impl ValidatesRequest for MediaFiles {
    async fn authorize(_request: &Request) -> laravel::Result<bool> {
        Ok(true)
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let config = laravel::config();
        let media = &config.section::<Puppetflow>().media;
        let max_files = media.max_upload_files;
        let max_bytes = media.max_upload_bytes;
        let max_kilobytes = (max_bytes as f64 / 1024.0).ceil() as usize;
        let max_megabytes = (max_bytes as f64 / 1024.0 / 1024.0).ceil() as i64;

        Ok(rules.field(
            "files",
            [
                FileRule::max_items(max_files as usize)
                    .message(format!("Upload no more than {max_files} files at a time.")),
                FileRule::max_kilobytes(max_kilobytes)
                    .message(format!("Each file must be no larger than {max_megabytes} MB.")),
            ],
        ))
    }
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
            ("folder_id", vec![Rule::Sometimes, Rule::Nullable, Rule::String]),
            (
                "visibility",
                vec![
                    Rule::Sometimes,
                    Rule::one_of(feature_flags::allowed_scopes("owner").await?),
                ],
            ),
            ("team_id", vec![Rule::Sometimes, Rule::String]),
            ("mime_type", vec![Rule::Sometimes, Rule::String, Rule::Max(128)]),
            ("tag", vec![Rule::Sometimes, Rule::String, Rule::Max(100)]),
            (
                "per_page",
                vec![Rule::Sometimes, Rule::Integer, Rule::Min(1), Rule::Max(100)],
            ),
        ],
    )
    .await?;

    let context = AuthorizationContext::for_workspace(&user, &workspace.id).await?;
    let mut query = MediaAsset::query()
        .with(MediaAsset::stored_upload)
        .filter(visibility::shared_view(
            &context,
            &SharedColumns::of("media_assets").scope("visibility"),
        ));
    if let Some(search) = input::string(&input, "search") {
        let pattern = format!("%{search}%");
        query = query
            .filter(like(MediaAsset::name, &pattern)? | like(MediaAsset::original_filename, &pattern)?);
    }
    if input.contains_key("folder_id") {
        query = match input::string(&input, "folder_id").filter(|folder_id| !folder_id.is_empty()) {
            Some(folder_id) => query.filter(MediaAsset::folder_id.eq(folder_id)),
            None => query.filter(MediaAsset::folder_id.is_null()),
        };
    }
    if let Some(visibility) = input::string(&input, "visibility") {
        query = query.filter(MediaAsset::visibility.eq(visibility));
    }
    if let Some(team_id) = input::string(&input, "team_id") {
        query = query.filter(MediaAsset::team_id.eq(team_id));
    }
    if let Some(mime) = input::string(&input, "mime_type") {
        query = query.has_where(
            MediaAsset::stored_upload,
            like(StoredUpload::mime_type, format!("{mime}%"))?,
        );
    }
    if let Some(tag) = input::string(&input, "tag") {
        query = query.filter(MediaAsset::tags.json_contains(json!(tag)));
    }
    let per_page = input::int(&input, "per_page").unwrap_or(50).clamp(1, 100) as u64;

    let page = query
        .order_by(MediaAsset::name.asc())
        .order_by(MediaAsset::id.asc())
        .paginate(per_page)
        .await?;
    let mut serialized = serialize_many(page.items(), &user).await?.into_iter();
    let page = page.map(|_| serialized.next().unwrap_or(Value::Null));

    Ok(Json(serde_json::to_value(page)?))
}

/// Uploads one or more files (multipart `files[]`) into a folder, a team, the workspace or a member's personal space.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<WorkspaceParams>,
    request: Request,
) -> laravel::Result<Response> {
    let workspace = api_workspace(&params.workspace, &user).await?;
    let input = input::all(&request);
    reject_combined_placement(&input, "folder_id")?;

    let mut errors = InvalidInput::new();
    let files = match request.validate::<MediaFiles>().await {
        Ok(files) => files.files,
        Err(ValidationError::Invalid(invalid)) => {
            for (field, messages) in invalid.errors() {
                for message in messages {
                    errors.add(field.clone(), message.clone());
                }
            }
            Vec::new()
        }
        Err(ValidationError::Failed(failure)) => return Err(failure),
    };
    let in_workspace = || vec![("workspace_id", workspace.id.clone())];
    let placement_errors = input::collect(
        &input,
        vec![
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
                    Rule::Nullable,
                    Rule::exists_where("workspace_teams", "id", in_workspace()),
                ],
            ),
            (
                "folder_id",
                vec![
                    Rule::Nullable,
                    Rule::exists_where("media_folders", "id", in_workspace()),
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
    for (field, messages) in placement_errors.errors() {
        for message in messages {
            errors.add(field.clone(), message.clone());
        }
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }

    let location = placement::resolve_location(
        &user,
        &workspace.id,
        &LocationInput {
            folder_id: input::string(&input, "folder_id"),
            team_id: input::string(&input, "team_id"),
            visibility: input::string(&input, "visibility"),
            is_shared: false,
            owner_id: input::string(&input, "user_id"),
        },
    )
    .await?;
    let created = storage::store_many(&files, &workspace.id, &location).await?;

    Ok(json_status(
        StatusCode::CREATED,
        json!({ "media": serialize_many(&created, &user).await? }),
    ))
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<MediaParams>,
) -> laravel::Result<Json<Value>> {
    let asset = resolve(&params.media, &user, Ability::View).await?;

    Ok(Json(serialize(&asset, &user).await?))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<MediaParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let mut asset = resolve(&params.media, &user, Ability::Update).await?;
    let input = input::all(&request);
    reject_combined_placement(&input, "folder_id")?;
    let in_workspace = || vec![("workspace_id", asset.workspace_id.clone())];
    input::validate(
        &input,
        vec![
            (
                "name",
                vec![Rule::Sometimes, Rule::Required, Rule::String, Rule::Max(255)],
            ),
            (
                "description",
                vec![Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(5000)],
            ),
            (
                "alt_text",
                vec![Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(500)],
            ),
            ("tags", vec![Rule::Sometimes, Rule::Array, Rule::Max(50)]),
            (
                "tags.*",
                vec![Rule::Required, Rule::String, Rule::Max(100), Rule::Distinct],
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
            (
                "folder_id",
                vec![
                    Rule::Sometimes,
                    Rule::Nullable,
                    Rule::exists_where("media_folders", "id", in_workspace()),
                ],
            ),
        ],
    )
    .await?;

    let nullable = |key: &str| input.contains_key(key).then(|| input::string(&input, key));
    let changes = AssetChanges {
        name: input::string(&input, "name"),
        description: nullable("description"),
        alt_text: nullable("alt_text"),
        tags: input.get("tags").map(|tags| {
            let tags: Vec<&Value> = match tags {
                Value::Array(items) => items.iter().collect(),
                Value::Object(items) => items.values().collect(),
                _ => Vec::new(),
            };
            tags.into_iter()
                .filter_map(|tag| tag.as_str().map(str::to_owned))
                .collect()
        }),
        visibility: input::string(&input, "visibility"),
        team_id: nullable("team_id"),
        user_id: input::string(&input, "user_id"),
        folder_id: nullable("folder_id"),
    };
    placement::update_asset(&user, &mut asset, changes).await?;
    let asset = refreshed(&asset.id).await?;

    Ok(Json(serialize(&asset, &user).await?))
}

pub async fn content(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<MediaParams>,
) -> laravel::Result<Json<Value>> {
    let asset = resolve(&params.media, &user, Ability::View).await?;

    Ok(Json(json!({ "content": storage::text_content(&asset).await? })))
}

pub async fn update_content(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<MediaParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let mut asset = resolve(&params.media, &user, Ability::Update).await?;
    let input = input::all(&request);
    input::validate(&input, vec![("content", vec![Rule::Present, Rule::String])]).await?;

    let content = input::string(&input, "content").unwrap_or_default();
    storage::replace_text_content(&mut asset, &content).await?;
    let asset = refreshed(&asset.id).await?;

    Ok(Json(serialize(&asset, &user).await?))
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<MediaParams>,
) -> laravel::Result<Json<Value>> {
    let asset = resolve(&params.media, &user, Ability::Delete).await?;
    storage::delete_asset(asset).await?;

    Ok(Json(json!({ "message": "Media deleted." })))
}

/// Deletes several assets and folders of a workspace in one call.
pub async fn destroy_batch(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<WorkspaceParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let workspace = api_workspace(&params.workspace, &user).await?;
    let input = input::all(&request);
    input::validate(
        &input,
        vec![
            (
                "ids",
                vec![
                    Rule::RequiredWithout("folder_ids"),
                    Rule::Array,
                    Rule::Min(1),
                    Rule::Max(200),
                ],
            ),
            ("ids.*", vec![Rule::Required, Rule::String, Rule::Distinct]),
            (
                "folder_ids",
                vec![Rule::RequiredWithout("ids"), Rule::Array, Rule::Min(1), Rule::Max(200)],
            ),
            ("folder_ids.*", vec![Rule::Required, Rule::String, Rule::Distinct]),
        ],
    )
    .await?;

    let strings = |key: &str| -> Vec<String> {
        let values: Vec<&Value> = match input.get(key) {
            Some(Value::Array(items)) => items.iter().collect(),
            Some(Value::Object(items)) => items.values().collect(),
            _ => Vec::new(),
        };
        values
            .into_iter()
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect()
    };
    let deleted = storage::delete_batch(&user, &workspace.id, &strings("ids"), &strings("folder_ids")).await?;

    Ok(Json(json!({ "deleted": deleted })))
}

/// Streams the file as an attachment, or inline (`?inline=1`) for browser-safe types.
pub async fn download(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<MediaParams>,
    request: Request,
) -> laravel::Result<Response> {
    let asset = resolve(&params.media, &user, Ability::View).await?;
    let inline = input::boolean(&input::all(&request), "inline");
    if inline {
        let mime: Option<Option<String>> = StoredUpload::query()
            .filter(StoredUpload::id.eq(asset.stored_upload_id))
            .value(StoredUpload::mime_type)
            .await?;
        if !preview::supports_inline(mime.flatten().as_deref()) {
            return Err(laravel::abort_with(415, "This file type cannot be previewed inline."));
        }
    }

    storage::stream(&asset, inline).await
}

pub async fn thumbnail(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<MediaParams>,
) -> laravel::Result<Response> {
    let asset = resolve(&params.media, &user, Ability::View).await?;
    if asset.thumbnail_stored_upload_id.is_none() {
        return Err(laravel::abort(404));
    }

    storage::stream_thumbnail(&asset).await
}

async fn resolve(identifier: &str, user: &User, ability: Ability) -> laravel::Result<MediaAsset> {
    api_resource(MediaAsset::find(identifier.to_owned()).await?, user, ability, "Media").await
}

async fn refreshed(id: &str) -> laravel::Result<MediaAsset> {
    MediaAsset::query().filter(MediaAsset::id.eq(id)).first_or_fail().await
}

async fn serialize(asset: &MediaAsset, user: &User) -> laravel::Result<Value> {
    Ok(serialize_many(std::slice::from_ref(asset), user).await?.remove(0))
}

async fn serialize_many(assets: &[MediaAsset], user: &User) -> laravel::Result<Vec<Value>> {
    let users = user_names(assets.iter().map(|asset| asset.user_id.as_str())).await?;
    let teams = team_names(assets.iter().filter_map(|asset| asset.team_id.as_deref())).await?;
    let upload_ids: Vec<i64> = assets
        .iter()
        .filter(|asset| !asset.stored_upload.is_loaded())
        .map(|asset| asset.stored_upload_id)
        .collect();
    let uploads: Vec<StoredUpload> = if upload_ids.is_empty() {
        Vec::new()
    } else {
        StoredUpload::query()
            .filter(StoredUpload::id.is_in(upload_ids))
            .get()
            .await?
    };

    let mut serialized = Vec::with_capacity(assets.len());
    for asset in assets {
        let upload = asset
            .stored_upload
            .try_loaded()
            .or_else(|| uploads.iter().find(|upload| upload.id == asset.stored_upload_id));
        let mime = upload.and_then(|upload| upload.mime_type.clone());
        let thumbnail_url = if asset.thumbnail_stored_upload_id.is_some() {
            Some(laravel::url::to(&format!("/api/v1/media/{}/thumbnail", asset.id)))
        } else if mime.as_deref().unwrap_or_default().starts_with("image/") {
            Some(laravel::url::to(&format!(
                "/api/v1/media/{}/download?inline=1",
                asset.id
            )))
        } else {
            None
        };

        serialized.push(json!({
            "id": asset.id,
            "workspace_id": asset.workspace_id,
            "user_id": asset.user_id,
            "user_name": users.get(&asset.user_id),
            "team_id": asset.team_id,
            "team_name": asset.team_id.as_ref().and_then(|team_id| teams.get(team_id)),
            "folder_id": asset.folder_id,
            "name": asset.name,
            "original_filename": asset.original_filename,
            "extension": projector::extension(&asset.original_filename),
            "mime_type": mime.clone().unwrap_or_else(|| DEFAULT_MIME_TYPE.to_owned()),
            "size_bytes": upload.map(|upload| upload.size_bytes),
            "visibility": asset.visibility,
            "description": asset.description,
            "alt_text": asset.alt_text,
            "tags": asset.tags.clone().filter(|tags| !tags.is_null()).unwrap_or_else(|| json!([])),
            "thumbnail_url": thumbnail_url,
            "download_url": laravel::url::to(&format!("/api/v1/media/{}/download", asset.id)),
            "can_manage": user.can(MediaAssetPolicy::update, asset).await?,
            "created_at": iso8601(asset.created_at.as_ref()),
            "updated_at": iso8601(asset.updated_at.as_ref()),
        }));
    }

    Ok(serialized)
}
