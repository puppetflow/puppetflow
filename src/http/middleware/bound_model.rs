use laravel::db;
use laravel::http::{Next, Request, Response, StatusCode, header, middleware};
use serde_json::json;

/// Web route parameters that PHP binds implicitly to a model, with the model and its table.
const BOUND_MODELS: [(&str, &str, &str); 21] = [
    ("flow", "Flow", "flows"),
    ("flow_version", "FlowVersion", "flow_versions"),
    ("flow_run", "FlowRun", "flow_runs"),
    ("flow_trigger", "FlowTrigger", "flow_triggers"),
    ("flow_action", "FlowAction", "flow_actions"),
    ("mailbox_watcher", "MailboxWatcher", "mailbox_watchers"),
    ("data_table", "DataTable", "data_tables"),
    ("data_table_column", "DataTableColumn", "data_table_columns"),
    ("snippet", "Snippet", "snippets"),
    ("snippet_version", "SnippetVersion", "snippet_versions"),
    ("media_asset", "MediaAsset", "media_assets"),
    ("media_folder", "MediaFolder", "media_folders"),
    ("folder", "Folder", "folders"),
    ("user_variable", "UserVariable", "user_variables"),
    ("ai_model", "AiModel", "ai_models"),
    ("channel", "NotificationChannel", "notification_channels"),
    ("integration", "Integration", "integrations"),
    ("workspace_proxy", "WorkspaceProxy", "workspace_proxies"),
    ("private_library", "PrivateLibrary", "private_libraries"),
    ("mcp_credential", "McpCredential", "mcp_credentials"),
    ("workspace", "Workspace", "workspaces"),
];

/// A JSON `404` from a bound route parameter that names no row carries PHP's
/// `ModelNotFoundException` message, for the first such parameter in the route.
#[middleware]
pub async fn name_missing_bound_model(request: Request, next: Next) -> laravel::Result<Response> {
    let params = request
        .current_route()
        .map(|route| route.params().to_vec())
        .unwrap_or_default();
    let response = next.run(request).await;
    let is_json = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    if response.status() != StatusCode::NOT_FOUND || !is_json || params.is_empty() {
        return Ok(response);
    }

    let (mut parts, body) = response.into_http().into_parts();
    let bytes = laravel::axum::body::to_bytes(body, 64 * 1024).await.unwrap_or_default();
    let message = match serde_json::from_slice::<serde_json::Value>(&bytes) {
        Ok(json) if json == json!({ "message": "" }) => missing_model(&params).await?,
        _ => None,
    };
    let body = match message {
        Some(message) => {
            parts.headers.remove(header::CONTENT_LENGTH);
            serde_json::to_vec(&json!({ "message": message })).unwrap_or_default()
        }
        None => bytes.to_vec(),
    };

    Ok(Response::from_http(laravel::axum::http::Response::from_parts(
        parts,
        laravel::axum::body::Body::from(body),
    )))
}

pub(crate) async fn missing_model(params: &[(String, String)]) -> laravel::Result<Option<String>> {
    for (name, value) in params {
        let Some((_, model, table)) = BOUND_MODELS.iter().find(|(parameter, ..)| parameter == name) else {
            continue;
        };
        let exists = db::table(*table)
            .filter(db::raw!("id::text = {value}"))
            .exists()
            .await?;
        if !exists {
            return Ok(Some(format!(
                "No query results for model [App\\Models\\{model}] {value}"
            )));
        }
    }

    Ok(None)
}
