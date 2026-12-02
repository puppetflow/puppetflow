use base64::Engine;
use base64::alphabet;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use laravel::auth::Authorizable;
use laravel::db::{self, col};
use serde_json::{Map, Value, json};

use super::workspace::input::{self, Rule, check, check_each};
use super::workspace::resource::{iso8601, object, trimmed, trimmed_or_null};
use super::{McpArguments, McpToolCall, McpToolContext, McpToolOutput, McpTools, arguments, invalid};
use crate::config::puppetflow::Puppetflow;
use crate::models::{MediaAsset, MediaFolder};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_view};
use crate::proprietary::policies::{MediaAssetPolicy, MediaFolderPolicy};
use crate::proprietary::services::feature_flags;
use crate::services::media::placement::{self, AssetChanges, FolderChanges, LocationInput};
use crate::services::media::{preview, projector, storage, thumbnail};
use crate::services::storage::{filesystem, uploads};
use crate::support::coerce;

const DEFAULT_MIME_TYPE: &str = "application/octet-stream";

/// Strict base64 that, like PHP's, accepts missing padding and ignores the unused trailing bits.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

/// Registers the Media Library tools.
pub async fn register(tools: &mut McpTools) -> laravel::Result<()> {
    let asset_id = json!({ "type": "string", "description": "Media Asset ID returned by search_media_assets." });
    let folder_id = json!({ "type": "string", "description": "Media Folder ID returned by search_media_folders." });
    let tags = json!({
        "type": "array",
        "maxItems": 50,
        "items": { "type": "string", "minLength": 1, "maxLength": 100 },
    });

    tools.add(
        "search_media_assets",
        "Search visible Media Library assets by metadata, type, folder, or scope without downloading file content.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "query": { "type": "string", "maxLength": 128, "description": "Search name, original filename, description, alt text, tags, or ID." },
                "folder_id": { "type": ["string", "null"], "description": "Exact folder ID. Null selects root assets." },
                "mime_type": { "type": "string", "maxLength": 128, "description": "Exact MIME type or prefix ending in /, such as image/." },
                "visibility": { "type": "string", "enum": ["owner", "workspace", "team"] },
                "tag": { "type": "string" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 },
                "offset": { "type": "integer", "minimum": 0, "maximum": 1000000, "default": 0 },
            },
        }),
        search_assets,
    );
    tools.add(
        "get_media_asset",
        "Get Media Library asset metadata, file properties, authenticated route paths, and permissions without returning binary content.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["media_asset_id"],
            "properties": { "media_asset_id": asset_id },
        }),
        get_asset,
    );
    tools.add(
        "search_media_folders",
        "Search visible Media Library folders with parent relationships and item counts.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "query": { "type": "string", "maxLength": 128, "description": "Search folder name or ID." },
                "parent_id": { "type": ["string", "null"], "description": "Exact parent folder ID. Null selects root folders." },
                "visibility": { "type": "string", "enum": ["owner", "workspace", "team"] },
                "limit": { "type": "integer", "minimum": 1, "maximum": 200, "default": 100 },
            },
        }),
        search_folders,
    );
    tools.add(
        "get_media_folder",
        "Get a visible Media Library folder with its parent relationship, item counts, scope, and permissions.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["media_folder_id"],
            "properties": { "media_folder_id": folder_id },
        }),
        get_folder,
    );
    tools.add(
        "upload_media_asset",
        "Upload one Media Library file from strict base64 content. The server detects its MIME type and enforces the configured media size limit.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["filename", "content_base64"],
            "properties": {
                "filename": { "type": "string", "minLength": 1, "maxLength": 255 },
                "content_base64": {
                    "type": "string",
                    "maxLength": max_base64_characters(),
                    "description": "Raw base64 only. Data URLs are not accepted.",
                },
                "folder_id": { "type": ["string", "null"] },
                "visibility": { "type": "string", "enum": ["owner", "workspace", "team"] },
                "team_id": { "type": ["string", "null"] },
                "name": { "type": "string", "minLength": 1, "maxLength": 255 },
                "description": { "type": ["string", "null"], "maxLength": 5000 },
                "alt_text": { "type": ["string", "null"], "maxLength": 500 },
                "tags": tags,
            },
        }),
        upload_asset,
    );
    tools.add(
        "update_media_asset",
        "Update Media Library asset metadata without replacing, moving, or downloading the stored file.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["media_asset_id"],
            "anyOf": [
                { "required": ["name"] },
                { "required": ["description"] },
                { "required": ["alt_text"] },
                { "required": ["tags"] },
            ],
            "properties": {
                "media_asset_id": asset_id,
                "name": { "type": "string", "minLength": 1, "maxLength": 255 },
                "description": { "type": ["string", "null"], "maxLength": 5000 },
                "alt_text": { "type": ["string", "null"], "maxLength": 500 },
                "tags": tags,
            },
        }),
        update_asset,
    );
    tools.add(
        "update_media_folder",
        "Rename or reorder a Media Library folder without moving it or changing its visibility or ownership.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["media_folder_id"],
            "anyOf": [
                { "required": ["name"] },
                { "required": ["sort_order"] },
            ],
            "properties": {
                "media_folder_id": folder_id,
                "name": { "type": "string", "minLength": 1, "maxLength": 255 },
                "sort_order": { "type": "integer", "minimum": 0 },
            },
        }),
        update_folder,
    );

    Ok(())
}

