use laravel::http::client::PendingRequest;
use laravel::validation::InvalidInput;

use crate::config::puppetflow::Puppetflow;
use crate::services::security::public_http_target_guard;

/// A request pinned to the URL's checked addresses under the MCP client network policy; a URL the
/// policy denies fails with a 422 on `endpoint`.
pub async fn request(url: &str) -> laravel::Result<PendingRequest> {
    let (allow_private, allow_http) = {
        let config = laravel::config();
        let puppetflow = config.section::<Puppetflow>();

        (puppetflow.mcp_client_allow_private, puppetflow.mcp_client_allow_http)
    };
    let target = public_http_target_guard::request_options(url, allow_private, allow_http)
        .await
        .map_err(|error| InvalidInput::new().with("endpoint", error.to_string()))?;

    Ok(PendingRequest::new().configure_transport(move |transport| target.configure(transport)))
}
