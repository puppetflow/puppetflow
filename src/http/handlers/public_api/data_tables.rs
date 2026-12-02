use std::collections::HashMap;

use laravel::auth::Authenticated;
use laravel::http::StatusCode;
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use super::input::{self, Rule};
use super::{api_data_table, api_workspace, iso8601, json_status, team_names, user_names};
use crate::models::{DataTable, DataTableColumn, User};
use crate::policies::Ability;
use crate::proprietary::authorization::visibility::{self, SharedColumns};
use crate::proprietary::authorization::{AuthorizationContext, assignment};
use crate::proprietary::policies::DataTablePolicy;
use crate::proprietary::services::feature_flags;
use crate::services::data_table::columns_of;
use crate::services::data_table::rows;
use crate::services::data_table::schema::{self, DataTableChanges, NewDataTable};
use crate::services::explorer::ownership;
use crate::support::like::like;

#[derive(serde::Deserialize)]
pub struct WorkspaceParams {
    workspace: String,
}

#[derive(serde::Deserialize)]
pub struct DataTableParams {
    data_table: String,
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<WorkspaceParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let workspace = api_workspace(&params.workspace, &user).await?;
    let input = input::all(&request);
    input::validate(
        &input,
        vec![
            ("search", vec![Rule::Sometimes, Rule::String, Rule::Max(128)]),
            (
                "group",
                vec![Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(100)],
            ),
            (
                "visibility",
                vec![
                    Rule::Sometimes,
                    Rule::one_of(feature_flags::allowed_scopes("owner").await?),
                ],
            ),
            (
                "per_page",
                vec![Rule::Sometimes, Rule::Integer, Rule::Min(1), Rule::Max(100)],
            ),
        ],
    )
    .await?;

    let context = AuthorizationContext::for_workspace(&user, &workspace.id).await?;
    let mut query = DataTable::query().filter(visibility::shared_view(
        &context,
        &SharedColumns::of("data_tables").scope("visibility"),
    ));
    if let Some(search) = input::string(&input, "search") {
        let pattern = format!("%{search}%");
        query = query.filter(
            like(DataTable::name, &pattern)?
                | like(DataTable::description, &pattern)?
                | like(DataTable::group, &pattern)?,
        );
    }
    if input.contains_key("group") {
        query = match input::string(&input, "group") {
            Some(group) => query.filter(DataTable::group.eq(group)),
            None => query.filter(DataTable::group.is_null()),
        };
    }
    if let Some(visibility) = input::string(&input, "visibility") {
        query = query.filter(DataTable::visibility.eq(visibility));
    }
    let per_page = input::int(&input, "per_page").unwrap_or(50).clamp(1, 100) as u64;

    let page = query
        .order_by(DataTable::name.asc())
        .order_by(DataTable::id.asc())
        .paginate(per_page)
        .await?;
    let row_counts = rows::count_rows_by_table(page.items()).await?;
    let column_counts = column_counts(page.items()).await?;
    let mut serialized = Vec::with_capacity(page.items().len());
    for table in page.items() {
        let counts = Counts {
            columns: column_counts.get(&table.id).copied().unwrap_or(0),
            rows: row_counts.get(&table.id).copied().unwrap_or(0),
        };
        serialized.push(serialize(table, &user, counts, None).await?);
    }
    let mut serialized = serialized.into_iter();
    let page = page.map(|_| serialized.next().unwrap_or(Value::Null));

    Ok(Json(serde_json::to_value(page)?))
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<WorkspaceParams>,
    request: Request,
) -> laravel::Result<Response> {
    let workspace = api_workspace(&params.workspace, &user).await?;
    let input = input::all(&request);
    input::validate(&input, mutation_rules(true).await?).await?;

    let visibility = input::string(&input, "visibility").unwrap_or_else(|| "owner".to_owned());
    let requested_owner = input::string(&input, "user_id");
    let owner_id =
        ownership::resolve_owner_id(&user, &workspace.id, &user.id, requested_owner.as_deref(), "user_id").await?;
    let team_id = match visibility.as_str() {
        "team" => input::string(&input, "team_id"),
        _ => None,
    };
    assignment::validate(&workspace.id, &owner_id, &visibility, team_id.as_deref(), None, None).await?;

    let table = schema::create_data_table(NewDataTable {
        workspace_id: workspace.id.clone(),
        user_id: owner_id,
        team_id,
        name: input::string(&input, "name").unwrap_or_default(),
        description: input::string(&input, "description"),
        group: input::string(&input, "group"),
        visibility,
    })
    .await?;
    let columns = columns_of(&table).await?;
    let counts = Counts {
        columns: columns.len() as i64,
        rows: 0,
    };

    Ok(json_status(
        StatusCode::CREATED,
        serialize(&table, &user, counts, Some(&columns)).await?,
    ))
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<DataTableParams>,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::View).await?;

    Ok(Json(serialize_full(&table, &user).await?))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<DataTableParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::Update).await?;
    let input = input::all(&request);
    input::validate(&input, mutation_rules(false).await?).await?;

    let visibility = input::string(&input, "visibility").unwrap_or_else(|| table.visibility.clone());
    let requested_owner = input::string(&input, "user_id");
    let owner_id = ownership::resolve_owner_id(
        &user,
        &table.workspace_id,
        &table.user_id,
        requested_owner.as_deref(),
        "user_id",
    )
    .await?;
    let team_id = match visibility.as_str() {
        "team" => input::string(&input, "team_id").or_else(|| table.team_id.clone()),
        _ => None,
    };
    if visibility != table.visibility || team_id != table.team_id {
        user.authorize(DataTablePolicy::manage_scope, &table).await?;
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

    let changes = DataTableChanges {
        user_id: Some(owner_id),
        team_id: Some(team_id),
        name: input::string(&input, "name"),
        description: input
            .contains_key("description")
            .then(|| input::string(&input, "description")),
        group: input.contains_key("group").then(|| input::string(&input, "group")),
        visibility: Some(visibility),
    };
    let table = schema::update_data_table(&table, changes).await?;

    Ok(Json(serialize_full(&table, &user).await?))
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<DataTableParams>,
) -> laravel::Result<Json<Value>> {
    let table = api_data_table(&params.data_table, &user, Ability::Delete).await?;
    schema::delete_data_table(&table).await?;

    Ok(Json(json!({ "message": "Data table deleted." })))
}