/// How many assets a folder holds and how many folders it contains.
#[derive(Clone, Copy, Default)]
struct FolderCounts {
    assets: u64,
    children: u64,
}

async fn search_assets(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    check(&arguments, "query", &[Rule::Sometimes, Rule::String, Rule::Max(128)]).await?;
    check(
        &arguments,
        "folder_id",
        &[Rule::Sometimes, Rule::Nullable, Rule::String],
    )
    .await?;
    check(
        &arguments,
        "mime_type",
        &[Rule::Sometimes, Rule::String, Rule::Max(128)],
    )
    .await?;
    check(
        &arguments,
        "visibility",
        &[Rule::Sometimes, Rule::String, Rule::In(&["owner", "workspace", "team"])],
    )
    .await?;
    check(&arguments, "tag", &[Rule::Sometimes, Rule::String, Rule::Max(100)]).await?;
    check(
        &arguments,
        "limit",
        &[Rule::Sometimes, Rule::Integer, Rule::Min(1), Rule::Max(100)],
    )
    .await?;
    check(
        &arguments,
        "offset",
        &[Rule::Sometimes, Rule::Integer, Rule::Min(0), Rule::Max(1_000_000)],
    )
    .await?;

    let authorization = AuthorizationContext::for_workspace(&context.user, &context.workspace.id).await?;
    let mut query = MediaAsset::query()
        .with(MediaAsset::stored_upload)
        .with(MediaAsset::folder)
        .with(MediaAsset::user)
        .with(MediaAsset::team)
        .filter(shared_view(
            &authorization,
            &SharedColumns::of("media_assets").scope("visibility"),
        ));
    let search = trimmed(&arguments, "query");
    if !search.is_empty() {
        let pattern = format!("%{search}%");
        query = query.filter(
            db::raw!(
                "(media_assets.id like {pattern} or media_assets.name like {pattern} or media_assets.original_filename like {pattern} or media_assets.description like {pattern} or media_assets.alt_text like {pattern})"
            ) | col("media_assets.tags").json_contains(search.as_str()),
        );
    }
    if arguments.contains_key("folder_id") {
        query = query.filter(match arguments.get("folder_id").and_then(Value::as_str) {
            Some(folder_id) if !folder_id.is_empty() => MediaAsset::folder_id.eq(folder_id),
            _ => MediaAsset::folder_id.is_null(),
        });
    }
    let mime_type = trimmed(&arguments, "mime_type");
    if !mime_type.is_empty() {
        query = query.filter(if mime_type.ends_with('/') {
            let pattern = format!("{mime_type}%");
            db::raw!(
                "exists (select * from stored_uploads where media_assets.stored_upload_id = stored_uploads.id and stored_uploads.mime_type like {pattern})"
            )
        } else {
            db::raw!(
                "exists (select * from stored_uploads where media_assets.stored_upload_id = stored_uploads.id and stored_uploads.mime_type = {mime_type})"
            )
        });
    }
    if let Some(visibility) = arguments.get("visibility").and_then(Value::as_str) {
        query = query.filter(MediaAsset::visibility.eq(visibility));
    }
    let tag = trimmed(&arguments, "tag");
    if !tag.is_empty() {
        query = query.filter(col("media_assets.tags").json_contains(tag.as_str()));
    }

    let limit = input::int(&arguments, "limit", 20);
    let offset = input::int(&arguments, "offset", 0);
    let mut assets = Vec::new();
    for asset in query
        .order_by(MediaAsset::updated_at.desc())
        .order_by(MediaAsset::id.asc())
        .offset(offset.max(0) as u64)
        .limit((limit + 1).max(0) as u64)
        .get()
        .await?
    {
        if context.user.can(MediaAssetPolicy::view, &asset).await? {
            assets.push(asset);
        }
    }
    let has_more = assets.len() as i64 > limit;
    if has_more {
        assets.pop();
    }

    let mut media_assets = Vec::with_capacity(assets.len());
    for asset in &assets {
        media_assets.push(serialize_asset(asset, &context).await?);
    }

    Ok(object(json!({
        "media_assets": media_assets,
        "limit": limit,
        "offset": offset,
        "has_more": has_more,
    })))
}

