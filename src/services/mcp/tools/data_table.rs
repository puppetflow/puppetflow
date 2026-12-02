use laravel::auth::Authorizable;
use laravel::db;
use serde_json::{Map, Value, json};

use super::workspace::input::{self, Rule, check, check_each, check_each_key};
use super::workspace::resource::{group_filter, iso8601, object, trimmed, trimmed_or_null};
use super::{McpToolCall, McpToolContext, McpToolOutput, McpTools, arguments, invalid};
use crate::models::{DataTable, DataTableColumn};
use crate::policies::Ability;
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_view};
use crate::proprietary::policies::DataTablePolicy;
use crate::services::data_table::rows::{self, RuntimeFilter};
use crate::services::data_table::schema::{self, DataTableChanges};
use crate::support::coerce;

const FILTER_OPERATORS: [&str; 12] = [
    "eq",
    "neq",
    "gt",
    "gte",
    "lt",
    "lte",
    "like",
    "ilike",
    "isEmpty",
    "isNotEmpty",
    "isTrue",
    "isFalse",
];

/// Registers the Data Table tools.
pub async fn register(tools: &mut McpTools) -> laravel::Result<()> {
    let table_id = json!({ "type": "string", "description": "Data Table ID returned by search_data_tables." });
    let filter = json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["column", "operator"],
        "properties": {
            "column": { "type": "string", "description": "Column name, or id, created_at, or updated_at." },
            "operator": { "type": "string", "enum": FILTER_OPERATORS },
            "value": { "type": ["string", "number", "boolean", "null"] },
        },
    });

    tools.add(
        "search_data_tables",
        "Search Data Tables visible to the connected user. Returns safe metadata, groups, schemas, and capabilities without reading rows.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "query": { "type": "string", "description": "Search name, description, group, or ID." },
                "name": { "type": "string" },
                "group": { "type": ["string", "null"], "description": "Exact organizational group." },
                "visibility": { "type": "string", "enum": ["owner", "workspace", "team"] },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 },
            },
        }),
        search,
    );
    tools.add(
        "get_data_table",
        "Get safe Data Table metadata, its complete column schema, capabilities, and row count.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["data_table_id"],
            "properties": { "data_table_id": table_id },
        }),
        get,
    );
    tools.add(
        "get_data_table_rows",
        "Read Data Table rows directly without running a flow. Filters are typed and combined with AND by default. Results are capped and paginated with limit and offset.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["data_table_id"],
            "properties": {
                "data_table_id": table_id,
                "filters": { "type": "array", "maxItems": 50, "items": filter },
                "match_type": { "type": "string", "enum": ["all", "any"], "default": "all" },
                "order_by": { "type": "string", "description": "Column name. Defaults to updated_at." },
                "direction": { "type": "string", "enum": ["asc", "desc"], "default": "desc" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 1000, "default": 100 },
                "offset": { "type": "integer", "minimum": 0, "maximum": 1000000, "default": 0 },
            },
        }),
        get_rows,
    );
    tools.add(
        "update_data_table",
        "Update Data Table metadata directly without changing rows or columns. Use group to organize tables; null removes the group.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["data_table_id"],
            "anyOf": [
                { "required": ["name"] },
                { "required": ["description"] },
                { "required": ["group"] },
            ],
            "properties": {
                "data_table_id": table_id,
                "name": { "type": "string", "minLength": 1, "maxLength": 128 },
                "description": { "type": ["string", "null"], "maxLength": 500 },
                "group": { "type": ["string", "null"], "maxLength": 100 },
            },
        }),
        update,
    );

    Ok(())
}

