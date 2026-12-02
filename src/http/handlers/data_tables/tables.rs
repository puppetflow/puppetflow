use std::collections::HashMap;

use laravel::auth::Authorizable;
use laravel::http::{Download, StatusCode};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Rule, Rules, Sometimes, ValidatesRequest};
use serde_json::{Map, Value, json};

use super::{FilterInput, FilterQuery, authorize_view, can_update_in_workspace, checked_filters, per_page};
use crate::http::CurrentContext;
use crate::models::{DataTable, DataTableColumn, User};
use crate::proprietary::authorization::visibility::{self, SharedColumns};
use crate::proprietary::authorization::{assignment, scope};
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::policies::DataTablePolicy;
use crate::proprietary::services::feature_flags;
use crate::services::data_table::rows::{self, ColumnFilter};
use crate::services::data_table::schema::{self, DataTableChanges, NewDataTable};
use crate::services::data_table::{columns_of, export, table_json};
use crate::services::explorer::ownership;

#[laravel::query]
pub struct IndexQuery {
    pub t: Option<String>,
}

#[laravel::query]
pub struct ShowQuery {
    pub per_page: Option<String>,
    #[default]
    pub filters: Vec<FilterQuery>,
    pub sort_column: Option<String>,
    pub sort_direction: Option<String>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct ExportDataTable {
    #[validate(required, one_of("csv", "json", "xml"))]
    pub format: String,
    #[validate(required, one_of("all", "filtered", "selected"))]
    pub scope: String,
    #[validate(max_items(20))]
    pub filters: Sometimes<Vec<FilterInput>>,
    #[validate(max_items(100), distinct, each(required, min_value(1)))]
    pub ids: Sometimes<Vec<i64>>,
}

#[laravel::input]
pub struct StoreDataTable {
    #[validate(required, max_length(128))]
    pub name: String,
    pub description: Option<String>,
    #[validate(max_length(100))]
    pub group: Option<String>,
    pub visibility: Sometimes<String>,
    pub team_id: Option<String>,
    #[validate(exists(User::id))]
    pub user_id: Option<String>,
}

impl ValidatesRequest for StoreDataTable {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field(
            "visibility",
            [Rule::one_of(feature_flags::allowed_scopes("owner").await?)],
        ))
    }
}

#[laravel::input]
pub struct UpdateDataTable {
    #[validate(required, max_length(128))]
    pub name: Sometimes<String>,
    pub description: Sometimes<Option<String>>,
    #[validate(max_length(100))]
    pub group: Sometimes<Option<String>>,
    pub visibility: Sometimes<String>,
    pub team_id: Option<String>,
    #[validate(exists(User::id))]
    pub user_id: Sometimes<Option<String>>,
}

impl ValidatesRequest for UpdateDataTable {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let table: DataTable = request.model("data_table").await?;

        can_update_in_workspace(request, &table).await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field(
            "visibility",
            [Rule::one_of(feature_flags::allowed_scopes("owner").await?)],
        ))
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct DestroyDataTables {
    #[validate(required, min_items(1), max_items(100), distinct, each(required))]
    pub ids: Vec<String>,
}

pub async fn index(
    CurrentContext {
        user,
        workspace,
        authorization,
    }: CurrentContext,
    Query(query): Query<IndexQuery>,
) -> laravel::Result<Page> {
    let tables = DataTable::query()
        .with(DataTable::user)
        .with(DataTable::team)
        .filter(visibility::shared_view(
            &authorization,
            &SharedColumns::of("data_tables").scope("visibility"),
        ))
        .order_by(DataTable::name.asc())
        .get()
        .await?;
    let roles =
        ownership::owner_workspace_roles(&workspace.id, tables.iter().map(|table| table.user_id.clone())).await?;
    let row_counts = rows::count_rows_by_table(&tables).await?;
    let column_counts = column_counts(&tables).await?;
    let teams = if feature_flags::teams_enabled().await? {
        WorkspaceTeam::query()
            .filter(WorkspaceTeam::workspace_id.eq(&workspace.id))
            .order_by(WorkspaceTeam::name.asc())
            .get()
            .await?
            .into_iter()
            .map(|team| json!({ "id": team.id, "name": team.name }))
            .collect()
    } else {
        Vec::new()
    };

    let mut data_tables = Vec::with_capacity(tables.len());
    for table in &tables {
        let mut extra = Map::new();
        extra.insert(
            "owner_workspace_role".to_owned(),
            json!(ownership::role_of(&roles, Some(&table.user_id))),
        );
        let projection = Projection {
            relations: Some(extra),
            user_name: table.user.try_loaded().map(|owner| owner.name.clone()),
            team_name: loaded_team(table).map(|team| team.name.clone()),
            columns_count: column_counts.get(&table.id).copied().unwrap_or(0),
            rows_count: row_counts.get(&table.id).copied().unwrap_or(0),
        };
        data_tables.push(serialize(&user, table, projection).await?);
    }

    Ok(inertia::render(
        "DataTable/DataTables",
        props! {
            "dataTables" => data_tables,
            "teams" => teams,
            "isAdmin" => scope::is_administrator(&authorization),
            "selectedDataTableId" => query.t.filter(|id| !id.is_empty()),
        },
    ))
}

