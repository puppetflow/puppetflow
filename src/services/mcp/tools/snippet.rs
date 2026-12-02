use laravel::auth::Authorizable;
use laravel::db;
use serde_json::{Map, Value, json};

use super::flow::{ensure_current, iso8601, member_teams, object, required_identifiers, trimmed};
use super::{McpToolCall, McpToolOutput, McpTools, arguments, invalid, nodal_schema, resolver};
use crate::models::{Snippet, SnippetVersion};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_view};
use crate::proprietary::policies::SnippetPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::flow::serialization::date;
use crate::services::snippet::{self, versions};
use crate::support::coerce;

const NODAL_WRITER_DESCRIPTION: &str = r#"Create or update a reusable Puppetflow visual snippet from a nodal function graph. This is the preferred writer for snippet creation. Use write_code_snippet only when the user explicitly requests JavaScript or code mode. Omit snippet_id to create and provide label. To update, first call get_snippet_source, then provide snippet_id and its exact content_updated_at. Writes modify the draft only unless publish is true.

Query get_nodal_catalog with mode "nodal" for each needed capability before constructing the graph; browse its paginated compact index only when discovery is needed. Each node produces cumulative state: object results are merged into `$run`, while scalar and array results are available as `$run.$result`. Use `$nodes.last` for the latest state and `$('Node label')` for a specific node's state. Call list_flow_resources when the snippet needs an accessible workspace resource or another published snippet. Provide args as a comma-separated list of unique JavaScript identifiers available through `$run.$input`. The graph must contain the canonical FUNCTION entry node with id "__system_function", name "FUNCTION", and system "function". Build the executable sequence from that node. Puppetflow validates the function graph and compiles its JavaScript body server-side with the declared arguments. Do not provide generated code or invent resource IDs. Library snippets are locked and must be duplicated outside MCP before editing."#;

const CODE_WRITER_DESCRIPTION: &str = r#"Create or update a reusable Puppetflow JavaScript snippet body. Prefer write_nodal_snippet for general snippet requests. Use this tool only when the user explicitly requests JavaScript, code, or code mode. Omit snippet_id to create and provide label. To update, first call get_snippet_source, then provide snippet_id and its exact content_updated_at. Writes modify the draft only unless publish is true.

Query get_nodal_catalog with mode "code" for each needed capability to retrieve exact runtime helper signatures and return values; browse its paginated compact index only when discovery is needed. Call list_flow_resources when the snippet needs an accessible workspace resource or another published snippet. Provide args as a comma-separated list of unique JavaScript identifiers. Provide only the body of the async snippet function, not a function declaration or wrapper. The body may use Puppetflow runtime globals, await asynchronous work, and return a value. Do not embed credentials or invent resource IDs. Library snippets are locked and must be duplicated outside MCP before editing."#;

