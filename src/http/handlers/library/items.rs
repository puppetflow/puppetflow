use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::Value;

use crate::http::CurrentWorkspace;
use crate::models::User;
use crate::services::library::catalog::{self, CatalogFilters};
use crate::services::library::{external_client, usage};

const SORTS: [&str; 5] = ["popular", "downloaded", "liked", "newest", "used"];

#[laravel::query]
pub struct CatalogQuery {
    r#type: Option<String>,
    search: Option<String>,
    category: Option<String>,
    sort: Option<String>,
    refresh: Option<String>,
}

impl CatalogQuery {
    fn validate(&self) -> laravel::Result<()> {
        let mut errors = InvalidInput::new();
        if self
            .r#type
            .as_deref()
            .is_some_and(|kind| !matches!(kind, "flow" | "snippet"))
        {
            errors.add("type", "The selected type is invalid.");
        }
        for (field, value) in [("search", &self.search), ("category", &self.category)] {
            if value.as_deref().is_some_and(|value| value.chars().count() > 255) {
                errors.add(
                    field,
                    format!("The {field} field must not be greater than 255 characters."),
                );
            }
        }
        if self.sort.as_deref().is_some_and(|sort| !SORTS.contains(&sort)) {
            errors.add("sort", "The selected sort is invalid.");
        }
        if self
            .refresh
            .as_deref()
            .is_some_and(|refresh| !matches!(refresh, "0" | "1"))
        {
            errors.add("refresh", "The refresh field must be true or false.");
        }

        if errors.is_empty() { Ok(()) } else { Err(errors.into()) }
    }
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    CurrentWorkspace(workspace): CurrentWorkspace,
    Query(query): Query<CatalogQuery>,
) -> laravel::Result<Json<Value>> {
    query.validate()?;

    let sort = query.sort.as_deref().unwrap_or("popular");
    let identity_hash = external_client::identity_hash(Some(&workspace.id), Some(&user.id));
    let catalog = catalog::items(CatalogFilters {
        kind: query.r#type.as_deref(),
        search: query.search.as_deref(),
        category: query.category.as_deref(),
        sort: Some(sort),
        refresh: query.refresh.as_deref() == Some("1"),
        identity_hash: Some(&identity_hash),
        workspace_id: Some(&workspace.id),
        user_id: Some(&user.id),
    })
    .await?;

    let payload = usage::with_snippet_dependency_lists(serde_json::to_value(&catalog)?);

    Ok(Json(usage::with_local_usage(payload, sort, &workspace.id).await?))
}
