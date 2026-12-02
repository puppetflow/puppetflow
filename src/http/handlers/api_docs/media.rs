use serde_json::{Value, json};

use super::openapi::{Spread, json_request_body, json_response_ref, json_response_schema};
use crate::config::puppetflow::Media;

pub fn schemas(limits: &Media, allowed_scopes: &[String]) -> Value {
    let max_upload_mb = (limits.max_upload_bytes as f64 / 1024.0 / 1024.0).ceil() as i64;
    let max_upload_files = limits.max_upload_files;
    let visibility = json!({
        "type": "string",
        "enum": allowed_scopes,
        "description": "Access scope. The enum only contains scopes enabled for this instance.",
    });
    let page = |schema_ref: &str| {
        json!({
            "type": "object",
            "properties": {
                "current_page": { "type": "integer" },
                "data": { "type": "array", "items": { "$ref": schema_ref } },
                "per_page": { "type": "integer" },
                "total": { "type": "integer" },
                "last_page": { "type": "integer" },
            },
        })
    };

    json!({
        "Media": {
            "type": "object",
            "required": [
                "id",
                "workspace_id",
                "user_id",
                "name",
                "original_filename",
                "mime_type",
                "size_bytes",
                "visibility",
                "download_url",
            ],
            "properties": {
                "id": { "type": "string", "example": "media_k8Zt3xQ9mA2f" },
                "workspace_id": { "type": "string" },
                "user_id": { "type": "string" },
                "user_name": { "type": "string", "nullable": true },
                "team_id": { "type": "string", "nullable": true },
                "team_name": { "type": "string", "nullable": true },
                "folder_id": { "type": "string", "nullable": true },
                "name": { "type": "string" },
                "original_filename": { "type": "string" },
                "extension": { "type": "string", "nullable": true },
                "mime_type": { "type": "string", "example": "image/png" },
                "size_bytes": {
                    "type": "integer",
                    "description": "Stored file size counted against the instance storage quota.",
                },
                "visibility": visibility,
                "description": { "type": "string", "nullable": true },
                "alt_text": { "type": "string", "nullable": true },
                "tags": {
                    "type": "array",
                    "description": "Unique labels attached to the media item. The Media Library reuses these values as tag suggestions.",
                    "items": { "type": "string" },
                    "example": ["invoice", "approved"],
                },
                "thumbnail_url": {
                    "type": "string",
                    "format": "uri",
                    "nullable": true,
                    "description": "Authenticated image preview or generated video frame endpoint.",
                },
                "download_url": { "type": "string", "format": "uri", "description": "Authenticated API download endpoint." },
                "can_manage": { "type": "boolean" },
                "created_at": { "type": "string", "format": "date-time", "nullable": true },
                "updated_at": { "type": "string", "format": "date-time", "nullable": true },
            },
        },
        "MediaUploadPayload": {
            "type": "object",
            "required": ["files"],
            "description": "Multipart body. Use folder_id alone for a folder target, or team_id / visibility / user_id for a scope root. Defaults to your personal root.",
            "properties": {
                "files": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": max_upload_files,
                    "description": format!("One to {max_upload_files} files, up to {max_upload_mb} MB per file."),
                    "items": { "type": "string", "format": "binary" },
                },
                "folder_id": { "type": "string", "nullable": true },
                "visibility": visibility,
                "team_id": { "type": "string", "nullable": true },
                "user_id": { "type": "string" },
            },
        },
        "MediaUpdatePayload": {
            "type": "object",
            "description": "Omitted fields are unchanged. Use folder_id alone for a folder move, or visibility / team_id / user_id for a scope-root move. Scope and ownership changes require the corresponding rights.",
            "properties": {
                "name": { "type": "string", "maxLength": 255 },
                "description": { "type": "string", "maxLength": 5000, "nullable": true },
                "alt_text": { "type": "string", "maxLength": 500, "nullable": true },
                "tags": {
                    "type": "array",
                    "description": "Replaces the complete tag list. Values must be unique, with at most 50 tags.",
                    "maxItems": 50,
                    "uniqueItems": true,
                    "items": { "type": "string", "maxLength": 100 },
                },
                "visibility": visibility,
                "team_id": { "type": "string", "nullable": true },
                "user_id": { "type": "string" },
                "folder_id": { "type": "string", "nullable": true },
            },
        },
        "MediaTextContent": {
            "type": "object",
            "required": ["content"],
            "properties": {
                "content": {
                    "type": "string",
                    "description": "Complete UTF-8 content of a recognized text, source code, or structured data media file.",
                },
            },
        },
        "MediaBatchDeletePayload": {
            "type": "object",
            "anyOf": [{ "required": ["ids"] }, { "required": ["folder_ids"] }],
            "properties": {
                "ids": { "type": "array", "minItems": 1, "maxItems": 200, "items": { "type": "string" } },
                "folder_ids": { "type": "array", "minItems": 1, "maxItems": 200, "items": { "type": "string" } },
            },
        },
        "MediaPage": page("#/components/schemas/Media"),
        "MediaFolder": {
            "type": "object",
            "required": ["id", "workspace_id", "user_id", "name", "visibility"],
            "properties": {
                "id": { "type": "string", "example": "mfld_k8Zt3xQ9mA2f" },
                "workspace_id": { "type": "string" },
                "user_id": { "type": "string" },
                "user_name": { "type": "string", "nullable": true },
                "team_id": { "type": "string", "nullable": true },
                "team_name": { "type": "string", "nullable": true },
                "parent_id": { "type": "string", "nullable": true },
                "name": { "type": "string" },
                "visibility": visibility,
                "sort_order": { "type": "integer" },
                "children_count": { "type": "integer" },
                "assets_count": { "type": "integer" },
                "can_manage": { "type": "boolean" },
                "created_at": { "type": "string", "format": "date-time", "nullable": true },
                "updated_at": { "type": "string", "format": "date-time", "nullable": true },
            },
        },
        "MediaFolderCreatePayload": {
            "type": "object",
            "required": ["name"],
            "description": "Use parent_id alone for a parent folder, or team_id / visibility / user_id for a scope root. Defaults to your personal root.",
            "properties": {
                "name": { "type": "string", "maxLength": 255 },
                "parent_id": { "type": "string", "nullable": true },
                "visibility": visibility,
                "team_id": { "type": "string", "nullable": true },
                "user_id": { "type": "string" },
            },
        },
        "MediaFolderUpdatePayload": {
            "type": "object",
            "description": "Omitted fields are unchanged. Use parent_id to move under a folder, or visibility / team_id / user_id to move to a scope root and re-assign its content. These location forms cannot be combined.",
            "properties": {
                "name": { "type": "string", "maxLength": 255 },
                "sort_order": { "type": "integer", "minimum": 0 },
                "parent_id": { "type": "string", "nullable": true },
                "visibility": visibility,
                "team_id": { "type": "string", "nullable": true },
                "user_id": { "type": "string" },
            },
        },
        "MediaFoldersPage": page("#/components/schemas/MediaFolder"),
    })
}