async fn get_asset(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let identifier = arguments::string(&call.arguments, "media_asset_id", "");
    let asset = asset(&identifier, &call.context, false).await?;

    Ok(object(
        json!({ "media_asset": serialize_asset(&asset, &call.context).await? }),
    ))
}

async fn search_folders(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    check(&arguments, "query", &[Rule::Sometimes, Rule::String, Rule::Max(128)]).await?;
    check(
        &arguments,
        "parent_id",
        &[Rule::Sometimes, Rule::Nullable, Rule::String],
    )
    .await?;
    check(
        &arguments,
        "visibility",
        &[Rule::Sometimes, Rule::String, Rule::In(&["owner", "workspace", "team"])],
    )
    .await?;
    check(
        &arguments,
        "limit",
        &[Rule::Sometimes, Rule::Integer, Rule::Min(1), Rule::Max(200)],
    )
    .await?;

    let authorization = AuthorizationContext::for_workspace(&context.user, &context.workspace.id).await?;
    let mut query = MediaFolder::query()
        .with(MediaFolder::user)
        .with(MediaFolder::team)
        .filter(shared_view(
            &authorization,
            &SharedColumns::of("media_folders").scope("visibility"),
        ));
    let search = trimmed(&arguments, "query");
    if !search.is_empty() {
        let pattern = format!("%{search}%");
        query = query.filter(db::raw!(
            "(media_folders.id like {pattern} or media_folders.name like {pattern})"
        ));
    }
    if arguments.contains_key("parent_id") {
        query = query.filter(match arguments.get("parent_id").and_then(Value::as_str) {
            Some(parent_id) if !parent_id.is_empty() => MediaFolder::parent_id.eq(parent_id),
            _ => MediaFolder::parent_id.is_null(),
        });
    }
    if let Some(visibility) = arguments.get("visibility").and_then(Value::as_str) {
        query = query.filter(MediaFolder::visibility.eq(visibility));
    }

    let mut folders = Vec::new();
    for folder in query
        .order_by(MediaFolder::sort_order.asc())
        .order_by(MediaFolder::name.asc())
        .limit(input::int(&arguments, "limit", 100).max(0) as u64)
        .get()
        .await?
    {
        if context.user.can(MediaFolderPolicy::view, &folder).await? {
            let counts = folder_counts(&folder.id).await?;
            folders.push(serialize_folder(&folder, counts, &context).await?);
        }
    }

    Ok(object(json!({ "media_folders": folders })))
}

async fn get_folder(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let identifier = arguments::string(&call.arguments, "media_folder_id", "");
    let folder = folder(&identifier, &call.context, false).await?;
    let counts = folder_counts(&folder.id).await?;

    Ok(object(
        json!({ "media_folder": serialize_folder(&folder, counts, &call.context).await? }),
    ))
}

