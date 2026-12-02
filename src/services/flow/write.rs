use laravel::auth::Authorizable;
use laravel::db;
use laravel::model::create;
use laravel::time::Timestamp;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use crate::config::puppetflow::Puppetflow;
use crate::models::{Flow, FlowVersion, User, Workspace};
use crate::proprietary::authorization::assignment;
use crate::proprietary::policies::FlowPolicy;
use crate::proprietary::services::feature_flags;
use crate::rules::{NodalGraphContext, nodal_catalog_entries, validate_nodal_graph};
use crate::services::flow::attributes::{self, Field};
use crate::services::flow::serialization::is_library_locked;
use crate::services::flow::{code_validator, creation, nodal_compiler, persistence, resource_reference_validator};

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
    pub flow: Flow,
}

/// Creates a flow, or replaces the content of the flow `flow_id` names, from its code
/// (`flow_type` `code`) or its nodal graph (`nodal`), as MCP authoring tools write flows.
pub async fn write(
    attributes: &Map<String, Value>,
    flow_type: &str,
    user: &User,
    workspace: &Workspace,
) -> laravel::Result<Written> {
    let flow_id = attributes
        .get("flow_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    if flow_id.is_empty() {
        user.authorize(FlowPolicy::create, ()).await?;
        let content = validated_content(attributes, flow_type, user, workspace, None).await?;
        let mut creation_attributes = attributes.clone();
        creation_attributes.remove("flow_id");
        creation_attributes.remove("content_updated_at");
        creation_attributes.extend(content);
        creation_attributes.insert("flow_type".to_owned(), json!(flow_type));
        creation_attributes.insert("available_in_mcp".to_owned(), json!(true));
        let flow = creation::create(&creation_attributes, user, workspace, true, None).await?;
        let flow = flow.fresh().await?.unwrap_or(flow);

        return Ok(Written {
            operation: Operation::Created,
            flow,
        });
    }

    let editable = find(&workspace.id, &flow_id, false).await?;
    let editable = assert_editable(editable, user).await?;
    let content = validated_content(attributes, flow_type, user, workspace, Some(&editable)).await?;

    let attributes = attributes.clone();
    let user = user.clone();
    let workspace = workspace.clone();
    let flow_type = flow_type.to_owned();
    db::transaction(async move |_| {
        let flow = find(&workspace.id, &flow_id, true).await?;
        let mut flow = assert_editable(flow, &user).await?;

        let queues = laravel::config().section::<Puppetflow>().queues_counter;
        let validated = attributes::validate(
            &attributes,
            &[
                Field::string("name").sometimes().max(128),
                Field::string("description").sometimes().nullable(),
                Field::any("visibility")
                    .sometimes()
                    .one_of(feature_flags::allowed_scopes("owner").await?),
                Field::string("team_id").sometimes().nullable(),
                Field::string("folder_id").sometimes().nullable(),
                Field::string("workspace_folder_id").sometimes().nullable(),
                Field::boolean("available_in_mcp").sometimes(),
                Field::boolean("finally_enabled").sometimes(),
                Field::integer("queue_index").sometimes().nullable().min(1).max(queues),
                Field::boolean("is_published").sometimes(),
                Field::string("content_updated_at").required(),
            ],
        )?;
        ensure_current(
            validated
                .get("content_updated_at")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            &flow,
        )?;

        let visibility = validated
            .get("visibility")
            .map(persistence::text)
            .unwrap_or_else(|| flow.visibility.clone());
        let chosen = |key: &str, current: Option<&String>, keeps_current: bool| -> Option<String> {
            match validated.get(key) {
                Some(value) => value.as_str().map(str::to_owned),
                None => keeps_current.then(|| current.cloned()).flatten(),
            }
        };
        let team_id = (visibility == "team")
            .then(|| chosen("team_id", flow.team_id.as_ref(), flow.visibility == "team"))
            .flatten();
        let folder_id = (visibility == "owner")
            .then(|| chosen("folder_id", flow.folder_id.as_ref(), flow.visibility == "owner"))
            .flatten();
        let workspace_folder_id = matches!(visibility.as_str(), "workspace" | "team")
            .then(|| {
                chosen(
                    "workspace_folder_id",
                    flow.workspace_folder_id.as_ref(),
                    matches!(flow.visibility.as_str(), "workspace" | "team"),
                )
            })
            .flatten();
        assignment::validate(
            &workspace.id,
            &flow.owner_id,
            &visibility,
            team_id.as_deref(),
            folder_id.as_deref(),
            workspace_folder_id.as_deref(),
        )
        .await?;

        let mut data: Map<String, Value> = validated
            .iter()
            .filter(|(key, _)| {
                matches!(
                    key.as_str(),
                    "name" | "description" | "available_in_mcp" | "finally_enabled" | "queue_index"
                )
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        data.extend(content);
        data.insert("source_type".to_owned(), json!("code"));
        data.insert("flow_type".to_owned(), json!(flow_type));
        data.insert("visibility".to_owned(), json!(visibility));
        data.insert("team_id".to_owned(), json!(team_id));
        data.insert("folder_id".to_owned(), json!(folder_id));
        data.insert("workspace_folder_id".to_owned(), json!(workspace_folder_id));
        persistence::update(&mut flow, &data).await?;

        if let Some(is_published) = validated.get("is_published").and_then(Value::as_bool) {
            if is_published {
                publish(&mut flow, &user).await?;
            } else {
                flow.update().is_published(false).await?;
            }
        }

        let flow = flow.fresh().await?.unwrap_or(flow);

        Ok(Written {
            operation: Operation::Updated,
            flow,
        })
    })
    .await
}

/// Publishes the flow's current content, reusing the published version when it already matches.
pub async fn publish(flow: &mut Flow, user: &User) -> laravel::Result<FlowVersion> {
    let published = match flow.published_version_id {
        Some(id) => FlowVersion::find(id).await?,
        None => None,
    };
    let same_content = published.as_ref().is_some_and(|published| {
        published.flow_type == flow.flow_type
            && published.code == flow.code
            && (flow.flow_type != "nodal" || published.nodal_graph == flow.nodal_graph)
    });

    let version = match published {
        Some(published) if same_content => published,
        _ => {
            let latest: Option<i32> = FlowVersion::query()
                .filter(FlowVersion::flow_id.eq(&flow.id))
                .max(FlowVersion::version)
                .await?;
            create!(FlowVersion {
                flow_id: &flow.id,
                version: latest.map_or(1, |latest| latest + 1),
                code: flow.code.clone(),
                nodal_graph: if flow.flow_type == "nodal" {
                    flow.nodal_graph.as_ref().cloned()
                } else {
                    None
                },
                flow_type: &flow.flow_type,
                published_by: user.id.clone(),
                published_at: laravel::now(),
            })
            .await?
        }
    };

    flow.update()
        .published_version_id(version.id)
        .is_published(true)
        .await?;

    Ok(version)
}

async fn find(workspace_id: &str, flow_id: &str, lock: bool) -> laravel::Result<Option<Flow>> {
    let query = Flow::query()
        .filter(Flow::workspace_id.eq(workspace_id))
        .filter(Flow::id.eq(flow_id));

    if lock {
        query.lock_for_update().first().await
    } else {
        query.first().await
    }
}

async fn assert_editable(flow: Option<Flow>, user: &User) -> laravel::Result<Flow> {
    let Some(flow) = flow else {
        return Err(not_editable());
    };
    if !user.can(FlowPolicy::update, &flow).await? {
        return Err(not_editable());
    }
    if is_library_locked(&flow) || flow.source_type != "code" {
        return Err(InvalidInput::new()
            .with(
                "flow_id",
                "Library and repository flows cannot be edited. Duplicate the flow first.",
            )
            .into());
    }

    Ok(flow)
}

fn not_editable() -> laravel::Error {
    InvalidInput::new()
        .with("flow_id", "Flow not found or not editable.")
        .into()
}

async fn validated_content(
    attributes: &Map<String, Value>,
    flow_type: &str,
    user: &User,
    workspace: &Workspace,
    flow: Option<&Flow>,
) -> laravel::Result<Map<String, Value>> {
    if flow_type == "code" {
        let validated = attributes::validate(attributes, &[Field::string("code").required()])?;
        let code = validated
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        code_validator::validate(&code).await?;

        return Ok(Map::from_iter([
            ("code".to_owned(), json!(code)),
            ("nodal_graph".to_owned(), Value::Null),
        ]));
    }

    let mut extra = Vec::new();
    if let Some(graph) = attributes
        .get("nodal_graph")
        .filter(|graph| graph.is_object() || graph.is_array())
        && let Err(message) = validate_nodal_graph(graph, NodalGraphContext::Flow, true, nodal_catalog_entries()?)
    {
        extra.push(("nodal_graph".to_owned(), message));
    }
    let validated = attributes::validate_with(attributes, &[Field::array("nodal_graph").required()], extra)?;
    let graph = validated.get("nodal_graph").cloned().unwrap_or(Value::Null);
    resource_reference_validator::validate(&graph, user, workspace, flow).await?;
    let code = nodal_compiler::compile(&graph, "flow", &[]).await?;

    Ok(Map::from_iter([
        ("code".to_owned(), json!(code)),
        ("nodal_graph".to_owned(), graph),
    ]))
}

fn ensure_current(client_timestamp: &str, flow: &Flow) -> laravel::Result<()> {
    let Some(client) = persistence::timestamp(&json!(client_timestamp)) else {
        return Err(InvalidInput::new()
            .with("content_updated_at", "The content timestamp is invalid.")
            .into());
    };
    let server: Option<Timestamp> = flow.content_updated_at.or(flow.updated_at);
    if server != Some(client) {
        return Err(InvalidInput::new()
            .with(
                "content_updated_at",
                "This flow changed since it was read. Read the latest source and retry.",
            )
            .into());
    }

    Ok(())
}
