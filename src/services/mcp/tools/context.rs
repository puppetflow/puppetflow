use crate::models::{User, Workspace, WorkspaceMcpSetting};

/// Who calls a tool, in which workspace, and where the endpoint's download routes live.
#[derive(Debug, Clone)]
pub struct McpToolContext {
    pub user: User,
    pub workspace: Workspace,
    pub setting: WorkspaceMcpSetting,
    /// `mcp.artifacts.download`, `mcp.oauth.artifacts.download` or `mcp.instance.artifacts.download`.
    pub artifact_route_name: &'static str,
    /// Where the endpoint's routes are mounted, such as `/api/mcp-server`, to build download URLs.
    pub server_path: String,
}

impl McpToolContext {
    /// The path of a run artifact download on this endpoint.
    pub fn artifact_path(&self, flow_id: &str, run_id: i64, kind: &str, filename: &str) -> String {
        format!(
            "{}/flows/{}/runs/{run_id}/artifacts/{}/{}",
            self.server_path,
            urlencoding::encode(flow_id),
            urlencoding::encode(kind),
            filename
                .split('/')
                .map(|segment| urlencoding::encode(segment).into_owned())
                .collect::<Vec<_>>()
                .join("/"),
        )
    }

    /// The path of a run recording download on this endpoint, or of its last frame.
    pub fn recording_path(&self, flow_id: &str, run_id: i64, lastshot: bool) -> String {
        format!(
            "{}/flows/{}/runs/{run_id}/recording{}",
            self.server_path,
            urlencoding::encode(flow_id),
            if lastshot { "/lastshot" } else { "" },
        )
    }
}