async fn upload_asset(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    let workspace_id = context.workspace.id.as_str();
    if !context.user.can(MediaAssetPolicy::create, ()).await? {
        return Err(invalid("media_asset", "Media upload is not allowed for this user."));
    }

    let max_upload_bytes = laravel::config().section::<Puppetflow>().media.max_upload_bytes;
    let scopes = feature_flags::allowed_scopes("owner").await?;
    let scopes: Vec<&str> = scopes.iter().map(String::as_str).collect();
    check(&arguments, "filename", &[Rule::Required, Rule::String, Rule::Max(255)]).await?;
    check(
        &arguments,
        "content_base64",
        &[Rule::Present, Rule::String, Rule::Max(max_base64_characters())],
    )
    .await?;
    check(&arguments, "visibility", &[Rule::Sometimes, Rule::In(&scopes)]).await?;
    check(
        &arguments,
        "team_id",
        &[
            Rule::Nullable,
            Rule::Exists {
                table: "workspace_teams",
                column: "id",
                workspace_id: Some(workspace_id),
            },
        ],
    )
    .await?;
    check(
        &arguments,
        "folder_id",
        &[
            Rule::Nullable,
            Rule::Exists {
                table: "media_folders",
                column: "id",
                workspace_id: Some(workspace_id),
            },
        ],
    )
    .await?;
    check_metadata(&arguments).await?;

    let encoded = match arguments.get("content_base64") {
        Some(Value::String(encoded)) if !encoded.starts_with("data:") => encoded,
        _ => {
            return Err(invalid(
                "content_base64",
                "Provide raw base64 content without a data URL prefix.",
            ));
        }
    };
    let Some(contents) = decode_base64(encoded) else {
        return Err(invalid("content_base64", "The media content is not valid base64."));
    };
    if contents.len() as i64 > max_upload_bytes {
        return Err(invalid(
            "content_base64",
            "The decoded media file exceeds the configured upload size limit.",
        ));
    }
    let filename = match arguments.get("filename") {
        Some(Value::String(filename)) => coerce::trim(filename).to_owned(),
        _ => String::new(),
    };
    if filename.is_empty() {
        return Err(invalid("filename", "A valid filename is required."));
    }

    let location = placement::resolve_location(
        &context.user,
        workspace_id,
        &LocationInput {
            folder_id: optional_text(&arguments, "folder_id"),
            team_id: optional_text(&arguments, "team_id"),
            visibility: optional_text(&arguments, "visibility"),
            ..LocationInput::default()
        },
    )
    .await?;
    let client_name = filename.rsplit(['/', '\\']).next().unwrap_or_default();
    let mime_type = infer::get(&contents).map(|kind| kind.mime_type());
    let path = storage::allocate_path(workspace_id, client_name);
    let path = uploads::put(
        contents,
        &filesystem::dirname(&path),
        filesystem::basename(&path),
        mime_type,
    )
    .await?;
    let created = async {
        let upload = uploads::find(&path)
            .await?
            .ok_or_else(|| laravel::Error::msg("Stored media upload could not be resolved."))?;
        let asset = storage::create_asset(&upload, workspace_id, &location, client_name).await?;

        Ok::<_, laravel::Error>((upload, asset))
    }
    .await;
    let (upload, mut asset) = match created {
        Ok(created) => created,
        Err(error) => {
            uploads::delete(&path).await?;
            return Err(error);
        }
    };

    let described = async {
        if upload.mime_type.as_deref().unwrap_or_default().starts_with("video/") {
            thumbnail::dispatch(&asset.id).await?;
        }
        if has_metadata(&arguments) {
            placement::update_asset(&context.user, &mut asset, metadata_changes(&arguments)).await?;
        }

        load_asset(&asset.id).await
    }
    .await;
    let asset = match described {
        Ok(Some(asset)) => asset,
        Ok(None) => return Err(laravel::Error::msg("Stored media asset could not be refreshed.")),
        Err(error) => {
            storage::delete_asset(asset).await?;
            return Err(error);
        }
    };

    Ok(object(
        json!({ "media_asset": serialize_asset(&asset, &context).await? }),
    ))
}

async fn update_asset(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    check(&arguments, "media_asset_id", &[Rule::Required, Rule::String]).await?;
    check_metadata(&arguments).await?;

    let identifier = arguments::string(&arguments, "media_asset_id", "");
    let mut asset = asset(&identifier, &context, true).await?;
    if !has_metadata(&arguments) {
        return Err(invalid("media_asset", "Provide at least one media metadata change."));
    }
    placement::update_asset(&context.user, &mut asset, metadata_changes(&arguments)).await?;
    let asset = load_asset(&asset.id).await?.unwrap_or(asset);

    Ok(object(
        json!({ "media_asset": serialize_asset(&asset, &context).await? }),
    ))
}

