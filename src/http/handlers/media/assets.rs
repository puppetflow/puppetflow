use laravel::auth::Authorizable;
use laravel::db::{self, Expr, col};
use laravel::http::{StatusCode, UploadedFile};
use laravel::inertia::Page;
use laravel::prelude::*;
use laravel::validation::{DatabaseRules, Rule, Rules, Sometimes, ValidatesRequest};
use serde_json::{Value, json};

use super::{current_workspace_id, given, placement_rules, redirect_back};
use crate::config::puppetflow::Puppetflow;
use crate::http::{CurrentContext, FlashMessage};
use crate::models::{MediaAsset, StoredUpload, User};
use crate::proprietary::authorization::visibility::{self, SharedColumns};
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::policies::MediaAssetPolicy;
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::licensing::iso8601;
use crate::services::explorer::ExplorerFilters;
use crate::services::explorer::filters::ExplorerQuery;
use crate::services::media::placement::{self, AssetChanges, AssetMove, LocationInput};
use crate::services::media::{explorer, picker, preview, projector, storage};
use crate::services::runs::search::like;

#[laravel::query]
pub struct MediaLibraryQuery {
    pub search: Option<String>,
    pub view: Option<String>,
    pub folder_id: Option<String>,
    pub owner_id: Option<String>,
    pub team_id: Option<String>,
    pub search_everywhere: Option<String>,
    pub tag: Option<String>,
    pub media: Option<String>,
}

#[laravel::query]
pub struct SuggestionsQuery {
    pub search: Option<String>,
}

#[laravel::input]
pub struct StoreMedia {
    #[validate(required.message("Select at least one file to upload."), min_items(1))]
    pub files: Vec<UploadedFile>,
    pub visibility: Sometimes<String>,
    pub team_id: Option<String>,
    pub folder_id: Option<String>,
    pub owner_id: Option<String>,
}

impl ValidatesRequest for StoreMedia {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let config = laravel::config();
        let media = &config.section::<Puppetflow>().media;
        let max_files = media.max_upload_files;
        let max_bytes = media.max_upload_bytes;
        let max_kilobytes = (max_bytes as f64 / 1024.0).ceil() as usize;
        let max_megabytes = (max_bytes as f64 / 1024.0 / 1024.0).ceil() as i64;
        let rules = rules.field(
            "files",
            [
                Rule::max_items(max_files as usize)
                    .message(format!("Upload no more than {max_files} files at a time.")),
                Rule::max_kilobytes(max_kilobytes)
                    .message(format!("Each file must be no larger than {max_megabytes} MB.")),
            ],
        );

        placement_rules(request, rules, "folder_id").await
    }
}

#[laravel::input]
pub struct UpdateMediaAsset {
    #[validate(required, max_length(255))]
    pub name: Sometimes<String>,
    #[validate(max_length(5000))]
    pub description: Sometimes<Option<String>>,
    #[validate(max_length(500))]
    pub alt_text: Sometimes<Option<String>>,
    #[validate(max_items(50), distinct, each(required, max_length(100)))]
    pub tags: Sometimes<Vec<String>>,
    pub visibility: Sometimes<String>,
    pub team_id: Sometimes<Option<String>>,
    #[validate(required)]
    pub user_id: Sometimes<String>,
    pub folder_id: Sometimes<Option<String>>,
}

impl ValidatesRequest for UpdateMediaAsset {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let asset: MediaAsset = request.model("media_asset").await?;

        Ok(asset.workspace_id == current_workspace_id(request) && user.can(MediaAssetPolicy::update, &asset).await?)
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let workspace_id = current_workspace_id(request);
        let rules = rules.field(
            "user_id",
            [Rule::from(
                Rule::exists_in::<String>("user_workspace", "user_id").filter(col("workspace_id").eq(workspace_id)),
            )],
        );

        placement_rules(request, rules, "folder_id").await
    }
}

#[laravel::input]
pub struct MoveMediaAsset {
    pub folder_id: Option<String>,
    pub workspace_folder_id: Option<String>,
    pub scope: Sometimes<String>,
    pub team_id: Option<String>,
    pub owner_id: Option<String>,
    pub change_visibility: Sometimes<bool>,
}

