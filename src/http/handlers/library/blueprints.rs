// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::db::{self, col};
use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::url;
use laravel::validation::{InvalidInput, Rule, Rules, Sometimes, ValidatesRequest};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::dto::library::LibraryImportOverrides;
use crate::http::CurrentWorkspace;
use crate::models::{Snippet, SnippetVersion, User};
use crate::rules::{AllowedScope, PhpArray, PhpBoolean, PhpStringValue, php_bool};
use crate::services::library::importer::{self, ImportSelection, ImportedFlow};
use crate::services::library::{catalog, external_client};
use crate::services::storage::uploads;
use crate::support::json::format as php_date;

#[laravel::input]
pub struct ImportBlueprint {
    #[validate(PhpArray)]
    flows: Option<Value>,
    #[validate(PhpArray)]
    snippets: Option<Value>,
    #[validate(PhpBoolean)]
    include_snippets: Option<Value>,
    #[validate(PhpBoolean)]
    create_data_tables: Option<Value>,
    overrides: Option<ImportOverrides>,
    #[validate(AllowedScope::owner())]
    scope: Option<String>,
    team_id: Sometimes<Option<String>>,
}

#[laravel::input]
pub struct ImportOverrides {
    #[validate(max_length(128))]
    name: Option<String>,
    #[validate(max_length(255))]
    label: Option<String>,
    #[validate(max_length(1000))]
    description: Sometimes<Option<String>>,
    #[validate(max_length(255))]
    group: Sometimes<Option<String>>,
    #[validate(AllowedScope::owner())]
    visibility: Option<String>,
    #[validate(AllowedScope::owner())]
    scope: Option<String>,
    team_id: Sometimes<Option<String>>,
    #[validate(exists(User::id))]
    owner_id: Option<String>,
    folder_id: Sometimes<Option<String>>,
    workspace_folder_id: Sometimes<Option<String>>,
}

impl ValidatesRequest for ImportBlueprint {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        Ok(request.authenticated().await?)
    }

    async fn rules(&self, _request: &Request, mut rules: Rules) -> laravel::Result<Rules> {
        for (field, value) in [("flows", &self.flows), ("snippets", &self.snippets)] {
            for key in item_keys(value.as_ref()) {
                rules = rules.field(format!("{field}.{key}"), [Rule::custom(PhpStringValue)]);
            }
        }

        Ok(rules)
    }
}

fn item_keys(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => (0..items.len()).map(|index| index.to_string()).collect(),
        Some(Value::Object(map)) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

fn references(value: Option<Value>) -> Vec<String> {
    let items: Vec<Value> = match value {
        Some(Value::Array(items)) => items,
        Some(Value::Object(map)) => map.into_iter().map(|(_, item)| item).collect(),
        _ => Vec::new(),
    };
    items
        .into_iter()
        .filter_map(|item| item.as_str().map(str::to_owned))
        .collect()
}

pub async fn import(
    Authenticated(user): Authenticated<User>,
    CurrentWorkspace(workspace): CurrentWorkspace,
    Params(namespace): Params<String>,
    Valid(input): Valid<ImportBlueprint>,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    let overrides = match input.overrides {
        Some(overrides) => resolve_overrides(overrides, &workspace.id).await?,
        None => LibraryImportOverrides::default(),
    };
    let team_id = match input.team_id {
        Sometimes::Present(team_id) => resolve_team_id(team_id, &workspace.id).await?,
        Sometimes::Missing => None,
    };

    let imported = importer::import(
        &namespace,
        ImportSelection {
            flows: references(input.flows),
            snippets: references(input.snippets),
            include_snippets: input
                .include_snippets
                .filter(|value| !value.is_null())
                .is_none_or(|value| php_bool(&value)),
            create_data_tables: input
                .create_data_tables
                .filter(|value| !value.is_null())
                .is_none_or(|value| php_bool(&value)),
            overrides,
            scope: input.scope,
            team_id,
        },
        &user,
        &workspace,
    )
    .await?;

    let url = match (
        imported.flows.first().map(|imported| &imported.flow),
        imported.snippets.last(),
    ) {
        (Some(flow), _) => format!("{}#code", url::to(&format!("/flows/{}", flow.id))),
        (None, Some(snippet)) => format!("{}?s={}", url::to("/snippets"), snippet.id),
        (None, None) => return Err(laravel::Error::msg("Library import produced no resources.")),
    };
    let mut snippets = Vec::with_capacity(imported.snippets.len());
    for snippet in &imported.snippets {
        snippets.push(snippet_json(snippet).await?);
    }

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "blueprint": imported.blueprint,
            "resources": {
                "flows": imported.flows.iter().map(flow_json).collect::<Vec<_>>(),
                "snippets": snippets,
            },
            "url": url,
        })),
    ))
}

pub async fn upvote(
    Authenticated(user): Authenticated<User>,
    CurrentWorkspace(workspace): CurrentWorkspace,
    Params(namespace): Params<String>,
) -> laravel::Result<Json<Value>> {
    let blueprint = catalog::find_blueprint(&namespace, false, Some(&workspace.id), Some(&user.id))
        .await?
        .ok_or_else(|| laravel::abort(404))?;
    if blueprint.source_kind == "private" {
        return Err(laravel::abort_with(422, "Private libraries cannot be liked."));
    }
    let external_id = blueprint
        .stats
        .id
        .filter(|id| *id > 0)
        .ok_or_else(|| laravel::abort_with(502, "Library stats service is unavailable."))?;

    let result = external_client::upvote(
        external_id,
        &external_client::identity_hash(Some(&workspace.id), Some(&user.id)),
        json!({ "namespace": namespace }),
    )
    .await
    .ok_or_else(|| laravel::abort_with(502, "Library stats service is unavailable."))?;

    Ok(Json(result))
}

