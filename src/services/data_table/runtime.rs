use std::collections::HashMap;

use laravel::db;
use laravel::prelude::*;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::enums::DataTableColumnType;
use crate::models::{DataTable, DataTableColumn, Flow, FlowRun, User};
use crate::policies::Ability;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_view};
use crate::proprietary::authorization::{AuthorizationContext, assignment};
use crate::proprietary::policies::DataTablePolicy;
use crate::proprietary::services::feature_flags;
use crate::services::data_table::rows::{self, RuntimeFilter};
use crate::services::data_table::schema::{self, DataTableChanges, NewDataTable};
use crate::services::data_table::validator::{invalid, is_integer_key};

pub const READ_OPERATIONS: [&str; 4] = ["getRows", "rowExists", "rowDoesNotExist", "list"];
pub const WRITE_OPERATIONS: [&str; 4] = ["insertRow", "updateRows", "upsertRows", "deleteRows"];
pub const SCHEMA_OPERATIONS: [&str; 3] = ["create", "delete", "update"];

type Payload = Map<String, Value>;

#[derive(Clone, Debug, Serialize)]
pub struct RuntimeTable {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub group: Option<String>,
    pub visibility: String,
    #[serde(rename = "ownerId")]
    pub owner_id: String,
    #[serde(rename = "teamId")]
    pub team_id: Option<String>,
    pub columns: Vec<RuntimeColumn>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RuntimeColumn {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: DataTableColumnType,
    pub position: i32,
}

pub async fn read(run: &FlowRun, payload: &Payload) -> laravel::Result<Value> {
    let operation = operation(payload, &READ_OPERATIONS)?;
    let (actor, workspace_id) = actor_context(run).await?;
    if operation == "list" {
        return Ok(serde_json::to_value(list(&actor, &workspace_id, payload).await?)?);
    }
    let table = table(&actor, &workspace_id, payload, Ability::View).await?;

    let result = match operation.as_str() {
        "getRows" => {
            let limit = if payload.get("returnAll") == Some(&Value::Bool(true)) {
                None
            } else {
                Some(limit(payload)?)
            };
            let rows = rows::runtime_rows(
                &table,
                &filters(payload)?,
                &match_type(payload)?,
                limit,
                optional_string(payload, "orderBy").as_deref(),
                &direction(payload)?,
                0,
            )
            .await?;
            Value::Array(rows)
        }
        "rowExists" => Value::Bool(rows::runtime_exists(&table, &filters(payload)?, &match_type(payload)?).await?),
        _ => Value::Bool(!rows::runtime_exists(&table, &filters(payload)?, &match_type(payload)?).await?),
    };

    Ok(result)
}

pub async fn write(run: &FlowRun, payload: &Payload) -> laravel::Result<Value> {
    let operation = operation(payload, &WRITE_OPERATIONS)?;
    let (actor, workspace_id) = actor_context(run).await?;
    let table = table(&actor, &workspace_id, payload, Ability::Update).await?;
    let values = if operation == "deleteRows" {
        Value::Object(Map::new())
    } else {
        Value::Object(values_by_column_id(&table, values(payload)?).await?)
    };
    let dry_run = payload.get("dryRun") == Some(&Value::Bool(true));

    let result = match operation.as_str() {
        "insertRow" => rows::runtime_insert(&table, &values, false).await?,
        "updateRows" => Value::Array(
            rows::runtime_update(
                &table,
                &filters(payload)?,
                &match_type(payload)?,
                &values,
                dry_run,
                payload.get("updateAll") == Some(&Value::Bool(true)),
                false,
            )
            .await?,
        ),
        "upsertRows" => Value::Array(
            rows::runtime_upsert(
                &table,
                &filters(payload)?,
                &match_type(payload)?,
                &values,
                dry_run,
                false,
            )
            .await?,
        ),
        _ => Value::Array(rows::runtime_delete(&table, &filters(payload)?, &match_type(payload)?, dry_run).await?),
    };

    Ok(result)
}

pub async fn schema(run: &FlowRun, payload: &Payload) -> laravel::Result<Value> {
    let operation = operation(payload, &SCHEMA_OPERATIONS)?;
    let (actor, workspace_id) = actor_context(run).await?;

    let result = match operation.as_str() {
        "create" => serde_json::to_value(create(&actor, &workspace_id, payload).await?)?,
        "delete" => {
            let table = table(&actor, &workspace_id, payload, Ability::Delete).await?;
            let id = table.id.clone();
            schema::delete_data_table(&table).await?;
            serde_json::json!({ "deleted": true, "tableId": id })
        }
        _ => {
            let table = table(&actor, &workspace_id, payload, Ability::Update).await?;
            serde_json::to_value(update(&actor, &table, payload).await?)?
        }
    };

    Ok(result)
}

pub async fn serialize_table(table: &DataTable) -> laravel::Result<RuntimeTable> {
    let columns = crate::services::data_table::columns_of(table).await?;

    Ok(runtime_table(table, &columns))
}

fn runtime_table(table: &DataTable, columns: &[DataTableColumn]) -> RuntimeTable {
    RuntimeTable {
        id: table.id.clone(),
        name: table.name.clone(),
        description: table.description.clone(),
        group: table.group.clone(),
        visibility: table.visibility.clone(),
        owner_id: table.user_id.clone(),
        team_id: table.team_id.clone(),
        columns: columns
            .iter()
            .map(|column| RuntimeColumn {
                id: column.id.clone(),
                name: column.name.clone(),
                kind: column.kind,
                position: column.position,
            })
            .collect(),
    }
}

async fn actor_context(run: &FlowRun) -> laravel::Result<(User, String)> {
    let flow = Flow::query().filter(Flow::id.eq(&run.flow_id)).first_or_fail().await?;
    let actor = match &run.triggered_by {
        Some(user_id) => User::query().filter(User::id.eq(user_id)).first().await?,
        None => None,
    };
    let Some(actor) = actor else {
        return Err(laravel::abort_with(
            403,
            "The Data Table operation has no authorized actor.",
        ));
    };

    Ok((actor, flow.workspace_id))
}

async fn table(actor: &User, workspace_id: &str, payload: &Payload, ability: Ability) -> laravel::Result<DataTable> {
    let id = required_string(payload, "tableId")?;
    let table = DataTable::query()
        .filter(DataTable::workspace_id.eq(workspace_id))
        .filter(DataTable::id.eq(&id))
        .first_or_fail()
        .await?;
    match ability {
        Ability::View => actor.authorize(DataTablePolicy::view, &table).await?,
        Ability::Delete => actor.authorize(DataTablePolicy::delete, &table).await?,
        _ => actor.authorize(DataTablePolicy::update, &table).await?,
    }

    Ok(table)
}

async fn list(actor: &User, workspace_id: &str, payload: &Payload) -> laravel::Result<Vec<RuntimeTable>> {
    let context = AuthorizationContext::for_workspace(actor, workspace_id).await?;
    let mut query = DataTable::query().filter(shared_view(
        &context,
        &SharedColumns::of("data_tables").scope("visibility"),
    ));
    for (key, column) in [
        ("visibility", "visibility"),
        ("ownerId", "user_id"),
        ("teamId", "team_id"),
        ("group", "group"),
    ] {
        if let Some(value) = optional_string(payload, key) {
            query = query.filter(db::col(format!("data_tables.{column}")).eq(value));
        }
    }
    let tables = query.order_by(DataTable::name.asc()).get().await?;

    let ids: Vec<&str> = tables.iter().map(|table| table.id.as_str()).collect();
    let mut columns: HashMap<String, Vec<DataTableColumn>> = HashMap::new();
    if !ids.is_empty() {
        for column in DataTableColumn::query()
            .filter(DataTableColumn::data_table_id.is_in(ids))
            .order_by(DataTableColumn::position.asc())
            .get()
            .await?
        {
            columns.entry(column.data_table_id.clone()).or_default().push(column);
        }
    }

    Ok(tables
        .iter()
        .map(|table| runtime_table(table, columns.get(&table.id).map(Vec::as_slice).unwrap_or_default()))
        .collect())
}

async fn create(actor: &User, workspace_id: &str, payload: &Payload) -> laravel::Result<RuntimeTable> {
    actor.authorize(DataTablePolicy::create, ()).await?;
    let columns = columns(payload)?;
    let visibility = visibility_value(payload, "visibility", Some("owner")).await?;
    let owner_id = optional_string(payload, "ownerId").unwrap_or_else(|| actor.id.clone());
    let team_id = if visibility == "team" {
        optional_string(payload, "teamId")
    } else {
        None
    };
    assignment::validate(workspace_id, &owner_id, &visibility, team_id.as_deref(), None, None).await?;

    db::transaction_with_attempts(3, async |_| {
        let table = schema::create_data_table(NewDataTable {
            workspace_id: workspace_id.to_owned(),
            user_id: owner_id.clone(),
            team_id: team_id.clone(),
            name: required_string(payload, "name")?,
            description: nullable_string(payload, "description")?,
            group: group(payload)?,
            visibility: visibility.clone(),
        })
        .await?;
        for (position, (name, kind)) in columns.iter().enumerate() {
            schema::add_column(&table, name, *kind, Some(position as i64)).await?;
        }

        serialize_table(&table).await
    })
    .await
}

async fn update(actor: &User, table: &DataTable, payload: &Payload) -> laravel::Result<RuntimeTable> {
    let empty = Map::new();
    let changes = match payload.get("changes") {
        Some(Value::Object(changes)) => changes,
        Some(Value::Array(items)) if items.is_empty() => &empty,
        _ => return Err(invalid("changes", "Data Table changes must be an object.")),
    };
    let allowed = ["name", "description", "group", "visibility", "ownerId", "teamId"];
    if changes.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(invalid("changes", "Data Table changes contain unsupported fields."));
    }
    if changes.is_empty() {
        return Err(invalid("changes", "Provide at least one Data Table change."));
    }