impl ValidatesRequest for MoveMediaAsset {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("scope", [Rule::one_of(feature_flags::allowed_scopes("owner").await?)]))
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct DestroyMediaBatch {
    #[validate(max_items(200), distinct, each(required))]
    pub ids: Sometimes<Vec<String>>,
    #[validate(max_items(200), distinct, each(required))]
    pub folder_ids: Sometimes<Vec<String>>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateMediaContent {
    #[validate(present)]
    pub content: String,
}

pub async fn index(
    CurrentContext { user, workspace, .. }: CurrentContext,
    Query(query): Query<MediaLibraryQuery>,
) -> laravel::Result<Page> {
    let filters = ExplorerFilters::from_query(ExplorerQuery {
        search: query.search,
        view: query.view,
        folder_id: query.folder_id,
        owner_id: query.owner_id,
        team_id: query.team_id,
        search_everywhere: query.search_everywhere,
    });

    explorer::render(
        filters,
        query.tag.as_deref().unwrap_or_default(),
        query.media.as_deref().unwrap_or_default(),
        &workspace.id,
        &user,
    )
    .await
}

/// Uploads files into the explorer location: `folder_id`, `team_id` / `visibility`, or `owner_id`.
pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    let wants_json = request.wants_json();
    let input: StoreMedia = request.validate().await?;
    let location = placement::resolve_location(
        &user,
        &workspace.id,
        &LocationInput {
            folder_id: input.folder_id,
            team_id: input.team_id,
            visibility: input.visibility.present().cloned(),
            is_shared: false,
            owner_id: input.owner_id,
        },
    )
    .await?;
    let created = storage::store_many(&input.files, &workspace.id, &location).await?;

    if wants_json {
        let media = projector::full_many(&created, &user).await?;
        return Ok((StatusCode::CREATED, Json(json!({ "media": media }))).into_response());
    }

    Ok(redirect_back(format!("{} media items uploaded.", created.len())))
}

pub async fn update(
    CurrentContext { user, .. }: CurrentContext,
    mut asset: MediaAsset,
    request: Request,
) -> laravel::Result<Response> {
    let wants_json = request.wants_json();
    let input: UpdateMediaAsset = request.validate().await?;
    let changes = AssetChanges {
        name: given(input.name),
        description: given(input.description),
        alt_text: given(input.alt_text),
        tags: given(input.tags),
        visibility: given(input.visibility),
        team_id: given(input.team_id),
        user_id: given(input.user_id),
        folder_id: given(input.folder_id),
    };
    placement::update_asset(&user, &mut asset, changes).await?;

    asset_response(wants_json, asset, &user, "Media updated.").await
}

/// Moves an asset with the explorer payload: `{ folder_id }`, or `{ workspace_folder_id, scope,
/// team_id, change_visibility }`.
pub async fn r#move(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut asset: MediaAsset,
    request: Request,
) -> laravel::Result<Response> {
    authorize_own(&user, &workspace.id, &asset, Can::Update).await?;
    let wants_json = request.wants_json();
    let input: MoveMediaAsset = request.validate().await?;
    let payload = AssetMove {
        folder_id: input.folder_id,
        workspace_folder_id: input.workspace_folder_id,
        scope: input.scope.present().cloned(),
        team_id: input.team_id,
        owner_id: input.owner_id,
    };
    let confirmed = input.change_visibility.present().copied().unwrap_or(false);
    placement::move_asset(&user, &mut asset, &payload, confirmed).await?;

    asset_response(wants_json, asset, &user, "Media moved.").await
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    asset: MediaAsset,
    request: Request,
) -> laravel::Result<Response> {
    authorize_own(&user, &workspace.id, &asset, Can::Delete).await?;
    storage::delete_asset(asset).await?;

    if request.wants_json() {
        return Ok(Json(json!({ "message": "Media deleted." })).into_response());
    }

    Ok(redirect_back("Media deleted."))
}

/// Deletes the selected assets and folders of the explorer.
pub async fn destroy_batch(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    let wants_json = request.wants_json();
    let input: DestroyMediaBatch = request.validate().await?;
    let asset_ids = given(input.ids).unwrap_or_default();
    let folder_ids = given(input.folder_ids).unwrap_or_default();
    if asset_ids.is_empty() && folder_ids.is_empty() {
        return Ok(Redirect::back().with_error("No items selected.").into_response());
    }

    let deleted = storage::delete_batch(&user, &workspace.id, &asset_ids, &folder_ids).await?;
    let message = format!("Deleted {deleted} item(s).");
    if wants_json {
        return Ok(Json(json!({ "message": message })).into_response());
    }

    Ok(redirect_back(message))
}

