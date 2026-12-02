use serde_json::{Value, json};

/// The query string of an explorer page, as sent by the explorer frontend.
#[laravel::query]
pub struct ExplorerQuery {
    pub search: Option<String>,
    pub view: Option<String>,
    pub folder_id: Option<String>,
    pub owner_id: Option<String>,
    pub team_id: Option<String>,
    pub search_everywhere: Option<String>,
}

/// The normalized query string of an explorer page (flows, media...).
#[derive(Clone, Debug, Default)]
pub struct ExplorerFilters {
    pub search: String,
    pub view: String,
    pub folder_id: Option<String>,
    pub owner_id: Option<String>,
    pub team_id: Option<String>,
    pub everywhere: bool,
}

impl ExplorerFilters {
    pub fn from_query(query: ExplorerQuery) -> Self {
        let search = query.search.unwrap_or_default();
        let everywhere = query.search_everywhere.as_deref().is_some_and(is_truthy) && !search.is_empty();

        Self {
            view: query.view.unwrap_or_default(),
            folder_id: non_blank(query.folder_id),
            owner_id: non_blank(query.owner_id),
            team_id: non_blank(query.team_id),
            everywhere,
            search,
        }
    }

    pub fn is_workspace_view(&self) -> bool {
        self.view == "workspace"
    }

    pub fn is_users_view(&self) -> bool {
        self.view == "users"
    }

    /// The `filters` prop of the explorer frontend.
    pub fn to_payload(&self, folder_id: Option<&str>, owner_id: Option<&str>, team_id: Option<&str>) -> Value {
        json!({
            "search": self.search,
            "folder_id": folder_id,
            "view": self.view,
            "owner_id": owner_id,
            "team_id": team_id,
            "search_everywhere": self.everywhere.then_some("1"),
        })
    }
}

/// A query string flag the way checkboxes and links send it: `1`, `true`, `on` or `yes`.
pub fn is_truthy(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes")
}

fn non_blank(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}