    let visibility = if changes.contains_key("visibility") {
        visibility_value(changes, "visibility", None).await?
    } else {
        table.visibility.clone()
    };
    let owner_id = if changes.contains_key("ownerId") {
        required_string(changes, "ownerId")?
    } else {
        table.user_id.clone()
    };
    let team_id = if visibility != "team" {
        None
    } else if changes.contains_key("teamId") {
        nullable_string(changes, "teamId")?
    } else {
        table.team_id.clone()
    };
    if owner_id != table.user_id {
        actor.authorize(DataTablePolicy::transfer_ownership, table).await?;
    }
    if visibility != table.visibility || team_id != table.team_id {
        actor.authorize(DataTablePolicy::manage_scope, table).await?;
    }
    assignment::validate(
        &table.workspace_id,
        &owner_id,
        &visibility,
        team_id.as_deref(),
        None,
        None,
    )
    .await?;

    let mut attributes = DataTableChanges {
        user_id: Some(owner_id),
        team_id: Some(team_id),
        visibility: Some(visibility),
        ..DataTableChanges::default()
    };
    if changes.contains_key("name") {
        attributes.name = Some(required_string(changes, "name")?);
    }
    if changes.contains_key("description") {
        attributes.description = Some(nullable_string(changes, "description")?);
    }
    if changes.contains_key("group") {
        attributes.group = Some(group(changes)?);
    }