/// Registers the snippet tools. They are only listed while snippets are enabled.
pub async fn register(tools: &mut McpTools) -> laravel::Result<()> {
    if !feature_flags::enabled("snippets_enabled").await? {
        tools.add_unlisted("search_snippets", search);
        tools.add_unlisted("get_snippet_source", source);
        tools.add_unlisted("get_snippet_creation_options", creation_options);
        tools.add_unlisted("write_nodal_snippet", |call| write_snippet(call, "nodal"));
        tools.add_unlisted("write_code_snippet", |call| write_snippet(call, "code"));
        tools.add_unlisted("publish_snippet", |call| set_publication(call, true));
        tools.add_unlisted("unpublish_snippet", |call| set_publication(call, false));

        return Ok(());
    }

    let identifier = json!({ "type": "string", "description": "Snippet ID." });
    let timestamp = json!({ "type": "string", "description": "Exact timestamp returned by get_snippet_source." });

    tools.add(
        "search_snippets",
        "Search snippets visible to the connected user in this workspace. Nodal snippets are the preferred source for reusable visual automation.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "query": { "type": "string" },
                "label": { "type": "string" },
                "group": { "type": "string" },
                "snippet_type": { "type": "string", "enum": ["code", "nodal"] },
                "type": { "type": "string", "enum": ["code", "nodal"] },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 },
            },
        }),
        search,
    );
    tools.add(
        "get_snippet_source",
        "Get an editable snippet draft, including its function arguments, JavaScript body, complete nodal graph, and exact concurrency timestamp.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["snippet_id"],
            "properties": { "snippet_id": identifier },
        }),
        source,
    );
    tools.add(
        "get_snippet_creation_options",
        "List allowed snippet visibility scopes and teams.",
        json!({ "type": "object", "additionalProperties": false, "properties": {} }),
        creation_options,
    );

    let mut nodal_properties = writer_properties();
    nodal_properties.insert("nodal_graph".to_owned(), nodal_schema::make("function"));
    tools.add(
        "write_nodal_snippet",
        NODAL_WRITER_DESCRIPTION,
        writer_schema("nodal_graph", nodal_properties),
        |call| write_snippet(call, "nodal"),
    );

    let mut code_properties = writer_properties();
    code_properties.insert(
        "code".to_owned(),
        json!({ "type": "string", "description": "JavaScript body of the async snippet function." }),
    );
    tools.add(
        "write_code_snippet",
        CODE_WRITER_DESCRIPTION,
        writer_schema("code", code_properties),
        |call| write_snippet(call, "code"),
    );

    tools.add(
        "publish_snippet",
        "Publish the current editable snippet draft as a new version. Call get_snippet_source first and provide its exact content_updated_at value.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["snippet_id", "content_updated_at"],
            "properties": { "snippet_id": identifier, "content_updated_at": timestamp },
        }),
        |call| set_publication(call, true),
    );
    tools.add(
        "unpublish_snippet",
        "Unpublish a snippet without deleting its version history or editable draft. Call get_snippet_source first and provide its exact content_updated_at value.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["snippet_id", "content_updated_at"],
            "properties": { "snippet_id": identifier, "content_updated_at": timestamp },
        }),
        |call| set_publication(call, false),
    );

    Ok(())
}

fn writer_schema(content: &str, properties: Map<String, Value>) -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": [content],
        "oneOf": [
            { "required": ["label"], "not": { "required": ["snippet_id"] } },
            { "required": ["snippet_id", "content_updated_at"] },
        ],
        "properties": properties,
    })
}

fn writer_properties() -> Map<String, Value> {
    object(json!({
        "snippet_id": { "type": "string", "description": "Existing snippet ID for an update. Omit to create." },
        "content_updated_at": { "type": "string", "description": "Exact timestamp returned by get_snippet_source. Required for updates." },
        "label": { "type": "string", "maxLength": 255, "description": "Required when creating; optional rename when updating." },
        "description": { "type": ["string", "null"], "maxLength": 1000 },
        "group": { "type": ["string", "null"], "maxLength": 255 },
        "args": { "type": ["string", "null"], "maxLength": 500, "description": "Comma-separated unique JavaScript argument identifiers." },
        "scope": { "type": "string", "enum": ["owner", "workspace", "team"], "description": "Creation default: owner. Omit during update to preserve the current scope." },
        "team_id": { "type": ["string", "null"], "pattern": "^team_[A-Za-z0-9]{12}$" },
        "is_active": { "type": "boolean", "description": "Creation default: true." },
        "publish": { "type": "boolean", "description": "True publishes the written draft. Omit or use false to leave publication unchanged during updates and create an unpublished draft during creation. Requires the publish_snippet tool to be enabled." },
    }))
}