async fn search(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    check(&arguments, "query", &[Rule::Sometimes, Rule::String, Rule::Max(255)]).await?;
    check(&arguments, "name", &[Rule::Sometimes, Rule::String, Rule::Max(128)]).await?;
    check(
        &arguments,
        "group",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(100)],
    )
    .await?;
    check(
        &arguments,
        "visibility",
        &[Rule::Sometimes, Rule::In(&["owner", "workspace", "team"])],
    )
    .await?;
    check(
        &arguments,
        "limit",
        &[Rule::Sometimes, Rule::Integer, Rule::Min(1), Rule::Max(100)],
    )
    .await?;

    let authorization = AuthorizationContext::for_workspace(&context.user, &context.workspace.id).await?;
    let mut query = DataTable::query()
        .filter(shared_view(
            &authorization,
            &SharedColumns::of("data_tables").scope("visibility"),
        ))
        .filter(group_filter(&arguments, "data_tables.group"));
    let search = trimmed(&arguments, "query");
    if !search.is_empty() {
        let pattern = format!("%{search}%");
        query = query.filter(db::raw!(
            "(data_tables.name like {pattern} or data_tables.description like {pattern} or data_tables.\"group\" like {pattern} or data_tables.id like {pattern})"
        ));
    }
    let name = trimmed(&arguments, "name");
    if !name.is_empty() {
        let pattern = format!("%{name}%");
        query = query.filter(db::raw!("data_tables.name like {pattern}"));
    }
    if let Some(visibility) = arguments.get("visibility").filter(|value| !value.is_null()) {
        query = query.filter(DataTable::visibility.eq(coerce::scalar_string(visibility).unwrap_or_default()));
    }

    let mut tables = Vec::new();
    for table in query
        .order_by(DataTable::group.asc())
        .order_by(DataTable::name.asc())
        .limit(input::int(&arguments, "limit", 20).max(0) as u64)
        .get()
        .await?
    {
        if context.user.can(DataTablePolicy::view, &table).await? {
            tables.push(Value::Object(serialize(&table, &context).await?));
        }
    }

    Ok(object(json!({ "data_tables": tables })))
}

async fn get(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let identifier = arguments::string(&call.arguments, "data_table_id", "");
    let table = table(&identifier, &call.context, Ability::View).await?;
    let counts = rows::count_rows_by_table(std::slice::from_ref(&table)).await?;

    let mut serialized = serialize(&table, &call.context).await?;
    serialized.insert(
        "row_count".to_owned(),
        json!(counts.get(&table.id).copied().unwrap_or(0)),
    );

    Ok(object(json!({ "data_table": serialized })))
}

async fn get_rows(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    check(&arguments, "data_table_id", &[Rule::Required, Rule::String]).await?;
    check(&arguments, "filters", &[Rule::Sometimes, Rule::Array, Rule::Max(50)]).await?;
    check_each(
        &arguments,
        "filters",
        &[Rule::ArrayKeys(&["column", "operator", "value"])],
    )
    .await?;
    check_each_key(
        &arguments,
        "filters",
        "column",
        &[Rule::Required, Rule::String, Rule::Max(255)],
    )
    .await?;
    check_each_key(
        &arguments,
        "filters",
        "operator",
        &[Rule::Required, Rule::In(&FILTER_OPERATORS)],
    )
    .await?;
    check(&arguments, "match_type", &[Rule::Sometimes, Rule::In(&["all", "any"])]).await?;
    check(&arguments, "order_by", &[Rule::Sometimes, Rule::String, Rule::Max(255)]).await?;
    check(&arguments, "direction", &[Rule::Sometimes, Rule::In(&["asc", "desc"])]).await?;
    check(
        &arguments,
        "limit",
        &[Rule::Sometimes, Rule::Integer, Rule::Min(1), Rule::Max(1000)],
    )
    .await?;
    check(
        &arguments,
        "offset",
        &[Rule::Sometimes, Rule::Integer, Rule::Min(0), Rule::Max(1_000_000)],
    )
    .await?;

    let identifier = arguments::string(&arguments, "data_table_id", "");
    let table = table(&identifier, &context, Ability::View).await?;
    let filters: Vec<RuntimeFilter> = arguments
        .get("filters")
        .and_then(coerce::array_values)
        .unwrap_or_default()
        .into_iter()
        .map(|filter| RuntimeFilter {
            key_name: text(coerce::array_get(filter, "column")),
            condition: text(coerce::array_get(filter, "operator")),
            key_value: coerce::array_get(filter, "value").cloned().unwrap_or(Value::Null),
        })
        .collect();
    let limit = input::int(&arguments, "limit", 100);
    let offset = input::int(&arguments, "offset", 0);
    let match_type = match arguments.get("match_type").and_then(Value::as_str) {
        Some("any") => "anyCondition",
        _ => "allConditions",
    };
    let order_by = arguments
        .get("order_by")
        .map_or_else(|| "updated_at".to_owned(), |value| text(Some(value)));
    let direction = arguments
        .get("direction")
        .map_or_else(|| "desc".to_owned(), |value| text(Some(value)));

    let mut rows = rows::runtime_rows(
        &table,
        &filters,
        match_type,
        Some(limit + 1),
        Some(&order_by),
        &direction,
        offset,
    )
    .await?;
    let has_more = rows.len() as i64 > limit;
    if has_more {
        rows.pop();
    }

    Ok(object(json!({
        "data_table_id": table.id,
        "rows": rows,
        "limit": limit,
        "offset": offset,
        "has_more": has_more,
    })))
}