async fn resolve_overrides(overrides: ImportOverrides, workspace_id: &str) -> laravel::Result<LibraryImportOverrides> {
    let owner_id = match overrides.owner_id {
        Some(owner_id) => Some(
            workspace_member_id(&owner_id, workspace_id)
                .await?
                .ok_or_else(|| laravel::abort_with(422, "The selected owner is not a workspace member."))?,
        ),
        None => None,
    };
    let team_id = match overrides.team_id {
        Sometimes::Present(team_id) => resolve_team_id(team_id, workspace_id).await?,
        Sometimes::Missing => None,
    };
    let folder_id = match overrides.folder_id {
        Sometimes::Present(folder_id) => resolve_folder_id(folder_id, workspace_id, "folder_id").await?,
        Sometimes::Missing => None,
    };
    let workspace_folder_id = match overrides.workspace_folder_id {
        Sometimes::Present(folder_id) => resolve_folder_id(folder_id, workspace_id, "workspace_folder_id").await?,
        Sometimes::Missing => None,
    };

    Ok(LibraryImportOverrides {
        name: overrides.name,
        label: overrides.label,
        has_description: !overrides.description.is_missing(),
        description: overrides.description.present().cloned().flatten(),
        has_group: !overrides.group.is_missing(),
        group: overrides.group.present().cloned().flatten(),
        visibility: overrides.visibility,
        scope: overrides.scope,
        team_id,
        owner_id,
        folder_id,
        workspace_folder_id,
    })
}

async fn workspace_member_id(user_id: &str, workspace_id: &str) -> laravel::Result<Option<String>> {
    let is_member = db::table("user_workspace")
        .filter(col("user_id").eq(user_id))
        .filter(col("workspace_id").eq(workspace_id))
        .exists()
        .await?;

    Ok(is_member.then(|| user_id.to_owned()))
}

async fn resolve_team_id(team_id: Option<String>, workspace_id: &str) -> laravel::Result<Option<String>> {
    let Some(team_id) = team_id.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let exists = db::table("workspace_teams")
        .filter(col("workspace_id").eq(workspace_id))
        .filter(col("id").eq(team_id.as_str()))
        .exists()
        .await?;
    if !exists {
        return Err(InvalidInput::new()
            .with("team_id", "The selected team is invalid.")
            .into());
    }

    Ok(Some(team_id))
}

async fn resolve_folder_id(
    folder_id: Option<String>,
    workspace_id: &str,
    key: &str,
) -> laravel::Result<Option<String>> {
    let Some(folder_id) = folder_id.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let exists = db::table("folders")
        .filter(col("workspace_id").eq(workspace_id))
        .filter(col("id").eq(folder_id.as_str()))
        .exists()
        .await?;
    if !exists {
        return Err(InvalidInput::new().with(key, "The selected folder is invalid.").into());
    }

    Ok(Some(folder_id))
}

fn flow_json(imported: &ImportedFlow) -> Value {
    let flow = &imported.flow;
    let mut columns = columns(flow, &[]);
    for (key, value) in [
        ("last_run_at", &flow.last_run_at),
        ("created_at", &flow.created_at),
        ("updated_at", &flow.updated_at),
        ("library_imported_at", &flow.library_imported_at),
        ("content_updated_at", &flow.content_updated_at),
    ] {
        columns.insert(key.to_owned(), date(value.as_ref()));
    }
    let mut attributes: Map<String, Value> = imported
        .attributes
        .iter()
        .map(|key| ((*key).to_owned(), columns.remove(*key).unwrap_or(Value::Null)))
        .collect();
    let icon_url = flow
        .icon_upload_path
        .as_deref()
        .filter(|path| flow.icon_type == "upload" && !path.is_empty())
        .and_then(|path| {
            uploads::url(
                path,
                Some(flow.updated_at.map_or(0, |updated_at| updated_at.as_second())),
            )
            .ok()
        });
    attributes.insert("icon_url".to_owned(), json!(icon_url));
    attributes.insert(
        "library_locked".to_owned(),
        json!(library_locked(flow.library_reference.as_deref())),
    );

    Value::Object(attributes)
}

async fn snippet_json(snippet: &Snippet) -> laravel::Result<Value> {
    let mut attributes = columns(snippet, &["user", "team", "published_version"]);
    for (key, value) in [
        ("created_at", &snippet.created_at),
        ("updated_at", &snippet.updated_at),
        ("library_imported_at", &snippet.library_imported_at),
        ("content_updated_at", &snippet.content_updated_at),
    ] {
        attributes.insert(key.to_owned(), date(value.as_ref()));
    }
    let published_version_number = match snippet.published_version_id {
        Some(id) => SnippetVersion::find(id).await?.map(|version| version.version),
        None => None,
    };
    attributes.insert(
        "library_locked".to_owned(),
        json!(library_locked(snippet.library_reference.as_deref())),
    );
    attributes.insert("published_version_number".to_owned(), json!(published_version_number));

    Ok(Value::Object(attributes))
}

fn columns(model: &impl Serialize, relations: &[&str]) -> Map<String, Value> {
    let mut attributes = match serde_json::to_value(model) {
        Ok(Value::Object(attributes)) => attributes,
        _ => Map::new(),
    };
    for relation in relations {
        attributes.remove(*relation);
    }

    attributes
}

fn date(value: Option<&laravel::time::Timestamp>) -> Value {
    value.map_or(Value::Null, |value| Value::String(php_date(value)))
}

fn library_locked(reference: Option<&str>) -> bool {
    reference.is_some_and(|reference| !reference.is_empty() && reference != "0")
}