async fn search(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    feature_flags::abort_if_disabled("snippets_enabled").await?;
    let McpToolCall { arguments, context, .. } = call;
    let limit = arguments::integer(&arguments, "limit", 20).clamp(1, 100);
    let authorization = AuthorizationContext::for_workspace(&context.user, &context.workspace.id).await?;
    let mut query = Snippet::query()
        .filter(Snippet::stale.eq(false))
        .with(Snippet::published_version)
        .filter(shared_view(&authorization, &SharedColumns::of("snippets")));

    let text = trimmed(&arguments, "query");
    if !text.is_empty() {
        let pattern = format!("%{text}%");
        query = query.filter(db::raw!(
            "(snippets.label like {pattern} or snippets.description like {pattern} or snippets.\"group\" like {pattern} or snippets.id like {pattern})"
        ));
    }
    let label = trimmed(&arguments, "label");
    if !label.is_empty() {
        let pattern = format!("%{label}%");
        query = query.filter(db::raw!("snippets.label like {pattern}"));
    }
    let group = trimmed(&arguments, "group");
    if !group.is_empty() {
        let pattern = format!("%{group}%");
        query = query.filter(db::raw!("snippets.\"group\" like {pattern}"));
    }
    let fallback_type = arguments::string(&arguments, "type", "");
    let snippet_type = coerce::trim(&arguments::string(&arguments, "snippet_type", &fallback_type)).to_owned();
    if !snippet_type.is_empty() {
        query = query.filter(Snippet::snippet_type.eq(&snippet_type));
    }

    let snippets: Vec<Value> = query
        .order_by(Snippet::label.asc())
        .limit(limit as u64)
        .get()
        .await?
        .iter()
        .map(|snippet| {
            let published: Option<&SnippetVersion> = snippet.published_version.try_loaded().and_then(Option::as_ref);
            let args = match published {
                Some(published) => published.args.clone(),
                None => snippet.args.clone(),
            };

            json!({
                "id": snippet.id,
                "label": snippet.label,
                "description": snippet.description,
                "group": snippet.group,
                "args": args.unwrap_or_default(),
                "snippet_type": snippet.snippet_type,
                "scope": snippet.scope,
                "team_id": snippet.team_id,
                "owner_id": snippet.user_id,
                "is_active": snippet.is_active,
                "published_version": published.map(|published| published.version),
                "content_updated_at": date(snippet.content_updated_at.as_ref()),
                "updated_at": iso8601(snippet.updated_at.as_ref()),
            })
        })
        .collect();

    Ok(object(json!({ "snippets": snippets })))
}

async fn source(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    feature_flags::abort_if_disabled("snippets_enabled").await?;
    let McpToolCall { arguments, context, .. } = call;
    let snippet_id = trimmed(&arguments, "snippet_id");
    if snippet_id.is_empty() {
        return Err(invalid("snippet_id", "Snippet ID is required."));
    }

    let snippet = Snippet::query()
        .filter(Snippet::workspace_id.eq(&context.workspace.id))
        .filter(Snippet::stale.eq(false))
        .filter(Snippet::id.eq(&snippet_id))
        .first()
        .await?;
    let snippet = match snippet {
        Some(snippet) if context.user.can(SnippetPolicy::update, &snippet).await? => snippet,
        _ => return Err(invalid("snippet_id", "Snippet not found or not editable.")),
    };

    Ok(object(json!({
        "snippet": {
            "id": snippet.id,
            "label": snippet.label,
            "description": snippet.description,
            "group": snippet.group,
            "args": snippet.args.clone().unwrap_or_default(),
            "snippet_type": snippet.snippet_type,
            "code": snippet.code,
            "nodal_graph": snippet.nodal_graph,
            "scope": snippet.scope,
            "team_id": snippet.team_id,
            "is_active": snippet.is_active,
            "library_locked": snippet::is_library_locked(&snippet),
            "published_version": published_version_number(snippet.published_version_id).await?,
            "content_updated_at": date(snippet.content_updated_at.as_ref()),
        },
    })))
}