pub async fn show(
    CurrentContext { user, workspace, .. }: CurrentContext,
    table: DataTable,
    request: Request,
) -> laravel::Result<Json<Value>> {
    authorize_view(&user, &workspace.id, &table).await?;
    let query: ShowQuery = request.query().await?;
    let per_page = per_page(query.per_page.as_deref());

    let mut errors = InvalidInput::new();
    let filters = checked_filters(query.filters, &mut errors);
    let sort_column = match sort_column_present(&request) {
        true => query.sort_column,
        false => Some("id".to_owned()),
    };
    if sort_column.as_ref().is_some_and(|column| column.chars().count() > 128) {
        errors.add(
            "sort_column",
            "The sort column field must not be greater than 128 characters.",
        );
    }
    let sort_direction = query.sort_direction.unwrap_or_else(|| "asc".to_owned());
    if !matches!(sort_direction.as_str(), "asc" | "desc") {
        errors.add("sort_direction", "The selected sort direction is invalid.");
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }

    let columns = columns_of(&table).await?;
    if let Some(column) = &sort_column
        && !matches!(column.as_str(), "id" | "created_at" | "updated_at")
        && !columns.iter().any(|candidate| &candidate.id == column)
    {
        return Err(InvalidInput::new()
            .with("sort_column", "The selected sort column is invalid.")
            .into());
    }

    let projection = Projection {
        relations: None,
        user_name: owner_name(&table.user_id).await?,
        team_name: team_name(table.team_id.as_deref()).await?,
        columns_count: i64::try_from(columns.len()).unwrap_or_default(),
        rows_count: row_count(&table).await?,
    };
    let page = rows::paginate(&table, per_page, &filters, sort_column.as_deref(), &sort_direction).await?;

    Ok(Json(json!({
        "data_table": serialize(&user, &table, projection).await?,
        "columns": columns.iter().map(crate::services::data_table::column_json).collect::<Vec<_>>(),
        "rows": page,
    })))
}

pub async fn download_export(
    CurrentContext { user, workspace, .. }: CurrentContext,
    table: DataTable,
    request: Request,
) -> laravel::Result<Download> {
    authorize_view(&user, &workspace.id, &table).await?;
    let input: ExportDataTable = request.validate().await?;
    let ids = input.ids.present().cloned().unwrap_or_default();
    if input.scope == "selected" && ids.is_empty() {
        return Err(InvalidInput::new()
            .with("ids", "Select at least one row to export.")
            .into());
    }

    let filters: Vec<ColumnFilter> = match (input.scope.as_str(), input.filters) {
        ("filtered", Sometimes::Present(filters)) => filters.into_iter().map(ColumnFilter::from).collect(),
        _ => Vec::new(),
    };
    let row_ids = (input.scope == "selected").then_some(ids);
    let columns = columns_of(&table).await?;
    let rows = rows::export_rows(&table, &filters, row_ids.as_deref()).await?;
    let filename = export::filename(&table.name, &table.id, &input.format);
    let content_type = export::content_type(&input.format);

    Ok(Download::try_stream(
        filename,
        export::write(&input.format, rows, columns, table.name.clone()),
    )
    .content_type(content_type))
}

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    let input: StoreDataTable = request.validate().await?;
    let visibility = input
        .visibility
        .present()
        .cloned()
        .unwrap_or_else(|| "owner".to_owned());
    let owner_id =
        ownership::resolve_owner_id(&user, &workspace.id, &user.id, input.user_id.as_deref(), "user_id").await?;
    let team_id = match visibility.as_str() {
        "team" => ownership::resolve_workspace_team_id(input.team_id.as_deref(), &workspace.id).await?,
        _ => None,
    };
    assignment::validate(&workspace.id, &owner_id, &visibility, team_id.as_deref(), None, None).await?;

    let table = schema::create_data_table(NewDataTable {
        workspace_id: workspace.id.clone(),
        user_id: owner_id,
        team_id,
        name: input.name,
        description: input.description,
        group: input.group,
        visibility,
    })
    .await?;

    let body = serialize_loaded(&user, &table).await?;

    Ok((StatusCode::CREATED, Json(body)).into_response())
}