    let updated = schema::update_data_table(table, attributes).await?;

    serialize_table(&updated).await
}

fn columns(payload: &Payload) -> laravel::Result<Vec<(String, DataTableColumnType)>> {
    let definitions = match payload.get("columns") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(definitions)) => definitions,
        Some(Value::Object(definitions)) if definitions.is_empty() => return Ok(Vec::new()),
        Some(_) => return Err(invalid("columns", "Data Table columns must be a list.")),
    };

    definitions
        .iter()
        .map(|definition| {
            let name = definition.get("name").and_then(Value::as_str);
            let kind = definition
                .get("type")
                .and_then(Value::as_str)
                .and_then(DataTableColumnType::try_from_value);
            match (name, kind) {
                (Some(name), Some(kind)) if definition.is_object() => Ok((name.trim().to_owned(), kind)),
                _ => Err(invalid(
                    "columns",
                    "Each Data Table column requires a valid name and type.",
                )),
            }
        })
        .collect()
}

async fn values_by_column_id(table: &DataTable, values: &Map<String, Value>) -> laravel::Result<Map<String, Value>> {
    let columns = crate::services::data_table::columns_of(table).await?;
    let mut mapped = Map::new();
    for (name, value) in values {
        let column = columns
            .iter()
            .rev()
            .find(|column| column.name.to_lowercase() == name.to_lowercase());
        let Some(column) = column else {
            return Err(invalid(
                format!("values.{name}"),
                format!("The {name} Data Table column does not exist."),
            ));
        };
        mapped.insert(column.id.clone(), value.clone());
    }

    Ok(mapped)
}

