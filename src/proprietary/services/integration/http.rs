// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::client::PendingRequest;

use crate::config::puppetflow::Puppetflow;
use crate::services::security::public_http_target_guard;

/// A request template for a user-configured integration server, pinned to the addresses that
/// passed the public target check.
pub async fn for_url(url: &str) -> laravel::Result<PendingRequest> {
    let (allow_private, allow_http) = {
        let config = laravel::config();
        let puppetflow = config.section::<Puppetflow>();

        (
            puppetflow.integration_http_allow_private,
            puppetflow.integration_http_allow_http,
        )
    };
    let target = public_http_target_guard::request_options(url, allow_private, allow_http)
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))?;

    Ok(pinned(target))
}

pub fn pinned(target: public_http_target_guard::PinnedTarget) -> PendingRequest {
    PendingRequest::new().configure_transport(move |transport| target.configure(transport))
}
