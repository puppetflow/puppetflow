use laravel::prelude::*;

use crate::models::{Flow, FlowRun, MediaAsset, User};
use crate::proprietary::policies::MediaAssetPolicy;

/// The asset a flow run may use, with its stored upload loaded.
pub async fn resolve(run: &FlowRun, media_id: &str) -> laravel::Result<MediaAsset> {
    let flow = Flow::query().filter(Flow::id.eq(&run.flow_id)).first_or_fail().await?;
    let actor = match &run.triggered_by {
        Some(user_id) => User::query().filter(User::id.eq(user_id)).first().await?,
        None => None,
    };
    let Some(actor) = actor else {
        return Err(laravel::abort_with(403, "The media operation has no authorized actor."));
    };

    let asset = MediaAsset::query()
        .filter(MediaAsset::workspace_id.eq(&flow.workspace_id))
        .filter(MediaAsset::id.eq(media_id))
        .with(MediaAsset::stored_upload)
        .first_or_fail()
        .await?;
    actor.authorize(MediaAssetPolicy::r#use, &asset).await?;

    Ok(asset)
}
