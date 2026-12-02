pub mod assets;
pub mod folders;
pub mod uploads;

use laravel::db::col;
use laravel::prelude::*;
use laravel::validation::{DatabaseRules, Rule, Rules, Sometimes};

use crate::http::CurrentWorkspace;
use crate::models::MediaFolder;
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::services::feature_flags;

fn current_workspace_id(request: &Request) -> String {
    request
        .extension::<CurrentWorkspace>()
        .map(|workspace| workspace.id.clone())
        .unwrap_or_default()
}

/// `visibility` among the allowed scopes, and `team_id` / `folder_id` (or `parent_id`) of the
/// current workspace.
async fn placement_rules(request: &Request, rules: Rules, folder_key: &str) -> laravel::Result<Rules> {
    let workspace_id = current_workspace_id(request);

    Ok(rules
        .field(
            "visibility",
            [Rule::one_of(feature_flags::allowed_scopes("owner").await?)],
        )
        .field(
            "team_id",
            [Rule::from(
                Rule::exists(WorkspaceTeam::id).filter(col("workspace_id").eq(workspace_id.clone())),
            )],
        )
        .field(
            folder_key.to_owned(),
            [Rule::from(
                Rule::exists(MediaFolder::id).filter(col("workspace_id").eq(workspace_id)),
            )],
        ))
}

fn given<T>(value: Sometimes<T>) -> Option<T> {
    match value {
        Sometimes::Present(value) => Some(value),
        Sometimes::Missing => None,
    }
}

fn redirect_back(message: impl Into<String>) -> Response {
    crate::http::back_with_success(message).into_response()
}
