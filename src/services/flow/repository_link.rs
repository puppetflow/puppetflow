use laravel::auth::Authorizable;

use crate::enums::IntegrationCategoryEnum;
use crate::models::{Flow, Integration, User};
use crate::proprietary::models::FlowRepositoryLink;
use crate::proprietary::policies::IntegrationPolicy;
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::integration::repository;

pub struct LinkAttributes {
    pub integration_id: String,
    pub repo_full_name: String,
    pub branch: String,
    pub file_path: String,
    pub sync_trigger: Option<String>,
}

/// Links the flow to a file in a repository integration and pulls its code right away when possible.
pub async fn save(flow: &mut Flow, user: &User, attributes: LinkAttributes) -> laravel::Result<()> {
    let integration = available_integration(&flow.workspace_id, &attributes.integration_id, user).await?;

    let existing = FlowRepositoryLink::query()
        .filter(FlowRepositoryLink::flow_id.eq(&flow.id))
        .first()
        .await?;
    let mut link = match existing {
        Some(mut link) => {
            let mut update = link
                .update()
                .integration_id(Some(integration.id.clone()))
                .repo_full_name(attributes.repo_full_name.clone())
                .branch(attributes.branch.clone())
                .file_path(attributes.file_path.clone());
            if let Some(sync_trigger) = &attributes.sync_trigger {
                update = update.sync_trigger(sync_trigger.clone());
            }
            update.await?;
            link
        }
        None => {
            let mut create = FlowRepositoryLink::create()
                .flow_id(flow.id.clone())
                .integration_id(Some(integration.id.clone()))
                .repo_full_name(attributes.repo_full_name.clone())
                .branch(attributes.branch.clone())
                .file_path(attributes.file_path.clone());
            if let Some(sync_trigger) = &attributes.sync_trigger {
                create = create.sync_trigger(sync_trigger.clone());
            }
            create.await?
        }
    };

    let code = match integration.repository_config() {
        Ok(config) => repository::fetch_file(
            &config,
            &attributes.repo_full_name,
            &attributes.branch,
            &attributes.file_path,
        )
        .await
        .ok()
        .flatten(),
        Err(_) => None,
    };
    match code {
        Some(code) => {
            flow.update()
                .code(Some(code))
                .source_type("repository".to_owned())
                .await?;
            link.update().last_synced_at(Some(laravel::now())).await?;
        }
        None => {
            flow.update().source_type("repository".to_owned()).await?;
        }
    }

    Ok(())
}

/// Unlinks the flow from its repository so its code becomes editable again.
pub async fn remove(flow: &mut Flow) -> laravel::Result<()> {
    FlowRepositoryLink::query()
        .filter(FlowRepositoryLink::flow_id.eq(&flow.id))
        .delete()
        .await?;
    flow.update().source_type("code".to_owned()).await?;

    Ok(())
}

/// The active, non-stale repository integration `user` may use in the workspace, or a 404.
pub async fn available_integration(
    workspace_id: &str,
    integration_id: &str,
    user: &User,
) -> laravel::Result<Integration> {
    feature_flags::abort_if_disabled("vcs_enabled").await?;
    let integration = Integration::query()
        .filter(Integration::workspace_id.eq(workspace_id))
        .filter(Integration::id.eq(integration_id))
        .filter(Integration::category.eq(IntegrationCategoryEnum::Repository))
        .filter(Integration::is_active.eq(true))
        .filter(Integration::stale.eq(false))
        .first_or_fail()
        .await?;
    user.authorize(IntegrationPolicy::r#use, &integration).await?;

    Ok(integration)
}
