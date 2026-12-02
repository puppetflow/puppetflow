use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Rule, Rules, Sometimes, ValidatesRequest};
use serde_json::json;

use crate::config::puppetflow::Puppetflow;
use crate::http::CurrentContext;
use crate::models::StorageUploadReservation;
use crate::rules::{AllowedScope, ExistsInWorkspace};
use crate::services::media::direct_upload::{self, DirectUploadFile};
use crate::services::media::placement::{self, LocationInput};
use crate::services::media::{projector, transport};

#[laravel::input]
pub struct InitiateMediaUpload {
    #[validate(required, min_items(1))]
    pub files: Vec<InitiateMediaUploadFile>,
    #[validate(AllowedScope::owner())]
    pub visibility: Sometimes<String>,
    #[validate(ExistsInWorkspace::id("workspace_teams"))]
    pub team_id: Option<String>,
    #[validate(ExistsInWorkspace::id("media_folders"))]
    pub folder_id: Option<String>,
    pub owner_id: Option<String>,
}

#[laravel::input]
pub struct InitiateMediaUploadFile {
    #[validate(required, max_length(255))]
    pub name: String,
    #[validate(required, min_value(0))]
    pub size: i64,
    #[validate(required, max_length(255))]
    pub mime_type: String,
    #[validate(required, regex(r"(?i)\A[a-f0-9]{64}\z"))]
    pub checksum_sha256: String,
    #[validate(regex(r"(?i)\A[a-f0-9]{32}\z"))]
    pub checksum_md5: Option<String>,
}

impl ValidatesRequest for InitiateMediaUpload {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let max_files = laravel::config().section::<Puppetflow>().media.max_upload_files;
        Ok(rules.field("files", [Rule::max_items(max_files as usize)]))
    }
}

pub async fn initiate(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    let input: InitiateMediaUpload = request.validate().await?;
    validate_files(&input.files)?;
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
    let files: Vec<DirectUploadFile> = input
        .files
        .into_iter()
        .map(|file| DirectUploadFile {
            name: file.name,
            size: file.size,
            mime_type: file.mime_type,
            checksum_sha256: file.checksum_sha256,
            checksum_md5: file.checksum_md5,
        })
        .collect();
    let initiated = direct_upload::initiate(&user, &workspace.id, &location, &files).await?;

    Ok((StatusCode::CREATED, Json(initiated)).into_response())
}

pub async fn complete(
    CurrentContext { user, workspace, .. }: CurrentContext,
    reservation: StorageUploadReservation,
) -> laravel::Result<Response> {
    if reservation.workspace_id != workspace.id {
        return Err(laravel::abort(404));
    }
    let created = direct_upload::complete(&reservation, &user).await?;
    let media = projector::full_many(&created, &user).await?;

    Ok((StatusCode::CREATED, Json(json!({ "media": media }))).into_response())
}

pub async fn cancel(
    CurrentContext { user, workspace, .. }: CurrentContext,
    reservation: StorageUploadReservation,
) -> laravel::Result<StatusCode> {
    if reservation.workspace_id != workspace.id {
        return Err(laravel::abort(404));
    }
    direct_upload::cancel(&reservation, &user).await?;

    Ok(StatusCode::NO_CONTENT)
}

/// The limits that depend on the configuration: the file size, and the MD5 checksum that R2
/// requires.
fn validate_files(files: &[InitiateMediaUploadFile]) -> laravel::Result<()> {
    let max_bytes = laravel::config().section::<Puppetflow>().media.max_upload_bytes;
    let requires_md5 = transport::checksum_algorithm() == transport::CHECKSUM_MD5;

    let mut errors = InvalidInput::new();
    let mut failed = false;
    for (index, file) in files.iter().enumerate() {
        if file.size > max_bytes {
            errors = errors.with(
                format!("files.{index}.size"),
                format!("The files.{index}.size field must not be greater than {max_bytes}."),
            );
            failed = true;
        }
        if requires_md5 && file.checksum_md5.as_deref().is_none_or(str::is_empty) {
            errors = errors.with(
                format!("files.{index}.checksum_md5"),
                format!("The files.{index}.checksum_md5 field is required."),
            );
            failed = true;
        }
    }
    if failed {
        return Err(errors.into());
    }

    Ok(())
}
