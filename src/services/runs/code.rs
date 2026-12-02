use laravel::prelude::*;

use crate::enums::IntegrationCategoryEnum;
use crate::models::{Flow, Integration, User};
use crate::proprietary::models::FlowRepositoryLink;
use crate::proprietary::policies::IntegrationPolicy;
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::integration::repository;
use crate::services::runtime::cli;

/// The code a run of the flow executes: the override, the repository file, the stored code, or
/// the exported `nodeBody.js`, in that order.
pub async fn resolve(
    flow: &Flow,
    code_override: Option<String>,
    actor: Option<&User>,
) -> laravel::Result<Option<String>> {
    let is_repository = flow.source_type == "repository";
    let mut code = code_override;

    if code.is_none() && is_repository {
        code = repository_code(flow, actor).await?;
    }
    if code.is_none() && !is_repository {
        code = flow.code.clone();
    }
    if is_empty(code.as_deref()) && !is_repository {
        code = repository_code(flow, actor).await?;
    }
    if is_empty(code.as_deref())
        && let Some(path) = cli::cli_flow_path(flow)
        && let Ok(contents) = std::fs::read_to_string(path)
    {
        code = Some(contents);
    }

    Ok(code.filter(|code| !is_empty(Some(code))))
}

/// The flow's file in its linked repository, when the actor may still use the repository integration.
async fn repository_code(flow: &Flow, actor: Option<&User>) -> laravel::Result<Option<String>> {
    let Some(actor) = actor else {
        return Ok(None);
    };
    let Some(link) = FlowRepositoryLink::query()
        .filter(FlowRepositoryLink::flow_id.eq(&flow.id))
        .first()
        .await?
    else {
        return Ok(None);
    };
    let integration = match link.integration_id.as_deref() {
        Some(id) => Integration::find(id).await?,
        None => None,
    };
    let Some(integration) = integration else {
        return Ok(None);
    };
    if !integration.is_active
        || integration.stale
        || integration.workspace_id != flow.workspace_id
        || integration.category != IntegrationCategoryEnum::Repository
        || !actor.can(IntegrationPolicy::r#use, &integration).await?
    {
        return Ok(None);
    }
    let Ok(config) = integration.repository_config() else {
        return Ok(None);
    };
    if !feature_flags::enabled("vcs_enabled").await? {
        return Ok(None);
    }

    match repository::fetch_file(&config, &link.repo_full_name, &link.branch, &link.file_path).await {
        Ok(code) => Ok(code),
        Err(_) => {
            tracing::warn!(
                flow_id = %flow.id,
                provider = %integration.provider,
                "FlowSource: failed to resolve repository code."
            );

            Ok(None)
        }
    }
}

/// PHP's `empty()` for code: missing, empty, or `"0"`.
fn is_empty(code: Option<&str>) -> bool {
    matches!(code, None | Some("" | "0"))
}