pub fn parameters() -> Value {
    json!({
        "media": {
            "name": "media",
            "in": "path",
            "required": true,
            "description": "Media ID.",
            "schema": { "type": "string" },
        },
        "mediaFolder": {
            "name": "folder",
            "in": "path",
            "required": true,
            "description": "Media folder ID.",
            "schema": { "type": "string" },
        },
    })
}

pub fn paths(allowed_scopes: &[String]) -> Value {
    let workspace = json!({ "$ref": "#/components/parameters/workspace" });
    let media = json!({ "$ref": "#/components/parameters/media" });
    let folder = json!({ "$ref": "#/components/parameters/mediaFolder" });
    let visibility_query =
        json!({ "name": "visibility", "in": "query", "schema": { "type": "string", "enum": allowed_scopes } });
    let pagination = json!([
        { "name": "per_page", "in": "query", "schema": { "type": "integer", "default": 50, "maximum": 100 } },
        { "name": "page", "in": "query", "schema": { "type": "integer", "minimum": 1 } },
    ]);
    let standard_errors = json!({
        "401": json_response_ref("API key missing or invalid.", "#/components/schemas/Error"),
        "403": json_response_ref("The API key user cannot mutate this resource.", "#/components/schemas/Error"),
        "404": json_response_ref("Workspace, media or folder not found.", "#/components/schemas/Error"),
        "422": json_response_ref("Validation failed.", "#/components/schemas/Error"),
    });
    let media_update = json!({
        "tags": ["Media Library"],
        "summary": "Update a media",
        "description": "Updates metadata, including the complete tag list, and optionally changes the owner, visibility, team or folder.",
        "requestBody": json_request_body("#/components/schemas/MediaUpdatePayload"),
        "responses": json!({ "200": json_response_ref("Updated media.", "#/components/schemas/Media") })
            .spread(&standard_errors),
    });
    let folder_update = json!({
        "tags": ["Media Library"],
        "summary": "Update a media folder",
        "description": "Renames, reorders or moves a folder.",
        "requestBody": json_request_body("#/components/schemas/MediaFolderUpdatePayload"),
        "responses": json!({ "200": json_response_ref("Updated folder.", "#/components/schemas/MediaFolder") })
            .spread(&standard_errors),
    });

    json!({
        "/workspaces/{workspace}/media": {
            "get": {
                "tags": ["Media Library"],
                "summary": "List media",
                "description": "Returns visible media in a workspace. Pass an empty folder_id to list the roots only.",
                "operationId": "listMedia",
                "parameters": json!([
                    workspace,
                    {
                        "name": "search",
                        "in": "query",
                        "description": "Matches the name or original file name.",
                        "schema": { "type": "string" },
                    },
                    { "name": "folder_id", "in": "query", "schema": { "type": "string", "nullable": true } },
                    visibility_query,
                    { "name": "team_id", "in": "query", "schema": { "type": "string" } },
                    {
                        "name": "mime_type",
                        "in": "query",
                        "description": "Prefix match, e.g. image/ or application/pdf.",
                        "schema": { "type": "string" },
                    },
                    {
                        "name": "tag",
                        "in": "query",
                        "description": "Exact tag match.",
                        "schema": { "type": "string", "maxLength": 100 },
                    },
                ])
                    .spread(&pagination),
                "responses": json!({ "200": json_response_ref("Paginated media.", "#/components/schemas/MediaPage") })
                    .spread(&standard_errors),
            },
            "post": {
                "tags": ["Media Library"],
                "summary": "Upload media",
                "description": "Uploads files in one multipart request through the API server, up to the configured batch limit. Every file is rolled back when one upload fails. The web application may instead use direct presigned uploads when S3 or R2 is configured. Returned `media_*` IDs can be used as `${mediaAssets.media_*}` flow-input references or passed directly to `$upload(selector, mediaId)`.",
                "operationId": "uploadMedia",
                "parameters": [workspace],
                "requestBody": {
                    "required": true,
                    "content": {
                        "multipart/form-data": { "schema": { "$ref": "#/components/schemas/MediaUploadPayload" } },
                    },
                },
                "responses": json!({
                    "201": json_response_schema("Created media.", json!({
                        "type": "object",
                        "properties": { "media": { "type": "array", "items": { "$ref": "#/components/schemas/Media" } } },
                    })),
                    "413": {
                        "description": "The multipart request exceeds the configured ingress limit. The proxy may return a plain or HTML error body.",
                    },
                })
                    .spread(&standard_errors),
            },
        },
        "/workspaces/{workspace}/media/batch-delete": {
            "post": {
                "tags": ["Media Library"],
                "summary": "Delete several media and folders",
                "operationId": "batchDeleteMedia",
                "parameters": [workspace],
                "requestBody": json_request_body("#/components/schemas/MediaBatchDeletePayload"),
                "responses": json!({
                    "200": json_response_schema("Number of deleted items.", json!({ "type": "object", "properties": { "deleted": { "type": "integer" } } })),
                })
                    .spread(&standard_errors),
            },
        },
        "/media/{media}": {
            "get": {
                "tags": ["Media Library"],
                "summary": "Get a media",
                "operationId": "getMedia",
                "parameters": [media],
                "responses": json!({ "200": json_response_ref("Media.", "#/components/schemas/Media") })
                    .spread(&standard_errors),
            },
            "patch": json!({ "operationId": "updateMedia", "parameters": [media] })
                .spread(&media_update),
            "delete": {
                "tags": ["Media Library"],
                "summary": "Delete a media",
                "operationId": "deleteMedia",
                "parameters": [media],
                "responses": json!({ "200": json_response_ref("Media deleted.", "#/components/schemas/MessageResponse") })
                    .spread(&standard_errors),
            },
        },
        "/media/{media}/content": {
            "get": {
                "tags": ["Media Library"],
                "summary": "Get text media content",
                "description": "Returns the complete UTF-8 content of a recognized text, source code, or structured data media file, including JSON, YAML, TOML, and XML.",
                "operationId": "getMediaTextContent",
                "parameters": [media],
                "responses": json!({ "200": json_response_ref("Text media content.", "#/components/schemas/MediaTextContent") })
                    .spread(&standard_errors),
            },
            "patch": {
                "tags": ["Media Library"],
                "summary": "Update text media content",
                "description": "Atomically replaces a recognized UTF-8 text, source code, or structured data media file while preserving its Media Library ID, storage quota accounting, and configured local or remote storage.",
                "operationId": "updateMediaTextContent",
                "parameters": [media],
                "requestBody": json_request_body("#/components/schemas/MediaTextContent"),
                "responses": json!({ "200": json_response_ref("Updated media.", "#/components/schemas/Media") })
                    .spread(&standard_errors),
            },
        },
        "/media/{media}/download": {
            "get": {
                "tags": ["Media Library"],
                "summary": "Download a media file",
                "description": "Streams the binary as an attachment. Pass inline=1 to get a Content-Disposition: inline response for browser-safe types (415 otherwise).",
                "operationId": "downloadMedia",
                "parameters": [
                    media,
                    { "name": "inline", "in": "query", "schema": { "type": "boolean", "default": false } },
                ],
                "responses": json!({
                    "200": {
                        "description": "File content.",
                        "content": { "*/*": { "schema": { "type": "string", "format": "binary" } } },
                    },
                    "415": json_response_ref("The file type cannot be previewed inline.", "#/components/schemas/Error"),
                })
                    .spread(&standard_errors),
            },
        },
        "/media/{media}/thumbnail": {
            "get": {
                "tags": ["Media Library"],
                "summary": "Download a video thumbnail",
                "description": "Streams the generated JPEG frame for a video. Returns 404 when no frame could be generated.",
                "operationId": "downloadMediaThumbnail",
                "parameters": [media],
                "responses": json!({
                    "200": {
                        "description": "JPEG thumbnail.",
                        "content": { "image/jpeg": { "schema": { "type": "string", "format": "binary" } } },
                    },
                })
                    .spread(&standard_errors),
            },
        },
        "/workspaces/{workspace}/media-folders": {
            "get": {
                "tags": ["Media Library"],
                "summary": "List media folders",
                "description": "Returns visible folders in a workspace. Pass an empty parent_id to list the roots only.",
                "operationId": "listMediaFolders",
                "parameters": json!([
                    workspace,
                    { "name": "search", "in": "query", "schema": { "type": "string" } },
                    { "name": "parent_id", "in": "query", "schema": { "type": "string", "nullable": true } },
                    visibility_query,
                    { "name": "team_id", "in": "query", "schema": { "type": "string" } },
                ])
                    .spread(&pagination),
                "responses": json!({ "200": json_response_ref("Paginated folders.", "#/components/schemas/MediaFoldersPage") })
                    .spread(&standard_errors),
            },
            "post": {
                "tags": ["Media Library"],
                "summary": "Create a media folder",
                "operationId": "createMediaFolder",
                "parameters": [workspace],
                "requestBody": json_request_body("#/components/schemas/MediaFolderCreatePayload"),
                "responses": json!({ "201": json_response_ref("Created folder.", "#/components/schemas/MediaFolder") })
                    .spread(&standard_errors),
            },
        },
        "/media-folders/{folder}": {
            "get": {
                "tags": ["Media Library"],
                "summary": "Get a media folder",
                "operationId": "getMediaFolder",
                "parameters": [folder],
                "responses": json!({ "200": json_response_ref("Media folder.", "#/components/schemas/MediaFolder") })
                    .spread(&standard_errors),
            },
            "patch": json!({ "operationId": "updateMediaFolder", "parameters": [folder] })
                .spread(&folder_update),
            "delete": {
                "tags": ["Media Library"],
                "summary": "Delete a media folder",
                "description": "Deletes the folder with its sub-folders and files.",
                "operationId": "deleteMediaFolder",
                "parameters": [folder],
                "responses": json!({ "200": json_response_ref("Folder deleted.", "#/components/schemas/MessageResponse") })
                    .spread(&standard_errors),
            },
        },
    })
}