async fn update_folder(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    check(&arguments, "media_folder_id", &[Rule::Required, Rule::String]).await?;
    check(
        &arguments,
        "name",
        &[Rule::Sometimes, Rule::Required, Rule::String, Rule::Max(255)],
    )
    .await?;
    check(
        &arguments,
        "sort_order",
        &[Rule::Sometimes, Rule::Integer, Rule::Min(0)],
    )
    .await?;

    let identifier = arguments::string(&arguments, "media_folder_id", "");
    let mut folder = folder(&identifier, &context, true).await?;
    if !arguments.contains_key("name") && !arguments.contains_key("sort_order") {
        return Err(invalid("media_folder", "Provide at least one folder metadata change."));
    }
    let changes = FolderChanges {
        name: arguments
            .contains_key("name")
            .then(|| coerce::trim(&arguments::string(&arguments, "name", "")).to_owned()),
        sort_order: arguments
            .contains_key("sort_order")
            .then(|| input::int(&arguments, "sort_order", 0) as i32),
        ..FolderChanges::default()
    };
    placement::update_folder(&context.user, &mut folder, changes).await?;
    let folder = MediaFolder::query()
        .filter(MediaFolder::id.eq(&folder.id))
        .with(MediaFolder::user)
        .with(MediaFolder::team)
        .first()
        .await?
        .unwrap_or(folder);

    // A refreshed folder no longer carries its item counts.
    Ok(object(json!({
        "media_folder": serialize_folder(&folder, FolderCounts::default(), &context).await?,
    })))
}

/// The metadata rules shared by uploads and asset updates.
async fn check_metadata(arguments: &McpArguments) -> laravel::Result<()> {
    check(
        arguments,
        "name",
        &[Rule::Sometimes, Rule::Required, Rule::String, Rule::Max(255)],
    )
    .await?;
    check(
        arguments,
        "description",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(5000)],
    )
    .await?;
    check(
        arguments,
        "alt_text",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(500)],
    )
    .await?;
    check(arguments, "tags", &[Rule::Sometimes, Rule::Array, Rule::Max(50)]).await?;
    check_each(
        arguments,
        "tags",
        &[Rule::Required, Rule::String, Rule::Max(100), Rule::Distinct],
    )
    .await
}

fn has_metadata(arguments: &McpArguments) -> bool {
    ["name", "description", "alt_text", "tags"]
        .iter()
        .any(|key| arguments.contains_key(*key))
}

/// The sent metadata: the name trimmed, blank descriptions and alt texts cleared, and tags trimmed.
fn metadata_changes(arguments: &McpArguments) -> AssetChanges {
    let tags = arguments
        .get("tags")
        .filter(|tags| coerce::is_array(tags))
        .and_then(coerce::array_values)
        .map(|tags| {
            tags.into_iter()
                .filter_map(Value::as_str)
                .map(|tag| coerce::trim(tag).to_owned())
                .collect()
        });

    AssetChanges {
        name: arguments
            .get("name")
            .and_then(Value::as_str)
            .map(|name| coerce::trim(name).to_owned()),
        description: arguments.get("description").map(trimmed_or_null),
        alt_text: arguments.get("alt_text").map(trimmed_or_null),
        tags,
        ..AssetChanges::default()
    }
}

/// The asset of the workspace when the user holds `ability` on it.
async fn asset(identifier: &str, context: &McpToolContext, for_update: bool) -> laravel::Result<MediaAsset> {
    let asset = MediaAsset::query()
        .filter(MediaAsset::workspace_id.eq(&context.workspace.id))
        .filter(MediaAsset::id.eq(identifier))
        .with(MediaAsset::stored_upload)
        .with(MediaAsset::folder)
        .with(MediaAsset::user)
        .with(MediaAsset::team)
        .first()
        .await?;
    let allowed = match &asset {
        Some(asset) if for_update => context.user.can(MediaAssetPolicy::update, asset).await?,
        Some(asset) => context.user.can(MediaAssetPolicy::view, asset).await?,
        None => false,
    };
    match asset {
        Some(asset) if allowed => Ok(asset),
        _ => Err(invalid("media_asset_id", "Media asset not found or not accessible.")),
    }
}

async fn load_asset(id: &str) -> laravel::Result<Option<MediaAsset>> {
    MediaAsset::query()
        .filter(MediaAsset::id.eq(id))
        .with(MediaAsset::stored_upload)
        .with(MediaAsset::folder)
        .with(MediaAsset::user)
        .with(MediaAsset::team)
        .first()
        .await
}

/// The folder of the workspace when the user holds `ability` on it.
async fn folder(identifier: &str, context: &McpToolContext, for_update: bool) -> laravel::Result<MediaFolder> {
    let folder = MediaFolder::query()
        .filter(MediaFolder::workspace_id.eq(&context.workspace.id))
        .filter(MediaFolder::id.eq(identifier))
        .with(MediaFolder::user)
        .with(MediaFolder::team)
        .first()
        .await?;
    let allowed = match &folder {
        Some(folder) if for_update => context.user.can(MediaFolderPolicy::update, folder).await?,
        Some(folder) => context.user.can(MediaFolderPolicy::view, folder).await?,
        None => false,
    };
    match folder {
        Some(folder) if allowed => Ok(folder),
        _ => Err(invalid("media_folder_id", "Media folder not found or not accessible.")),
    }
}