async fn mutation_rules(require_name: bool) -> laravel::Result<Vec<(&'static str, Vec<Rule>)>> {
    Ok(vec![
        (
            "name",
            vec![
                if require_name { Rule::Required } else { Rule::Sometimes },
                Rule::String,
                Rule::Max(128),
            ],
        ),
        ("description", vec![Rule::Sometimes, Rule::Nullable, Rule::String]),
        (
            "group",
            vec![Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(100)],
        ),
        (
            "visibility",
            vec![
                Rule::Sometimes,
                Rule::one_of(feature_flags::allowed_scopes("owner").await?),
            ],
        ),
        ("team_id", vec![Rule::Sometimes, Rule::Nullable, Rule::String]),
        (
            "user_id",
            vec![Rule::Sometimes, Rule::String, Rule::exists("users", "id")],
        ),
    ])
}

struct Counts {
    columns: i64,
    rows: i64,
}

/// The table with its columns and live row count.
async fn serialize_full(table: &DataTable, user: &User) -> laravel::Result<Value> {
    let columns = columns_of(table).await?;
    let rows = rows::count_rows_by_table(std::slice::from_ref(table)).await?;
    let counts = Counts {
        columns: columns.len() as i64,
        rows: rows.get(&table.id).copied().unwrap_or(0),
    };

    serialize(table, user, counts, Some(&columns)).await
}

async fn serialize(
    table: &DataTable,
    user: &User,
    counts: Counts,
    columns: Option<&[DataTableColumn]>,
) -> laravel::Result<Value> {
    let user_name = user_names([table.user_id.as_str()]).await?.remove(&table.user_id);
    let team_name = match &table.team_id {
        Some(team_id) => team_names([team_id.as_str()]).await?.remove(team_id),
        None => None,
    };

    let mut result = Map::new();
    result.insert("id".to_owned(), json!(table.id));
    result.insert("workspace_id".to_owned(), json!(table.workspace_id));
    result.insert("user_id".to_owned(), json!(table.user_id));
    result.insert("user_name".to_owned(), json!(user_name));
    result.insert("team_id".to_owned(), json!(table.team_id));
    result.insert("team_name".to_owned(), json!(team_name));
    result.insert("name".to_owned(), json!(table.name));
    result.insert("description".to_owned(), json!(table.description));
    result.insert("group".to_owned(), json!(table.group));
    result.insert("visibility".to_owned(), json!(table.visibility));
    result.insert("columns_count".to_owned(), json!(counts.columns));
    result.insert("rows_count".to_owned(), json!(counts.rows));
    result.insert(
        "can_manage".to_owned(),
        json!(user.can(DataTablePolicy::update, table).await?),
    );
    result.insert("created_at".to_owned(), iso8601(table.created_at.as_ref()));
    result.insert("updated_at".to_owned(), iso8601(table.updated_at.as_ref()));
    if let Some(columns) = columns {
        result.insert(
            "columns".to_owned(),
            columns
                .iter()
                .map(|column| {
                    json!({
                        "id": column.id,
                        "name": column.name,
                        "type": column.kind.value(),
                        "position": column.position,
                        "created_at": iso8601(column.created_at.as_ref()),
                        "updated_at": iso8601(column.updated_at.as_ref()),
                    })
                })
                .collect(),
        );
    }

    Ok(Value::Object(result))
}

async fn column_counts(tables: &[DataTable]) -> laravel::Result<HashMap<String, i64>> {
    if tables.is_empty() {
        return Ok(HashMap::new());
    }
    let table_ids: Vec<&str> = tables.iter().map(|table| table.id.as_str()).collect();
    let owners = DataTableColumn::query()
        .filter(DataTableColumn::data_table_id.is_in(table_ids))
        .pluck(DataTableColumn::data_table_id)
        .await?;
    let mut counts = HashMap::new();
    for owner in owners {
        *counts.entry(owner).or_insert(0) += 1;
    }

    Ok(counts)
}
