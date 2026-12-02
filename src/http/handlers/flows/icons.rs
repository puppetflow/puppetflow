use laravel::http::UploadedFile;
use laravel::prelude::*;

use crate::http::{CurrentContext, back_with_success};
use crate::models::Flow;
use crate::proprietary::policies::FlowPolicy;
use crate::services::flow::icon;

#[laravel::input]
#[validate(authenticated)]
pub struct StoreIcon {
    #[validate(required, mimes("jpg", "jpeg", "png", "gif", "webp"), max_kilobytes(2048))]
    icon: UploadedFile,
}

pub async fn store(
    CurrentContext { user, .. }: CurrentContext,
    mut flow: Flow,
    request: Request,
) -> laravel::Result<Redirect> {
    user.authorize(FlowPolicy::update, &flow).await?;
    let input: StoreIcon = request.validate().await?;
    icon::update(&mut flow, &input.icon).await?;

    Ok(back_with_success("Flow icon updated."))
}

pub async fn destroy(CurrentContext { user, .. }: CurrentContext, mut flow: Flow) -> laravel::Result<Redirect> {
    user.authorize(FlowPolicy::update, &flow).await?;
    icon::remove(&mut flow).await?;

    Ok(back_with_success("Flow icon removed."))
}
