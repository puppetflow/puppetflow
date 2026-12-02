use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value};

use crate::models::{Snippet, User, Workspace};
use crate::proprietary::authorization::assignment;
use crate::proprietary::policies::SnippetPolicy;
use crate::proprietary::services::feature_flags;
use crate::rules::{NodalGraphContext, nodal_catalog_entries, validate_nodal_graph};
use crate::services::flow::attributes::{self, Field};
use crate::services::flow::{code_validator, nodal_compiler, persistence, resource_reference_validator};
use crate::support::ids;
use crate::support::json_column::{self, JsonText};

use super::{arguments, is_library_locked, versions};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Created,
    Updated,
}

impl Operation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
        }
    }
}

pub struct Written {
    pub operation: Operation,
    pub snippet: Snippet,
}

struct Content {
    args: String,
    code: String,
    nodal_graph: Option<Value>,
}

/// Creates a snippet, or replaces the content of the snippet `snippet_id` names, from its code
/// (`snippet_type` `code`) or its nodal graph (`nodal`), as MCP authoring tools write snippets.
pub async fn write(
    attributes: &Map<String, Value>,
    snippet_type: &str,
    user: &User,
    workspace: &Workspace,
) -> laravel::Result<Written> {
    feature_flags::abort_if_disabled("snippets_enabled").await?;
    let snippet_id = attributes
        .get("snippet_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();

    if snippet_id.is_empty() {
        user.authorize(SnippetPolicy::create, ()).await?;
        let validated = validate_metadata(attributes, true).await?;
        let content = validated_content(attributes, snippet_type, user, workspace, None).await?;
        let scope = validated
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("owner")
            .to_owned();
        let team_id = if scope == "team" {
            text(validated.get("team_id"))
        } else {
            None
        };
        assignment::validate(&workspace.id, &user.id, &scope, team_id.as_deref(), None, None).await?;

        let snippet_type = snippet_type.to_owned();
        let snippet = db::transaction_with_attempts(3, async |_| {
            let mut snippet = create!(Snippet {
                id: ids::generate(Snippet::ID_PREFIX),
                workspace_id: &workspace.id,
                user_id: Some(user.id.clone()),
                label: text(validated.get("label")).unwrap_or_default(),
                description: text(validated.get("description")),
                group: nullable_trimmed(validated.get("group")),
                args: Some(content.args.clone()),
                code: &content.code,
                nodal_graph: content.nodal_graph.clone(),
                snippet_type: &snippet_type,
                scope: &scope,
                team_id: team_id.clone(),
                is_active: validated.get("is_active").and_then(Value::as_bool).unwrap_or(true),
                content_updated_at: Some(laravel::now()),
            })
            .await?;
            if validated.get("publish") == Some(&Value::Bool(true)) {
                versions::publish(&mut snippet, Some(&user.id)).await?;
            }

            Ok(snippet)
        })
        .await?;

        return Ok(Written {
            operation: Operation::Created,
            snippet: fresh(snippet).await?,
        });
    }

    let editable = find(&workspace.id, &snippet_id, false).await?;
    let editable = assert_editable(editable, snippet_type, user).await?;
    let validated = validate_metadata(attributes, false).await?;
    let content = validated_content(attributes, snippet_type, user, workspace, Some(&editable)).await?;

    db::transaction_with_attempts(3, async |_| {
        let snippet = find(&workspace.id, &snippet_id, true).await?;
        let mut snippet = assert_editable(snippet, snippet_type, user).await?;
        let client_timestamp = match validated.get("content_updated_at") {
            Some(Value::String(timestamp)) => timestamp.clone(),
            _ => {
                return Err(InvalidInput::new()
                    .with("content_updated_at", "The content timestamp is required.")
                    .into());
            }
        };
        ensure_current(&client_timestamp, &snippet)?;

        let scope = validated
            .get("scope")
            .and_then(Value::as_str)
            .map_or_else(|| snippet.scope.clone(), str::to_owned);
        let team_id = if scope == "team" {
            match validated.get("team_id") {
                Some(team_id) => text(Some(team_id)),
                None => snippet.team_id.clone(),
            }
        } else {
            None
        };
        if scope != snippet.scope || team_id != snippet.team_id {
            user.authorize(SnippetPolicy::manage_scope, &snippet).await?;
        }
        assignment::validate(
            &workspace.id,
            snippet.user_id.as_deref().unwrap_or_default(),
            &scope,
            team_id.as_deref(),
            None,
            None,
        )
        .await?;

        let label = text(validated.get("label")).unwrap_or_else(|| snippet.label.clone());
        let description = match validated.get("description") {
            Some(description) => text(Some(description)),
            None => snippet.description.clone(),
        };
        let group = match validated.get("group") {
            Some(group) => nullable_trimmed(Some(group)),
            None => snippet.group.clone(),
        };
        let is_active = validated
            .get("is_active")
            .and_then(Value::as_bool)
            .unwrap_or(snippet.is_active);
        let content_changed = snippet.args.as_deref() != Some(content.args.as_str())
            || snippet.code != content.code
            || snippet.snippet_type != snippet_type
            || *snippet.nodal_graph != content.nodal_graph
            || snippet.label != label
            || snippet.description != description
            || snippet.group != group
            || snippet.is_active != is_active
            || snippet.scope != scope
            || snippet.team_id != team_id;

        json_column::update(&mut snippet, |snippet| {
            snippet.label = label;
            snippet.description = description;
            snippet.group = group;
            snippet.is_active = is_active;
            snippet.args = Some(content.args.clone());
            snippet.code = content.code.clone();
            snippet.nodal_graph = JsonText(content.nodal_graph.clone());
            snippet.snippet_type = snippet_type.to_owned();
            snippet.scope = scope;
            snippet.team_id = team_id;
            if content_changed {
                snippet.content_updated_at = Some(laravel::now().timestamp());
            }
        })
        .await?;

        if validated.get("publish") == Some(&Value::Bool(true)) {
            versions::publish(&mut snippet, Some(&user.id)).await?;
        }

        Ok(Written {
            operation: Operation::Updated,
            snippet: fresh(snippet).await?,
        })
    })
    .await
}

async fn validate_metadata(attributes: &Map<String, Value>, creating: bool) -> laravel::Result<Map<String, Value>> {
    let label = Field::string("label").max(255);
    let content_updated_at = Field::string("content_updated_at");

    attributes::validate(
        attributes,
        &[
            if creating { label.required() } else { label.sometimes() },
            Field::string("description").sometimes().nullable().max(1000),
            Field::string("group").sometimes().nullable().max(255),
            Field::any("scope")
                .sometimes()
                .one_of(feature_flags::allowed_scopes("owner").await?),
            Field::string("team_id").sometimes().nullable(),
            Field::boolean("is_active").sometimes(),
            Field::boolean("publish").sometimes(),
            if creating {
                content_updated_at.sometimes()
            } else {
                content_updated_at.required()
            },
        ],
    )
}

async fn validated_content(
    attributes: &Map<String, Value>,
    snippet_type: &str,
    user: &User,
    workspace: &Workspace,
    existing: Option<&Snippet>,
) -> laravel::Result<Content> {
    let validated = attributes::validate(attributes, &[Field::string("args").sometimes().nullable().max(500)])?;
    let args = match validated.get("args") {
        Some(args) => args.as_str().unwrap_or_default().to_owned(),
        None => existing.and_then(|snippet| snippet.args.clone()).unwrap_or_default(),
    };
    let function_arguments = arguments::validate(&args)?;

    if snippet_type == "code" {
        let validated = attributes::validate(attributes, &[Field::string("code").required()])?;
        let code = validated
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        code_validator::validate_function_body(&code, &function_arguments).await?;

        return Ok(Content {
            args,
            code,
            nodal_graph: None,
        });
    }

    if snippet_type != "nodal" {
        return Err(InvalidInput::new()
            .with("snippet_type", "The snippet type must be code or nodal.")
            .into());
    }

    let mut extra = Vec::new();
    if let Some(graph) = attributes
        .get("nodal_graph")
        .filter(|graph| graph.is_object() || graph.is_array())
        && let Err(message) = validate_nodal_graph(graph, NodalGraphContext::Function, true, nodal_catalog_entries()?)
    {
        extra.push(("nodal_graph".to_owned(), message));
    }
    let validated = attributes::validate_with(attributes, &[Field::array("nodal_graph").required()], extra)?;
    let graph = validated.get("nodal_graph").cloned().unwrap_or(Value::Null);
    resource_reference_validator::validate(&graph, user, workspace, None).await?;
    let code = nodal_compiler::compile(&graph, "function", &function_arguments).await?;

    Ok(Content {
        args,
        code,
        nodal_graph: Some(graph),
    })
}

async fn find(workspace_id: &str, snippet_id: &str, lock: bool) -> laravel::Result<Option<Snippet>> {
    let query = Snippet::query()
        .filter(Snippet::workspace_id.eq(workspace_id))
        .filter(Snippet::id.eq(snippet_id));

    if lock {
        query.lock_for_update().first().await
    } else {
        query.first().await
    }
}

async fn assert_editable(snippet: Option<Snippet>, snippet_type: &str, user: &User) -> laravel::Result<Snippet> {
    let Some(snippet) = snippet else {
        return Err(not_editable("Snippet not found or not editable."));
    };
    if !user.can(SnippetPolicy::update, &snippet).await? || snippet.stale {
        return Err(not_editable("Snippet not found or not editable."));
    }
    if is_library_locked(&snippet) {
        return Err(not_editable(
            "Library snippets cannot be edited. Duplicate the snippet first.",
        ));
    }
    if snippet.snippet_type != snippet_type {
        return Err(not_editable("Snippet type cannot be changed after creation."));
    }

    Ok(snippet)
}

fn not_editable(message: &str) -> laravel::Error {
    InvalidInput::new().with("snippet_id", message).into()
}

fn ensure_current(client_timestamp: &str, snippet: &Snippet) -> laravel::Result<()> {
    let Some(client) = persistence::timestamp(&Value::String(client_timestamp.to_owned())) else {
        return Err(InvalidInput::new()
            .with("content_updated_at", "The content timestamp is invalid.")
            .into());
    };
    if snippet.content_updated_at.or(snippet.updated_at) != Some(client) {
        return Err(InvalidInput::new()
            .with(
                "content_updated_at",
                "This snippet changed since it was read. Read the latest source and retry.",
            )
            .into());
    }

    Ok(())
}

async fn fresh(snippet: Snippet) -> laravel::Result<Snippet> {
    let mut snippet = snippet.fresh().await?.unwrap_or(snippet);
    snippet.load(Snippet::published_version).await?;

    Ok(snippet)
}

fn text(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_owned)
}

fn nullable_trimmed(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}
