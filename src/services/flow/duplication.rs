use laravel::db;
use laravel::str;

use crate::models::{Flow, User, WorkspaceProxy};
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use};
use crate::proprietary::authorization::{AuthorizationContext, assignment};
use crate::services::flow::persistence::{self, icon_upload_dir};
use crate::services::storage::uploads;
use crate::support::ids;

/// A present outer `Some` means the caller sent the key, even with a `null` value.
#[derive(Debug, Default)]
pub struct DuplicateAttributes {
    pub name: Option<String>,
    pub description: Option<Option<String>>,
    pub visibility: Option<String>,
    pub folder_id: Option<Option<String>>,
    pub workspace_folder_id: Option<Option<String>>,
    pub team_id: Option<Option<String>>,
}

/// Copies a flow (content, settings, icon) into `workspace_id`, owned by `user` and detached from
/// any library or repository source.
pub async fn duplicate(
    flow: &Flow,
    user: &User,
    workspace_id: &str,
    attributes: DuplicateAttributes,
) -> laravel::Result<Flow> {
    let visibility = attributes.visibility.clone().unwrap_or_else(|| flow.visibility.clone());
    let (folder_id, workspace_folder_id, team_id) = match visibility.as_str() {
        "owner" => (
            attributes.folder_id.clone().unwrap_or_else(|| {
                (flow.visibility == "owner" && flow.owner_id == user.id)
                    .then(|| flow.folder_id.clone())
                    .flatten()
            }),
            None,
            None,
        ),
        "workspace" => (
            None,
            attributes.workspace_folder_id.clone().unwrap_or_else(|| {
                (flow.visibility == "workspace")
                    .then(|| flow.workspace_folder_id.clone())
                    .flatten()
            }),
            None,
        ),
        _ => (
            None,
            attributes.workspace_folder_id.clone().unwrap_or_else(|| {
                (flow.visibility == "team")
                    .then(|| flow.workspace_folder_id.clone())
                    .flatten()
            }),
            attributes
                .team_id
                .clone()
                .unwrap_or_else(|| (flow.visibility == "team").then(|| flow.team_id.clone()).flatten()),
        ),
    };
    let name = attributes
        .name
        .clone()
        .unwrap_or_else(|| format!("{} (copy)", flow.name));
    let description = attributes
        .description
        .clone()
        .unwrap_or_else(|| flow.description.clone());

    let source = flow.clone();
    let user_id = user.id.clone();
    let workspace = workspace_id.to_owned();
    let actor = user.clone();
    let mut copy = db::transaction(async move |_| {
        let (mut proxy_mode, mut workspace_proxy_id) = (source.proxy_mode.clone(), source.workspace_proxy_id);
        if proxy_mode == "specific" {
            let context = AuthorizationContext::for_workspace(&actor, &workspace).await?;
            let usable = match workspace_proxy_id {
                Some(proxy_id) => WorkspaceProxy::query()
                    .filter(WorkspaceProxy::id.eq(proxy_id))
                    .filter(shared_use(
                        &context,
                        &SharedColumns::of("workspace_proxies")
                            .scope("visibility")
                            .always_visible("managed_by_env"),
                    ))
                    .lock_for_update()
                    .first()
                    .await?
                    .is_some(),
                None => false,
            };
            if !usable {
                proxy_mode = "none".to_owned();
                workspace_proxy_id = None;
            }
        }
        assignment::validate(
            &workspace,
            &user_id,
            &visibility,
            team_id.as_deref(),
            folder_id.as_deref(),
            workspace_folder_id.as_deref(),
        )
        .await?;

        let mut copy = Flow::create()
            .id(ids::generate(Flow::ID_PREFIX))
            .name(name)
            .description(description)
            .code(source.code.clone())
            .workspace_id(workspace.clone())
            .folder_id(folder_id)
            .owner_id(user_id.clone())
            .is_published(source.is_published)
            .visibility(visibility.clone())
            .timeout_seconds(source.timeout_seconds)
            .max_retries(source.max_retries)
            .include_raw_output(source.include_raw_output)
            .manual_input(source.manual_input.clone())
            .runs_retention_limit(source.runs_retention_limit)
            .viewport_width(source.viewport_width)
            .viewport_height(source.viewport_height)
            .default_inputs(source.default_inputs.clone())
            .export_artifacts_screenshots(source.export_artifacts_screenshots)
            .export_artifacts_downloads(source.export_artifacts_downloads)
            .icon_type(source.icon_type.clone())
            .icon_value(source.icon_value.clone())
            .icon_color(source.icon_color.clone())
            .export_artifacts_recording(source.export_artifacts_recording)
            .source_type("code".to_owned())
            .workspace_folder_id(workspace_folder_id)
            .team_id(team_id)
            .include_input_in_output(source.include_input_in_output)
            .include_context_in_output(source.include_context_in_output)
            .readme(source.readme.clone())
            .cover_color(source.cover_color.clone())
            .always_success_response(source.always_success_response)
            .disable_web_security(source.disable_web_security)
            .operator_seconds(source.operator_seconds)
            .flow_type(source.flow_type.clone())
            .nodal_graph(source.nodal_graph.clone())
            .available_in_mcp(source.available_in_mcp)
            .content_updated_at(Some(
                source.content_updated_at.unwrap_or_else(|| laravel::now().timestamp()),
            ))
            .manual_run_score(source.manual_run_score)
            .manual_run_production_mode(source.manual_run_production_mode)
            .manual_run_score_state(source.manual_run_score_state.clone())
            .manual_run_score_updated_at(source.manual_run_score_updated_at)
            .queue_index(source.queue_index)
            .keyboard_speed(source.keyboard_speed)
            .proxy_mode(proxy_mode)
            .workspace_proxy_id(workspace_proxy_id)
            .proxy_filter_rules(source.proxy_filter_rules.clone())
            .finally_enabled(source.finally_enabled)
            .cookie_generation(source.cookie_generation)
            .user_agent(source.user_agent.clone())
            .language(source.language.clone())
            .click_markers_enabled(source.click_markers_enabled)
            .await?;
        persistence::publish_initial_version(&mut copy, source.is_published).await?;

        Ok(copy)
    })
    .await?;

    if flow.icon_type == "upload"
        && let Some(path) = flow.icon_upload_path.as_deref().filter(|path| !path.is_empty())
        && uploads::exists(path).await?
    {
        let filename = format!("{}/{}{}", icon_upload_dir(&copy), str::random(40), extension(path));
        uploads::copy(path, &filename).await?;
        copy.update().icon_upload_path(Some(filename)).await?;
    }

    Ok(copy)
}

fn extension(path: &str) -> String {
    let basename = path.rsplit('/').next().unwrap_or(path);
    match basename.rsplit_once('.') {
        Some((_, extension)) => format!(".{extension}"),
        None => ".".to_owned(),
    }
}
