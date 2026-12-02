use laravel::prelude::*;

use crate::http::handlers::mcp::workspace as mcp;
use crate::http::handlers::workspaces::{proxies, workspace};
use crate::proprietary::http::handlers::workspaces::{private_libraries, teams};

pub fn web(route: &mut Router) {
    route.get("/workspace/create", workspace::create);
    route.post("/workspace", workspace::store);
    route.post("/workspace/{workspace}/switch", workspace::switch);
    route.put("/workspace/transfer-ownership", workspace::transfer_ownership);
    route.get("/workspace/settings", workspace::settings);
    route.get("/workspace/members", workspace::members);
    route.get("/workspace/users-search", workspace::users_search);
    route.put("/workspace", workspace::update);
    route.put("/workspace/mcp", mcp::update);
    route.post("/workspace/mcp/tokens", mcp::store_token);
    route.delete("/workspace/mcp/tokens/{mcp_access_token}", mcp::revoke_token);
    route.post("/workspace/mcp/oauth-clients", mcp::store_oauth_client);
    route.delete(
        "/workspace/mcp/oauth-clients/{mcp_oauth_client}",
        mcp::revoke_oauth_client,
    );
    route.delete(
        "/workspace/mcp/oauth-connections/{mcp_oauth_connection}",
        mcp::revoke_oauth_connection,
    );
    route.put("/workspace/mcp/flows/{flow}", mcp::update_flow);
    route.put("/workspace/mcp/flows", mcp::bulk_update_flows);
    route.post("/workspace/private-libraries", private_libraries::store);
    route.put(
        "/workspace/private-libraries/{private_library}",
        private_libraries::update,
    );
    route.post(
        "/workspace/private-libraries/{private_library}/refresh",
        private_libraries::refresh,
    );
    route.delete(
        "/workspace/private-libraries/{private_library}",
        private_libraries::destroy,
    );
    route.post("/workspace/proxies/test", proxies::test);
    route.post("/workspace/proxies/{workspace_proxy}/test", proxies::test_existing);
    route.post("/workspace/proxies/detect-country", proxies::detect_country);
    route.post(
        "/workspace/proxies/{workspace_proxy}/detect-country",
        proxies::detect_existing_country,
    );
    route.post("/workspace/proxies", proxies::store);
    route.put("/workspace/proxies/{workspace_proxy}", proxies::update);
    route.delete("/workspace/proxies/{workspace_proxy}", proxies::destroy);
    route.post("/workspace/icon", workspace::update_icon);
    route.delete("/workspace", workspace::destroy);
    route.delete("/workspace/icon", workspace::destroy_icon);
    route.post("/workspace/members", workspace::add_member);
    route.delete("/workspace/members/bulk-delete", workspace::remove_members);
    route.put("/workspace/members/{user_id}", workspace::update_member);
    route.delete("/workspace/members/{user_id}", workspace::remove_member);
    route.post(
        "/workspace/invitations/{invitation_id}/resend",
        workspace::resend_invitation,
    );
    route.post(
        "/workspace/invitations/{invitation_id}/validate",
        workspace::validate_invitation,
    );
    route.delete("/workspace/invitations/{invitation_id}", workspace::cancel_invitation);
    route.post(
        "/workspace/registration-requests/{registration_request_id}/approve",
        workspace::approve_registration_request,
    );
    route.delete(
        "/workspace/registration-requests/{registration_request_id}",
        workspace::reject_registration_request,
    );
    route.get("/workspace/teams-search", teams::search);
    route.post("/workspace/teams", teams::store);
    route.delete("/workspace/teams/bulk-delete", teams::destroy_batch);
    route.put("/workspace/teams/{team_id}", teams::update);
    route.delete("/workspace/teams/{team_id}", teams::destroy);
    route.post("/workspace/teams/{team_id}/invitations", teams::invite_member);
    route.post("/workspace/teams/{team_id}/members", teams::add_member);
    route.delete("/workspace/teams/{team_id}/members/{user_id}", teams::remove_member);
}