async fn creation_options(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    feature_flags::abort_if_disabled("snippets_enabled").await?;

    Ok(object(json!({
        "visibility_scopes": feature_flags::allowed_scopes("owner").await?,
        "teams": member_teams(&call.context).await?,
        "defaults": {
            "scope": "owner",
            "is_active": true,
            "published_version": null,
            "snippet_type": "nodal",
        },
    })))
}

async fn write_snippet(call: McpToolCall, snippet_type: &'static str) -> laravel::Result<McpToolOutput> {
    feature_flags::abort_if_disabled("snippets_enabled").await?;
    let McpToolCall { arguments, context, .. } = call;
    let mut attributes = arguments.clone();
    for key in ["snippet_type", "type", "team_id"] {
        attributes.shift_remove(key);
    }
    attributes.shift_remove(if snippet_type == "nodal" { "code" } else { "nodal_graph" });

    let team_id = trimmed(&arguments, "team_id");
    if !team_id.is_empty() {
        attributes.insert("team_id".to_owned(), json!(resolver::team(&team_id, &context).await?));
    } else if arguments.get("team_id") == Some(&Value::Null) {
        attributes.insert("team_id".to_owned(), Value::Null);
    }

    let written = snippet::write(&attributes, snippet_type, &context.user, &context.workspace).await?;
    let snippet = written.snippet;

    Ok(object(json!({
        "snippet": {
            "operation": written.operation.as_str(),
            "id": snippet.id,
            "label": snippet.label,
            "snippet_type": snippet.snippet_type,
            "scope": snippet.scope,
            "team_id": snippet.team_id,
            "is_active": snippet.is_active,
            "published_version": published_version_number(snippet.published_version_id).await?,
            "content_updated_at": date(snippet.content_updated_at.as_ref()),
            "url": format!("{}?s={}", laravel::url::to("/snippets"), urlencoding::encode(&snippet.id)),
        },
    })))
}

async fn set_publication(call: McpToolCall, publish: bool) -> laravel::Result<McpToolOutput> {
    feature_flags::abort_if_disabled("snippets_enabled").await?;
    let McpToolCall { arguments, context, .. } = call;
    let snippet_id = trimmed(&arguments, "snippet_id");
    let client_timestamp = trimmed(&arguments, "content_updated_at");
    required_identifiers(&snippet_id, &client_timestamp, "snippet_id", "Snippet ID is required.")?;

    let snippet = db::transaction_with_attempts(3, async |_| {
        let snippet = Snippet::query()
            .filter(Snippet::workspace_id.eq(&context.workspace.id))
            .filter(Snippet::stale.eq(false))
            .filter(Snippet::id.eq(&snippet_id))
            .lock_for_update()
            .first()
            .await?;
        let mut snippet = match snippet {
            Some(snippet) if context.user.can(SnippetPolicy::update, &snippet).await? => snippet,
            _ => return Err(invalid("snippet_id", "Snippet not found or not editable.")),
        };
        if snippet::is_library_locked(&snippet) {
            return Err(invalid(
                "snippet_id",
                "Library snippets cannot be published. Duplicate the snippet first.",
            ));
        }
        ensure_current(
            &client_timestamp,
            snippet.content_updated_at.or(snippet.updated_at),
            "This snippet changed since it was read. Read the latest source and retry.",
        )?;

        if publish {
            versions::publish(&mut snippet, Some(&context.user.id)).await?;
        } else {
            snippet.update().published_version_id(None::<i64>).await?;
        }

        Ok(snippet)
    })
    .await?;

    Ok(object(json!({
        "snippet": {
            "id": snippet.id,
            "label": snippet.label,
            "is_published": snippet.published_version_id.is_some(),
            "published_version": published_version_number(snippet.published_version_id).await?,
            "content_updated_at": date(snippet.content_updated_at.as_ref()),
        },
    })))
}

async fn published_version_number(published_version_id: Option<i64>) -> laravel::Result<Option<i32>> {
    let Some(id) = published_version_id else {
        return Ok(None);
    };

    Ok(SnippetVersion::find(id).await?.map(|version| version.version))
}
