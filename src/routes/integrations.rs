use laravel::prelude::*;

pub fn web(_route: &mut Router) {
    // GET    /integrations/github/manifest                         integrations.github.manifest           Integration\Repository\Vendor\Github\GithubRepositoryController@manifest
    // POST   /integrations/github/store-pending-name               integrations.github.storePendingName   Integration\Repository\Vendor\Github\GithubRepositoryController@storePendingName
    // GET    /integrations/github/callback                         integrations.github.callback           Integration\Repository\Vendor\Github\GithubRepositoryController@callback
    // GET    /integrations/github/setup                            integrations.github.setup              Integration\Repository\Vendor\Github\GithubRepositoryController@setup
    // GET    /integrations/github/install-url                      integrations.github.installUrl         Integration\Repository\Vendor\Github\GithubRepositoryController@installUrl
    // GET    /integrations/gitlab/{integration}/authorize          integrations.gitlab.authorize          Integration\Repository\Vendor\Gitlab\GitlabRepositoryController@redirectToProvider
    // GET    /integrations/gitlab/callback                         integrations.gitlab.callback           Integration\Repository\Vendor\Gitlab\GitlabRepositoryController@callback
    // GET    /integrations/gitea/{integration}/authorize           integrations.gitea.authorize           Integration\Repository\Vendor\Gitea\GiteaRepositoryController@redirectToProvider
    // GET    /integrations/gitea/callback                          integrations.gitea.callback            Integration\Repository\Vendor\Gitea\GiteaRepositoryController@callback
    // GET    /integrations                                         integrations.index                     Integration\IntegrationController@index
    // POST   /integrations                                         integrations.store                     Integration\IntegrationController@store
    // PUT    /integrations/{integration}                           integrations.update                    Integration\IntegrationController@update
    // DELETE /integrations/{integration}                           integrations.destroy                   Integration\IntegrationController@destroy
    // POST   /integrations/ai/validate                             integrations.ai.validate               Integration\Ai\AiController@validate  [Throttle::per_minute(10)]
    // GET    /integrations/{integration}/ai-usages                 integrations.ai.usages                 Integration\Ai\AiController@usages
    // POST   /integrations/repository/validate                     integrations.repository.validate       Integration\Repository\RepositoryController@validate
    // GET    /integrations/{integration}/repositories              integrations.repositories.list         Integration\Repository\RepositoryController@listRemoteRepositories
    // GET    /integrations/{integration}/branches                  integrations.branches                  Integration\Repository\RepositoryController@listBranches
    // POST   /integrations/vault/validate                          integrations.vault.validate            Integration\Vault\VaultController@validate
    // GET    /integrations/{integration}/vault-usages              integrations.vault.usages              Integration\Vault\VaultController@usages
    // GET    /integrations/{integration}/vaults                    integrations.vaults.list               Integration\Vault\VaultController@listVaults
    // GET    /integrations/{integration}/vaults/{vaultId}/items    integrations.vaults.items              Integration\Vault\VaultController@listVaultItems
    // GET    /integrations/{integration}/vaults/{vaultId}/items/{itemId}/fields  integrations.vaults.items.fields  Integration\Vault\VaultController@listVaultItemFields
    // POST   /integrations/messenger/validate                      integrations.messenger.validate        Integration\Messenger\MessengerController@validate
    // GET    /integrations/{integration}/chats                     integrations.messenger.chats           Integration\Messenger\MessengerController@detectChats
    // POST   /integrations/{integration}/test-message              integrations.messenger.test            Integration\Messenger\MessengerController@test
    // GET    /integrations/{integration}/messenger-usages          integrations.messenger.usages          Integration\Messenger\MessengerController@usages
    // POST   /integrations/mailbox                                 integrations.mailbox.create            Integration\Other\Vendor\Mailbox\MailboxController@createIntegration
    // GET    /integrations/mailbox/public-ip                       integrations.mailbox.publicIp          Integration\Other\Vendor\Mailbox\MailboxController@publicIp
    // GET    /integrations/{integration}/mailbox/domains           integrations.mailbox.domains.list      Integration\Other\Vendor\Mailbox\MailboxController@list
    // POST   /integrations/{integration}/mailbox/domains           integrations.mailbox.domains.store     Integration\Other\Vendor\Mailbox\MailboxController@store
    // GET    /integrations/{integration}/mailbox/domains/{domain}  integrations.mailbox.domains.show      Integration\Other\Vendor\Mailbox\MailboxController@show
    // DELETE /integrations/{integration}/mailbox/domains/{domain}  integrations.mailbox.domains.destroy   Integration\Other\Vendor\Mailbox\MailboxController@destroy
    // POST   /integrations/{integration}/mailbox/domains/{domain}/verify  integrations.mailbox.domains.verify  Integration\Other\Vendor\Mailbox\MailboxController@verify
    // GET    /integrations/{integration}/mailbox-usages            integrations.mailbox.usages            Integration\Other\Vendor\Mailbox\MailboxController@usages
    // GET    /integrations/{integration}/mailbox/domains/{domain}/usages  integrations.mailbox.domains.usages  Integration\Other\Vendor\Mailbox\MailboxController@domainUsages
}

/// Under `/api/webhooks`, throttled by `REPOSITORY_WEBHOOK_RATE_LIMIT_PER_MINUTE`.
pub fn api(_route: &mut Router) {
    // POST   /github/{webhookId}         webhooks.github       Integration\Repository\RepositoryWebhookController@github
    // POST   /gitlab/{webhookId}         webhooks.gitlab       Integration\Repository\RepositoryWebhookController@gitlab
    // POST   /gitea/{webhookId}          webhooks.gitea        Integration\Repository\RepositoryWebhookController@gitea
    // POST   /bitbucket/{webhookId}      webhooks.bitbucket    Integration\Repository\RepositoryWebhookController@bitbucket
}
