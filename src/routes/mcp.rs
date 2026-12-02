use laravel::prelude::*;

/// Outside the workspace group: OAuth discovery, client registration and the broker consent screen.
/// Routes marked [authenticate] take `.middleware(crate::http::middleware::authenticate)`.
pub fn public(_route: &mut Router) {
    // GET    /.well-known/oauth-protected-resource/api/workspaces/{workspace}/mcp-server/http  mcp.oauth.protected-resource     Mcp\McpOAuthController@protectedResource
    // GET    /.well-known/oauth-authorization-server/workspaces/{workspace}                   mcp.oauth.authorization-server   Mcp\McpOAuthController@authorizationServer
    // POST   /oauth/register/{workspace}                     mcp.oauth.register                Mcp\McpOAuthController@register  [Throttle::per_minute(20)]
    // GET    /.well-known/oauth-protected-resource/mcp       mcp.instance.protected-resource   Mcp\McpOAuthController@protectedResource
    // GET    /.well-known/oauth-authorization-server         mcp.instance.authorization-server Mcp\McpOAuthController@authorizationServer
    // POST   /oauth/register                                 mcp.instance.register             Mcp\McpOAuthController@register  [Throttle::per_minute(20)]
    // POST   /oauth/authorize/workspace                      mcp.oauth.approve                 Mcp\McpOAuthController@approve  [authenticate, Throttle::per_minute(10)]
    // GET    /mcp/broker/authorize                           mcp.broker.authorize              Mcp\McpBrokerController@showAuthorization  [Throttle::per_minute(30)]
    // POST   /mcp/broker/authorize                           mcp.broker.approve                Mcp\McpBrokerController@approve  [authenticate, Throttle::per_minute(10)]
}

pub fn web(_route: &mut Router) {
    // GET    /mcp-credentials/from-variable                  mcp-credentials.from-variable         Mcp\McpCredentialController@showFromVariable
    // PUT    /mcp-credentials/from-variable/{variable}       mcp-credentials.update-from-variable  Mcp\McpCredentialController@updateFromVariable
    // POST   /mcp-credentials                                mcp-credentials.store                 Mcp\McpCredentialController@store
    // POST   /mcp-tools/discover                             mcp-tools.discover                    Mcp\McpCredentialController@discoverTools
    // POST   /mcp-credentials/{mcpCredential}/oauth          mcp-credentials.oauth.begin           Mcp\McpCredentialController@beginOAuth
    // POST   /mcp-oauth/authorize                            mcp-oauth.authorize                   Mcp\McpCredentialController@beginOAuthFromVariable
    // GET    /mcp-credentials/oauth/callback                 mcp-credentials.oauth.callback        Mcp\McpCredentialController@completeOAuth
}

/// Under `/api`, unauthenticated.
pub fn api(_route: &mut Router) {
    // POST   /mcp/broker/token                               mcp.broker.token                  Mcp\McpBrokerController@token  [Throttle::per_minute(20)]
    // POST   /mcp-server/broker/revoke                       mcp.broker.revoke                 Mcp\McpBrokerController@revoke  [Throttle::per_minute(30)]
}

/// Mounted three times: `/api/mcp-server` (MCP access token, names `mcp.*`), `/api/workspaces/{workspace}/mcp-server`
/// (OAuth, names `mcp.oauth.*`) and `/mcp` (instance OAuth). Handlers read `McpAccess` for the token's workspace.
pub fn server(_route: &mut Router) {
    // POST   /http                                               mcp.http                        Mcp\McpServerController (invokable)
    // GET    /flows/{id}/runs/{run}/artifacts/{type}/{*filename} mcp.artifacts.download          Mcp\McpServerController@downloadArtifact
    // GET    /flows/{id}/runs/{run}/recording                    mcp.recording                   Mcp\McpServerController@downloadRecording
    // GET    /flows/{id}/runs/{run}/recording/lastshot           mcp.recording.lastshot          Mcp\McpServerController@downloadRecordingLastshot
}