async fn folder_counts(folder_id: &str) -> laravel::Result<FolderCounts> {
    Ok(FolderCounts {
        assets: MediaAsset::query()
            .filter(MediaAsset::folder_id.eq(folder_id))
            .count()
            .await?,
        children: MediaFolder::query()
            .filter(MediaFolder::parent_id.eq(folder_id))
            .count()
            .await?,
    })
}

async fn serialize_asset(asset: &MediaAsset, context: &McpToolContext) -> laravel::Result<Value> {
    let upload = asset.stored_upload.try_loaded();
    let mime = upload
        .and_then(|upload| upload.mime_type.clone())
        .unwrap_or_else(|| DEFAULT_MIME_TYPE.to_owned());
    let inline = preview::supports_inline(Some(&mime));
    let user = &context.user;

    Ok(json!({
        "id": asset.id,
        "name": asset.name,
        "original_filename": asset.original_filename,
        "description": asset.description,
        "alt_text": asset.alt_text,
        "tags": asset.tags.clone().filter(|tags| !tags.is_null()).unwrap_or_else(|| json!([])),
        "mime_type": mime,
        "size_bytes": upload.map(|upload| upload.size_bytes),
        "folder_id": asset.folder_id,
        "folder_name": asset.folder.try_loaded().and_then(Option::as_ref).map(|folder| &folder.name),
        "visibility": asset.visibility,
        "owner_id": asset.user_id,
        "owner_name": asset.user.try_loaded().map(|owner| &owner.name),
        "team_id": asset.team_id,
        "team_name": asset.team.try_loaded().and_then(Option::as_ref).map(|team| &team.name),
        "preview_path": inline.then(|| format!("/media-library/media/{}/preview", asset.id)),
        "thumbnail_path": projector::thumbnail_url(asset, &mime),
        "download_path": format!("/media-library/media/{}/download", asset.id),
        "created_at": iso8601(asset.created_at.as_ref()),
        "updated_at": iso8601(asset.updated_at.as_ref()),
        "capabilities": {
            "view": user.can(MediaAssetPolicy::view, asset).await?,
            "update_metadata": user.can(MediaAssetPolicy::update, asset).await?,
        },
    }))
}

async fn serialize_folder(
    folder: &MediaFolder,
    counts: FolderCounts,
    context: &McpToolContext,
) -> laravel::Result<Value> {
    let parent_name: Option<String> = match &folder.parent_id {
        Some(parent_id) => {
            db::table("media_folders")
                .filter(col("id").eq(parent_id.as_str()))
                .value("name")
                .await?
        }
        None => None,
    };
    let user = &context.user;
    let mut data: Map<String, Value> = object(json!({
        "id": folder.id,
        "name": folder.name,
        "parent_id": folder.parent_id,
        "parent_name": parent_name,
        "visibility": folder.visibility,
        "owner_id": folder.user_id,
        "owner_name": folder.user.try_loaded().map(|owner| &owner.name),
        "team_id": folder.team_id,
        "team_name": folder.team.try_loaded().and_then(Option::as_ref).map(|team| &team.name),
        "sort_order": folder.sort_order,
        "assets_count": counts.assets,
        "children_count": counts.children,
        "created_at": iso8601(folder.created_at.as_ref()),
        "updated_at": iso8601(folder.updated_at.as_ref()),
    }));
    data.insert(
        "capabilities".to_owned(),
        json!({
            "view": user.can(MediaFolderPolicy::view, folder).await?,
            "update": user.can(MediaFolderPolicy::update, folder).await?,
        }),
    );

    Ok(Value::Object(data))
}

fn max_base64_characters() -> i64 {
    let max_upload_bytes = laravel::config().section::<Puppetflow>().media.max_upload_bytes;

    4 * ((max_upload_bytes + 2) / 3)
}

/// Strict base64: whitespace is skipped, any other character outside the alphabet is refused.
fn decode_base64(encoded: &str) -> Option<Vec<u8>> {
    let compact: Vec<u8> = encoded
        .bytes()
        .filter(|byte| !matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
        .collect();

    BASE64.decode(compact).ok()
}

fn optional_text(arguments: &McpArguments, key: &str) -> Option<String> {
    arguments.get(key).and_then(coerce::scalar_string)
}
