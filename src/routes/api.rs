use laravel::http::middleware::Throttle;
use laravel::prelude::*;

use crate::http::middleware::{
    authenticate_api_key, authenticate_mcp_oauth, authenticate_mcp_token, ensure_valid_license,
};
use crate::routes::{RouteSettings, integrations, mcp, public_api, runner_api, runs};

pub fn routes(route: &mut Router, settings: RouteSettings) {
    route
        .middleware(Throttle::per_minute(settings.trigger_rate_limit))
        .group(runs::api);
    mcp::api(route);
    route.prefix("/internal/runner").group(runner_api::api);
    route
        .prefix("/webhooks")
        .middleware(Throttle::per_minute(settings.repository_webhook_rate_limit))
        .group(integrations::api);

    route
        .prefix("/mcp-server")
        .middleware(authenticate_mcp_token)
        .group(mcp::server);
    route
        .prefix("/workspaces/{workspace}/mcp-server")
        .middleware(authenticate_mcp_oauth)
        .group(mcp::server);

    route
        .prefix("/v1")
        .middleware(authenticate_api_key)
        .group(public_api::api);
}

/// The instance-wide MCP endpoint at `{origin}/mcp`, outside the `/api` prefix but with the API's
/// middleware.
pub fn instance_mcp(route: &mut Router) {
    route
        .prefix("/mcp")
        .middleware(ensure_valid_license)
        .middleware(authenticate_mcp_oauth)
        .group(mcp::instance_server);
}
