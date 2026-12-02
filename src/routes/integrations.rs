use laravel::http::middleware::Throttle;
use laravel::prelude::*;

use crate::http::handlers::ai_models::integration as ai_integration;
use crate::http::handlers::integrations::{self, mailbox, messenger};
use crate::proprietary::http::handlers::integrations::{github, oauth, repository, repository_webhook, vault};

pub fn web(route: &mut Router) {
    route.get("/integrations/github/manifest", github::manifest);
    route.post("/integrations/github/store-pending-name", github::store_pending_name);
    route.get("/integrations/github/callback", github::callback);
    route.get("/integrations/github/setup", github::setup);
    route.get("/integrations/github/install-url", github::install_url);
    route.get("/integrations/gitlab/{integration}/authorize", oauth::gitlab_authorize);
    route.get("/integrations/gitlab/callback", oauth::gitlab_callback);
    route.get("/integrations/gitea/{integration}/authorize", oauth::gitea_authorize);
    route.get("/integrations/gitea/callback", oauth::gitea_callback);

    route.get("/integrations", integrations::index);
    route.post("/integrations", integrations::store);
    route.put("/integrations/{integration}", integrations::update);
    route.delete("/integrations/{integration}", integrations::destroy);

    route
        .post("/integrations/ai/validate", ai_integration::validate)
        .middleware(Throttle::per_minute(10));
    route.get("/integrations/{integration}/ai-usages", ai_integration::usages);

    route.post("/integrations/repository/validate", repository::validate);
    route.get(
        "/integrations/{integration}/repositories",
        repository::list_remote_repositories,
    );
    route.get("/integrations/{integration}/branches", repository::list_branches);

    route.post("/integrations/vault/validate", vault::validate);
    route.get("/integrations/{integration}/vault-usages", vault::usages);
    route.get("/integrations/{integration}/vaults", vault::list_vaults);
    route.get(
        "/integrations/{integration}/vaults/{vaultId}/items",
        vault::list_vault_items,
    );
    route.get(
        "/integrations/{integration}/vaults/{vaultId}/items/{itemId}/fields",
        vault::list_vault_item_fields,
    );

    route.post("/integrations/messenger/validate", messenger::validate);
    route.get("/integrations/{integration}/chats", messenger::detect_chats);
    route.post("/integrations/{integration}/test-message", messenger::test);
    route.get("/integrations/{integration}/messenger-usages", messenger::usages);

    route.post("/integrations/mailbox", mailbox::create_integration);
    route.get("/integrations/mailbox/public-ip", mailbox::public_ip);
    route.get("/integrations/{integration}/mailbox/domains", mailbox::list);
    route.post("/integrations/{integration}/mailbox/domains", mailbox::store);
    route.get("/integrations/{integration}/mailbox/domains/{domain}", mailbox::show);
    route.delete("/integrations/{integration}/mailbox/domains/{domain}", mailbox::destroy);
    route.post(
        "/integrations/{integration}/mailbox/domains/{domain}/verify",
        mailbox::verify,
    );
    route.get("/integrations/{integration}/mailbox-usages", mailbox::usages);
    route.get(
        "/integrations/{integration}/mailbox/domains/{domain}/usages",
        mailbox::domain_usages,
    );
}

/// Under `/api/webhooks`, throttled by `REPOSITORY_WEBHOOK_RATE_LIMIT_PER_MINUTE`.
pub fn api(route: &mut Router) {
    route.post("/github/{webhookId}", repository_webhook::github);
    route.post("/gitlab/{webhookId}", repository_webhook::gitlab);
    route.post("/gitea/{webhookId}", repository_webhook::gitea);
    route.post("/bitbucket/{webhookId}", repository_webhook::bitbucket);
}