fn filters(payload: &Payload) -> laravel::Result<Vec<RuntimeFilter>> {
    let filters = match payload.get("filters") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(filters)) => filters,
        Some(Value::Object(filters)) if filters.is_empty() => return Ok(Vec::new()),
        Some(_) => return Err(invalid("filters", "Data Table filters must be a list.")),
    };

    filters
        .iter()
        .map(|filter| {
            let key_name = filter.get("keyName").and_then(Value::as_str);
            let condition = filter.get("condition").and_then(Value::as_str);
            match (key_name, condition) {
                (Some(key_name), Some(condition)) => Ok(RuntimeFilter {
                    key_name: key_name.to_owned(),
                    condition: condition.to_owned(),
                    key_value: filter.get("keyValue").cloned().unwrap_or(Value::Null),
                }),
                _ => Err(invalid(
                    "filters",
                    "Each Data Table filter requires a column and condition.",
                )),
            }
        })
        .collect()
}

fn values(payload: &Payload) -> laravel::Result<&Map<String, Value>> {
    static EMPTY: std::sync::LazyLock<Map<String, Value>> = std::sync::LazyLock::new(Map::new);

    match payload.get("values") {
        Some(Value::Object(values)) if !values.keys().any(|key| is_integer_key(key)) => Ok(values),
        Some(Value::Array(items)) if items.is_empty() => Ok(&EMPTY),
        _ => Err(invalid("values", "Data Table row values must be an object.")),
    }
}

fn operation(payload: &Payload, allowed: &[&str]) -> laravel::Result<String> {
    let operation = required_string(payload, "operation")?;
    if !allowed.contains(&operation.as_str()) {
        return Err(invalid(
            "operation",
            "The Data Table operation is invalid for this endpoint.",
        ));
    }

    Ok(operation)
}

fn match_type(payload: &Payload) -> laravel::Result<String> {
    let match_type = optional_string(payload, "matchType").unwrap_or_else(|| "allConditions".to_owned());
    if !["allConditions", "anyCondition"].contains(&match_type.as_str()) {
        return Err(invalid(
            "matchType",
            "The Data Table match type must be allConditions or anyCondition.",
        ));
    }

    Ok(match_type)
}

fn limit(payload: &Payload) -> laravel::Result<i64> {
    let limit = match payload.get("limit") {
        None | Some(Value::Null) => Some(50),
        Some(value) => value.as_i64(),
    };

    match limit {
        Some(limit) if (1..=10_000).contains(&limit) => Ok(limit),
        _ => Err(invalid(
            "limit",
            "The Data Table row limit must be between 1 and 10000.",
        )),
    }
}

fn direction(payload: &Payload) -> laravel::Result<String> {
    let direction = optional_string(payload, "direction")
        .unwrap_or_else(|| "desc".to_owned())
        .to_lowercase();
    if direction != "asc" && direction != "desc" {
        return Err(invalid(
            "direction",
            "The Data Table sort direction must be asc or desc.",
        ));
    }

    Ok(direction)
}

async fn visibility_value(payload: &Payload, key: &str, default: Option<&str>) -> laravel::Result<String> {
    let visibility = optional_string(payload, key).or_else(|| default.map(str::to_owned));
    let allowed = feature_flags::allowed_scopes("owner").await?;

    match visibility {
        Some(visibility) if allowed.contains(&visibility) => Ok(visibility),
        _ => Err(invalid(key, "The selected Data Table visibility is not available.")),
    }
}

fn required_string(payload: &Payload, key: &str) -> laravel::Result<String> {
    optional_string(payload, key).ok_or_else(|| invalid(key, format!("The {key} field is required.")))
}

fn optional_string(payload: &Payload, key: &str) -> Option<String> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn nullable_string(payload: &Payload, key: &str) -> laravel::Result<Option<String>> {
    match payload.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.trim().to_owned())),
        Some(_) => Err(invalid(key, format!("The {key} field must be a string or null."))),
    }
}

fn group(payload: &Payload) -> laravel::Result<Option<String>> {
    let Some(group) = nullable_string(payload, "group")?.filter(|group| !group.is_empty()) else {
        return Ok(None);
    };
    if group.chars().count() > 100 {
        return Err(invalid("group", "The Data Table group must not exceed 100 characters."));
    }

    Ok(Some(group))
}