async fn update(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    check(&arguments, "data_table_id", &[Rule::Required, Rule::String]).await?;
    check(&arguments, "name", &[Rule::Sometimes, Rule::String, Rule::Max(128)]).await?;
    check(
        &arguments,
        "description",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(500)],
    )
    .await?;
    check(
        &arguments,
        "group",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(100)],
    )
    .await?;

    let identifier = arguments::string(&arguments, "data_table_id", "");
    let table = table(&identifier, &context, Ability::Update).await?;
    let (name, description, group) = (
        arguments.get("name"),
        arguments.get("description"),
        arguments.get("group"),
    );
    if name.is_none() && description.is_none() && group.is_none() {
        return Err(invalid("data_table", "Provide at least one Data Table change."));
    }
    let name = name.map(|name| coerce::trim(name.as_str().unwrap_or_default()).to_owned());
    if name.as_deref() == Some("") {
        return Err(invalid("name", "The Data Table name is required."));
    }

    let changes = DataTableChanges {
        name,
        description: description.map(trimmed_or_null),
        group: group.map(trimmed_or_null),
        ..DataTableChanges::default()
    };
    let table = schema::update_data_table(&table, changes).await?;

    Ok(object(json!({ "data_table": serialize(&table, &context).await? })))
}

/// The Data Table of the workspace when the user holds `ability` on it.
async fn table(identifier: &str, context: &McpToolContext, ability: Ability) -> laravel::Result<DataTable> {
    let table = DataTable::query()
        .filter(DataTable::workspace_id.eq(&context.workspace.id))
        .filter(DataTable::id.eq(identifier))
        .first()
        .await?;
    let allowed = match &table {
        Some(table) if ability == Ability::Update => context.user.can(DataTablePolicy::update, table).await?,
        Some(table) => context.user.can(DataTablePolicy::view, table).await?,
        None => false,
    };
    match table {
        Some(table) if allowed => Ok(table),
        _ => Err(invalid("data_table_id", "Data Table not found or not accessible.")),
    }
}

async fn serialize(table: &DataTable, context: &McpToolContext) -> laravel::Result<Map<String, Value>> {
    let columns: Vec<Value> = DataTableColumn::query()
        .filter(DataTableColumn::data_table_id.eq(&table.id))
        .order_by(DataTableColumn::position.asc())
        .get()
        .await?
        .iter()
        .map(|column| {
            json!({
                "id": column.id,
                "name": column.name,
                "type": column.kind.value(),
                "position": column.position,
            })
        })
        .collect();
    let user = &context.user;

    Ok(object(json!({
        "id": table.id,
        "name": table.name,
        "description": table.description,
        "group": table.group,
        "visibility": table.visibility,
        "owner_id": table.user_id,
        "team_id": table.team_id,
        "schema": columns,
        "capabilities": {
            "read_rows": user.can(DataTablePolicy::view, table).await?,
            "update_metadata": user.can(DataTablePolicy::update, table).await?,
        },
    })))
}

/// A validated scalar argument as text.
fn text(value: Option<&Value>) -> String {
    value.and_then(coerce::scalar_string).unwrap_or_default()
}
