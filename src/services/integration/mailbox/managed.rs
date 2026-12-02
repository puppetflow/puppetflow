use laravel::db::{self, col};
use regex::Regex;
use serde_json::{Map, Value};

use crate::config::puppetflow::Puppetflow;
use crate::enums::IntegrationCategoryEnum;
use crate::models::{Integration, MailboxDomain, User, Workspace};
use crate::support::crypt::SafeEncrypted;
use crate::support::ids;

pub fn enabled() -> bool {
    laravel::config().section::<Puppetflow>().managed_mailbox.enabled && domain().is_some()
}

/// Keeps the instance's shared mailbox integration and its domain in the workspace, when the
/// instance provides one.
pub async fn sync_for_workspace(
    workspace: Option<&Workspace>,
    fallback_owner: Option<&User>,
) -> laravel::Result<Option<Integration>> {
    let Some(workspace) = workspace else {
        return Ok(None);
    };
    if !enabled() {
        return Ok(None);
    }
    let Some(domain) = domain() else {
        return Ok(None);
    };

    let owner_id = match fallback_owner {
        _ if !workspace.owner_id.is_empty() => Some(workspace.owner_id.clone()),
        Some(owner) if !owner.id.is_empty() => Some(owner.id.clone()),
        _ => db::table("user_workspace")
            .join("users", col("users.id").eq(col("user_workspace.user_id")))
            .filter(col("user_workspace.workspace_id").eq(&workspace.id))
            .value::<String>("users.id")
            .await?
            .filter(|id| !id.is_empty()),
    };
    let Some(owner_id) = owner_id else {
        return Ok(None);
    };

    let name = name();
    let workspace_id = workspace.id.clone();
    let integration = db::transaction(async move |_| {
        let existing = Integration::query()
            .filter(Integration::workspace_id.eq(&workspace_id))
            .filter(Integration::provider.eq("mailbox"))
            .filter(Integration::name.eq(&name))
            .first()
            .await?;

        let mut config = existing
            .as_ref()
            .and_then(|integration| integration.config.as_deref())
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_else(Map::new);
        config.insert("managed_by_env".to_owned(), Value::Bool(true));
        config.insert("readonly".to_owned(), Value::Bool(true));
        config.insert("managed_domain".to_owned(), Value::String(domain.clone()));
        let config = Value::Object(config);

        let integration = match existing {
            Some(mut integration) => {
                let dirty = integration.user_id != owner_id
                    || integration.category != IntegrationCategoryEnum::Other
                    || integration.config.as_deref() != Some(&config)
                    || !integration.is_active
                    || integration.stale
                    || integration.scope != "workspace"
                    || integration.team_id.is_some();
                if dirty {
                    integration
                        .update()
                        .user_id(&owner_id)
                        .category(IntegrationCategoryEnum::Other)
                        .config(SafeEncrypted::new(config)?)
                        .is_active(true)
                        .stale(false)
                        .scope("workspace")
                        .team_id(None::<String>)
                        .await?;
                }
                integration
            }
            None => {
                Integration::create()
                    .id(ids::generate(Integration::ID_PREFIX))
                    .workspace_id(&workspace_id)
                    .user_id(&owner_id)
                    .category(IntegrationCategoryEnum::Other)
                    .provider("mailbox")
                    .name(&name)
                    .config(SafeEncrypted::new(config)?)
                    .is_active(true)
                    .stale(false)
                    .scope("workspace")
                    .team_id(None::<String>)
                    .await?
            }
        };

        let mailbox_domain = match MailboxDomain::query()
            .filter(MailboxDomain::workspace_id.eq(&workspace_id))
            .filter(MailboxDomain::name.eq(&domain))
            .first()
            .await?
        {
            Some(found) => Some(found),
            None => {
                MailboxDomain::query()
                    .filter(MailboxDomain::integration_id.eq(&integration.id))
                    .filter(MailboxDomain::stale.eq(false))
                    .first()
                    .await?
            }
        };

        match mailbox_domain {
            Some(mut mailbox_domain) => {
                let dirty = mailbox_domain.workspace_id != workspace_id
                    || mailbox_domain.integration_id != integration.id
                    || mailbox_domain.name != domain
                    || !mailbox_domain.is_verified
                    || !mailbox_domain.is_active
                    || mailbox_domain.stale;
                if dirty {
                    mailbox_domain
                        .update()
                        .workspace_id(&workspace_id)
                        .integration_id(&integration.id)
                        .name(&domain)
                        .is_verified(true)
                        .is_active(true)
                        .stale(false)
                        .await?;
                }
            }
            None => {
                MailboxDomain::create()
                    .workspace_id(&workspace_id)
                    .integration_id(&integration.id)
                    .name(&domain)
                    .is_verified(true)
                    .is_active(true)
                    .stale(false)
                    .await?;
            }
        }

        Ok(integration)
    })
    .await?;

    Ok(Some(integration))
}

fn name() -> String {
    let configured = laravel::config()
        .section::<Puppetflow>()
        .managed_mailbox
        .name
        .trim()
        .to_owned();

    if configured.is_empty() {
        "Shared Mailbox".to_owned()
    } else {
        configured
    }
}

fn domain() -> Option<String> {
    let domain = laravel::config()
        .section::<Puppetflow>()
        .managed_mailbox
        .domain
        .trim()
        .to_lowercase();
    if domain.is_empty() {
        return None;
    }

    let pattern = Regex::new(r"^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+$").ok()?;

    pattern.is_match(&domain).then_some(domain)
}