/// The autocomplete source of `$upload()` in the flow editor.
pub async fn suggestions(
    CurrentContext { authorization, .. }: CurrentContext,
    Query(query): Query<SuggestionsQuery>,
) -> laravel::Result<Json<Vec<Value>>> {
    let mut assets = MediaAsset::query()
        .with(MediaAsset::stored_upload)
        .with(MediaAsset::team)
        .filter(visibility::shared_use(
            &authorization,
            &SharedColumns::of("media_assets").scope("visibility"),
        ));
    let search = query.search.as_deref().unwrap_or_default().trim();
    if !search.is_empty() {
        let driver = db::default_connection()?.driver();
        let pattern = format!("%{search}%");
        assets = assets.filter(db::any([
            like(driver, Expr::from(col("media_assets.name")), pattern.clone()),
            like(driver, Expr::from(col("media_assets.original_filename")), pattern),
        ]));
    }
    let assets = assets.order_by(MediaAsset::name.asc()).get().await?;

    Ok(Json(
        assets
            .iter()
            .map(|asset| {
                let mime = projector::mime_type(asset);
                json!({
                    "id": asset.id,
                    "name": asset.name,
                    "original_filename": asset.original_filename,
                    "mime_type": mime,
                    "thumbnail_url": projector::thumbnail_url(asset, &mime),
                    "visibility": asset.visibility,
                    "team_name": asset.team.try_loaded().and_then(Option::as_ref).map(|team: &WorkspaceTeam| team.name.clone()),
                })
            })
            .collect(),
    ))
}

pub async fn picker(CurrentContext { user, workspace, .. }: CurrentContext) -> laravel::Result<Json<Value>> {
    Ok(Json(Value::Object(picker::data(&workspace.id, &user).await?)))
}

pub async fn download(
    CurrentContext { user, workspace, .. }: CurrentContext,
    asset: MediaAsset,
) -> laravel::Result<Response> {
    authorize_own(&user, &workspace.id, &asset, Can::View).await?;

    storage::stream(&asset, false).await
}

pub async fn preview(
    CurrentContext { user, workspace, .. }: CurrentContext,
    asset: MediaAsset,
) -> laravel::Result<Response> {
    authorize_own(&user, &workspace.id, &asset, Can::View).await?;
    let mime: Option<Option<String>> = StoredUpload::query()
        .filter(StoredUpload::id.eq(asset.stored_upload_id))
        .value(StoredUpload::mime_type)
        .await?;
    if !preview::supports_inline(mime.flatten().as_deref()) {
        return Err(laravel::abort(415));
    }

    storage::stream(&asset, true).await
}

pub async fn thumbnail(
    CurrentContext { user, workspace, .. }: CurrentContext,
    asset: MediaAsset,
) -> laravel::Result<Response> {
    authorize_own(&user, &workspace.id, &asset, Can::View).await?;
    if asset.thumbnail_stored_upload_id.is_none() {
        return Err(laravel::abort(404));
    }

    storage::stream_thumbnail(&asset).await
}

pub async fn content(
    CurrentContext { user, workspace, .. }: CurrentContext,
    asset: MediaAsset,
) -> laravel::Result<Json<Value>> {
    authorize_own(&user, &workspace.id, &asset, Can::View).await?;

    Ok(Json(json!({ "content": storage::text_content(&asset).await? })))
}

pub async fn update_content(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut asset: MediaAsset,
    request: Request,
) -> laravel::Result<Json<Value>> {
    authorize_own(&user, &workspace.id, &asset, Can::Update).await?;
    let input: UpdateMediaContent = request.validate().await?;
    storage::replace_text_content(&mut asset, &input.content).await?;
    let size_bytes: Option<i64> = StoredUpload::query()
        .filter(StoredUpload::id.eq(asset.stored_upload_id))
        .value(StoredUpload::size_bytes)
        .await?;

    Ok(Json(json!({
        "message": "Media content updated.",
        "size_bytes": size_bytes,
        "updated_at": asset.updated_at.as_ref().map(iso8601),
    })))
}

enum Can {
    View,
    Update,
    Delete,
}

/// The asset must belong to the current workspace, and the actor must hold the ability.
async fn authorize_own(user: &User, workspace_id: &str, asset: &MediaAsset, ability: Can) -> laravel::Result<()> {
    if asset.workspace_id != workspace_id {
        return Err(laravel::abort(404));
    }

    match ability {
        Can::View => user.authorize(MediaAssetPolicy::view, asset).await,
        Can::Update => user.authorize(MediaAssetPolicy::update, asset).await,
        Can::Delete => user.authorize(MediaAssetPolicy::delete, asset).await,
    }
}

async fn asset_response(wants_json: bool, asset: MediaAsset, user: &User, message: &str) -> laravel::Result<Response> {
    if !wants_json {
        return Ok(redirect_back(message));
    }

    let asset = MediaAsset::query()
        .filter(MediaAsset::id.eq(&asset.id))
        .first_or_fail()
        .await?;

    Ok(Json(projector::full(&asset, user).await?).into_response())
}