pub async fn update(
    CurrentContext { user, .. }: CurrentContext,
    table: DataTable,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let input: UpdateDataTable = request.validate().await?;
    let visibility = input
        .visibility
        .present()
        .cloned()
        .unwrap_or_else(|| table.visibility.clone());
    let requested_team_id = input.team_id.clone().or_else(|| table.team_id.clone());
    let requested_owner = match &input.user_id {
        Sometimes::Present(owner) => owner.as_deref(),
        Sometimes::Missing => None,
    };
    let owner_id =
        ownership::resolve_owner_id(&user, &table.workspace_id, &table.user_id, requested_owner, "user_id").await?;
    let team_id = match visibility.as_str() {
        "team" => ownership::resolve_workspace_team_id(requested_team_id.as_deref(), &table.workspace_id).await?,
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
        name: input.name.present().cloned(),
        description: input.description.present().cloned(),
        group: input.group.present().cloned(),
        visibility: Some(visibility),
    };
    let table = schema::update_data_table(&table, changes).await?;

    Ok(Json(serialize_loaded(&user, &table).await?))
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    table: DataTable,
) -> laravel::Result<Json<Value>> {
    if table.workspace_id != workspace.id {
        return Err(laravel::abort(404));
    }
    user.authorize(DataTablePolicy::delete, &table).await?;
    schema::delete_data_table(&table).await?;

    Ok(Json(json!({ "message": "Data table deleted." })))
}

pub async fn destroy_batch(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let input: DestroyDataTables = request.validate().await?;
    let tables = DataTable::query()
        .filter(DataTable::workspace_id.eq(&workspace.id))
        .filter(DataTable::id.is_in(&input.ids))
        .get()
        .await?;
    if tables.len() != input.ids.len() {
        return Err(InvalidInput::new()
            .with("ids", "One or more selected data tables do not exist.")
            .into());
    }
    for table in &tables {
        user.authorize(DataTablePolicy::delete, table).await?;
    }
    let deleted = schema::delete_data_tables(&workspace.id, &input.ids).await?;
    let message = if deleted == 1 {
        "Data table deleted.".to_owned()
    } else {
        format!("{deleted} data tables deleted.")
    };

    Ok(Json(json!({ "message": message, "deleted": deleted })))
}

/// What the table list and forms add to the table's attributes.
struct Projection {
    /// The loaded `user` and `team` relations, with any extra attributes, or `None` when the
    /// relations weren't loaded.
    relations: Option<Map<String, Value>>,
    user_name: Option<String>,
    team_name: Option<String>,
    columns_count: i64,
    rows_count: i64,
}

async fn serialize(actor: &User, table: &DataTable, projection: Projection) -> laravel::Result<Value> {
    let Value::Object(mut attributes) = table_json(table) else {
        unreachable!("a table serializes to an object");
    };
    if let Some(extra) = projection.relations {
        attributes.extend(extra);
        attributes.insert("columns_count".to_owned(), json!(projection.columns_count));
        attributes.insert(
            "user".to_owned(),
            match &projection.user_name {
                Some(name) => json!({ "id": table.user_id, "name": name }),
                None => Value::Null,
            },
        );
        attributes.insert(
            "team".to_owned(),
            match (&table.team_id, &projection.team_name) {
                (Some(id), Some(name)) => json!({ "id": id, "name": name }),
                _ => Value::Null,
            },
        );
    }
    attributes.insert("user_name".to_owned(), json!(projection.user_name));
    attributes.insert("team_name".to_owned(), json!(projection.team_name));
    attributes.insert("columns_count".to_owned(), json!(projection.columns_count));
    attributes.insert("rows_count".to_owned(), json!(projection.rows_count));
    attributes.insert(
        "can_manage".to_owned(),
        json!(actor.can(DataTablePolicy::update, table).await?),
    );

    Ok(Value::Object(attributes))
}

/// A created or updated table, with its `user` and `team` loaded as PHP's `load()` does.
async fn serialize_loaded(actor: &User, table: &DataTable) -> laravel::Result<Value> {
    let columns_count = DataTableColumn::query()
        .filter(DataTableColumn::data_table_id.eq(&table.id))
        .count()
        .await?;
    let projection = Projection {
        relations: Some(Map::new()),
        user_name: owner_name(&table.user_id).await?,
        team_name: team_name(table.team_id.as_deref()).await?,
        columns_count: i64::try_from(columns_count).unwrap_or_default(),
        rows_count: row_count(table).await?,
    };

    serialize(actor, table, projection).await
}

fn loaded_team(table: &DataTable) -> Option<&WorkspaceTeam> {
    table.team.try_loaded().and_then(Option::as_ref)
}

async fn owner_name(user_id: &str) -> laravel::Result<Option<String>> {
    User::query().filter(User::id.eq(user_id)).value(User::name).await
}

async fn team_name(team_id: Option<&str>) -> laravel::Result<Option<String>> {
    let Some(team_id) = team_id else {
        return Ok(None);
    };

    WorkspaceTeam::query()
        .filter(WorkspaceTeam::id.eq(team_id))
        .value(WorkspaceTeam::name)
        .await
}

async fn row_count(table: &DataTable) -> laravel::Result<i64> {
    let counts = rows::count_rows_by_table(std::slice::from_ref(table)).await?;

    Ok(counts.get(&table.id).copied().unwrap_or(0))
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

/// Whether the query string sends `sort_column`, even blank, which disables sorting.
fn sort_column_present(request: &Request) -> bool {
    request.uri().query().is_some_and(|query| {
        query
            .split('&')
            .filter_map(|pair| pair.split('=').next())
            .any(|key| urlencoding::decode(key).is_ok_and(|key| key == "sort_column"))
    })
}
