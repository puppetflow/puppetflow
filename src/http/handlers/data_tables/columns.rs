use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::validation::{DatabaseRules, Rule, Rules, Sometimes, ValidatesRequest};
use serde_json::{Value, json};

use super::{authorize_update, can_update_in_workspace};
use crate::enums::DataTableColumnType;
use crate::http::CurrentContext;
use crate::models::{DataTable, DataTableColumn};
use crate::services::data_table::{column_json, schema};

#[laravel::input]
pub struct StoreDataTableColumn {
    #[validate(
        required,
        max_length(63),
        regex(r"\A[A-Za-z][A-Za-z0-9_]{0,62}\z"),
        not_one_of("id", "ID", "created_at", "CREATED_AT", "updated_at", "UPDATED_AT")
    )]
    pub name: String,
    #[validate(required)]
    pub r#type: DataTableColumnType,
    #[validate(min_value(0))]
    pub position: Sometimes<i64>,
}

impl ValidatesRequest for StoreDataTableColumn {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let table: DataTable = request.model("data_table").await?;

        can_update_in_workspace(request, &table).await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let table: DataTable = request.model("data_table").await?;

        Ok(rules.field(
            "name",
            [Rule::from(
                Rule::unique(DataTableColumn::name).filter(DataTableColumn::data_table_id.eq(table.id)),
            )],
        ))
    }
}

#[laravel::input]
pub struct UpdateDataTableColumn {
    #[validate(max_length(63), regex(r"\A[A-Za-z][A-Za-z0-9_]{0,62}\z"))]
    pub name: Sometimes<String>,
    #[validate(min_value(0))]
    pub position: Sometimes<i64>,
    #[validate(prohibited)]
    pub r#type: Option<Value>,
}

impl ValidatesRequest for UpdateDataTableColumn {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let column: DataTableColumn = request.model("data_table_column").await?;
        let Some(table) = DataTable::query()
            .filter(DataTable::id.eq(&column.data_table_id))
            .first()
            .await?
        else {
            return Ok(false);
        };

        can_update_in_workspace(request, &table).await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let column: DataTableColumn = request.model("data_table_column").await?;

        Ok(rules.field(
            "name",
            [Rule::from(
                Rule::unique(DataTableColumn::name)
                    .filter(DataTableColumn::data_table_id.eq(column.data_table_id))
                    .ignore(column.id),
            )],
        ))
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct ReorderDataTableColumns {
    #[validate(required, distinct, each(required))]
    pub ids: Vec<String>,
}

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    table: DataTable,
    request: Request,
) -> laravel::Result<Response> {
    let input: StoreDataTableColumn = request.validate().await?;
    authorize_update(&user, &workspace.id, &table).await?;
    let column = schema::add_column(&table, &input.name, input.r#type, input.position.present().copied()).await?;

    Ok((StatusCode::CREATED, Json(column_json(&column))).into_response())
}

pub async fn update(
    CurrentContext { user, workspace, .. }: CurrentContext,
    table: DataTable,
    column: DataTableColumn,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let input: UpdateDataTableColumn = request.validate().await?;
    assert_column_belongs_to(&user, &workspace.id, &column, &table).await?;
    let column = schema::update_column(
        &column,
        input.name.present().map(String::as_str),
        input.position.present().copied(),
    )
    .await?;

    Ok(Json(column_json(&column)))
}

pub async fn reorder(
    CurrentContext { user, workspace, .. }: CurrentContext,
    table: DataTable,
    request: Request,
) -> laravel::Result<Json<Value>> {
    authorize_update(&user, &workspace.id, &table).await?;
    let input: ReorderDataTableColumns = request.validate().await?;
    let columns = schema::reorder_columns(&table, &input.ids).await?;

    Ok(Json(Value::Array(columns.iter().map(column_json).collect())))
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    table: DataTable,
    column: DataTableColumn,
) -> laravel::Result<Json<Value>> {
    assert_column_belongs_to(&user, &workspace.id, &column, &table).await?;
    schema::delete_column(&column).await?;

    Ok(Json(json!({ "message": "Data table column deleted." })))
}

async fn assert_column_belongs_to(
    user: &crate::models::User,
    workspace_id: &str,
    column: &DataTableColumn,
    table: &DataTable,
) -> laravel::Result<()> {
    authorize_update(user, workspace_id, table).await?;
    if column.data_table_id != table.id {
        return Err(laravel::abort(404));
    }

    Ok(())
}
