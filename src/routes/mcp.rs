use laravel::http::middleware::{PreventRequestForgery, Throttle};
use laravel::prelude::*;

use crate::http::handlers::mcp::{broker, credential, oauth, server};
use crate::http::middleware::{authenticate, throttle};

/// Outside the workspace group: OAuth discovery, client registration, the Passport authorization
/// server and the broker consent screen.
pub fn public(route: &mut Router) {
    route.get(
        "/.well-known/oauth-protected-resource/api/workspaces/{workspace}/mcp-server/http",
        oauth::workspace_protected_resource,
    );
    route.get(
        "/.well-known/oauth-authorization-server/workspaces/{workspace}",
        oauth::workspace_authorization_server,
    );
    route
        .post("/oauth/register/{workspace}", oauth::workspace_register)
        .middleware(throttle(20));
    route.get("/.well-known/oauth-protected-resource/mcp", oauth::protected_resource);
    route.get("/.well-known/oauth-authorization-server", oauth::authorization_server);
    route.post("/oauth/register", oauth::register).middleware(throttle(20));
    route
        .post("/oauth/authorize/workspace", oauth::approve)
        .middleware(authenticate)
        .middleware(throttle(10));

    route.get("/oauth/authorize", oauth::authorize);
    route
        .post("/oauth/authorize", oauth::approve_authorization)
        .middleware(authenticate);
    route
        .delete("/oauth/authorize", oauth::deny_authorization)
        .middleware(authenticate);
    route
        .post("/oauth/token", oauth::token)
        .middleware(Throttle::per_minute(60))
        .without_middleware::<PreventRequestForgery>();
    route
        .post("/oauth/token/refresh", oauth::refresh_transient_token)
        .middleware(authenticate);

    route
        .get("/mcp/broker/authorize", broker::show_authorization)
        .middleware(throttle(30));
    route
        .post("/mcp/broker/authorize", broker::approve)
        .middleware(authenticate)
        .middleware(throttle(10));
}

pub fn web(route: &mut Router) {
    route.get("/mcp-credentials/from-variable", credential::show_from_variable);
    route.put(
        "/mcp-credentials/from-variable/{user_variable}",
        credential::update_from_variable,
    );
    route.post("/mcp-credentials", credential::store);
    route.post("/mcp-tools/discover", credential::discover_tools);
    route.post("/mcp-credentials/{mcp_credential}/oauth", credential::begin_oauth);
    route.post("/mcp-oauth/authorize", credential::begin_oauth_from_variable);
    route.get("/mcp-credentials/oauth/callback", credential::complete_oauth);
}

/// Under `/api`, unauthenticated.
pub fn api(route: &mut Router) {
    route
        .post("/mcp/broker/token", broker::token)
        .middleware(Throttle::per_minute(20));
    route
        .post("/mcp-server/broker/revoke", broker::revoke)
        .middleware(Throttle::per_minute(30));
}

/// Mounted twice: `/api/mcp-server` (MCP access token) and `/api/workspaces/{workspace}/mcp-server`
/// (OAuth). Handlers read `McpAccess` for the token's workspace.
pub fn server(route: &mut Router) {
    route.post("/http", server::handle);
    downloads(route);
}

/// The instance-wide endpoint at `/mcp` (instance OAuth), which answers at its root.
pub fn instance_server(route: &mut Router) {
    route.post("/", server::handle);
    downloads(route);
}

fn downloads(route: &mut Router) {
    route.get(
        "/flows/{id}/runs/{flow_run}/artifacts/{type}/{*filename}",
        server::download_artifact,
    );
    route.get("/flows/{id}/runs/{flow_run}/recording", server::download_recording);
    route.get(
        "/flows/{id}/runs/{flow_run}/recording/lastshot",
        server::download_recording_lastshot,
    );
}
