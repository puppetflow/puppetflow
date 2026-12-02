use laravel::prelude::*;
use laravel::validation::{DatabaseRules, Rule, Rules, Sometimes, ValidatesRequest};

use crate::http::{CurrentContext, back_with_success};
use crate::models::{Flow, Integration};
use crate::proprietary::policies::FlowPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::flow::repository_link::{self, LinkAttributes};

#[laravel::input]
pub struct StoreRepositoryLink {
    #[validate(required)]
    integration_id: String,
    #[validate(required, max_length(500))]
    repo_full_name: String,
    #[validate(required, max_length(255))]
    branch: String,
    #[validate(required, max_length(500))]
    file_path: String,
    #[validate(one_of("push", "tag"))]
    sync_trigger: Sometimes<String>,
}

impl ValidatesRequest for StoreRepositoryLink {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let flow: Flow = request.model("flow").await?;

        Ok(rules.field(
            "integration_id",
            [Rule::exists(Integration::id).filter(Integration::workspace_id.eq(flow.workspace_id))],
        ))
    }
}

pub async fn store(
    CurrentContext { user, .. }: CurrentContext,
    mut flow: Flow,
    request: Request,
) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("vcs_enabled").await?;
    user.authorize(FlowPolicy::update, &flow).await?;
    let input: StoreRepositoryLink = request.validate().await?;

    repository_link::save(
        &mut flow,
        &user,
        LinkAttributes {
            integration_id: input.integration_id,
            repo_full_name: input.repo_full_name,
            branch: input.branch,
            file_path: input.file_path,
            sync_trigger: input.sync_trigger.present().cloned(),
        },
    )
    .await?;

    Ok(back_with_success("Repository linked and code synced."))
}

pub async fn destroy(CurrentContext { user, .. }: CurrentContext, mut flow: Flow) -> laravel::Result<Redirect> {
    user.authorize(FlowPolicy::update, &flow).await?;
    repository_link::remove(&mut flow).await?;

    Ok(back_with_success("Repository link removed."))
}
