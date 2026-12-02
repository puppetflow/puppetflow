use laravel::prelude::*;

use crate::http::middleware::runner_capability::RunnerCapability;
use crate::services::media::{runtime, storage};
use crate::support::coerce;

const MAX_BODY_BYTES: usize = 16_384;

#[laravel::input]
#[validate(anyone)]
pub struct DownloadMedia {
    #[validate(required, max_length(64))]
    media_id: String,
}

pub async fn download(RunnerCapability { run, .. }: RunnerCapability, request: Request) -> laravel::Result<Response> {
    let content_length = request
        .header("content-length")
        .map(|length| serde_json::Value::String(length.to_owned()));
    let declared_too_large = content_length
        .as_ref()
        .filter(|length| coerce::is_numeric(length))
        .and_then(coerce::to_int)
        .is_some_and(|length| length > MAX_BODY_BYTES as i64);
    let body_too_large = request.content().is_some_and(|body| body.len() > MAX_BODY_BYTES);
    if declared_too_large || body_too_large {
        return Err(laravel::abort_with(413, "The media request body is too large."));
    }
    let input: DownloadMedia = request.validate().await?;

    storage::stream(&runtime::resolve(&run, &input.media_id).await?, false).await
}
