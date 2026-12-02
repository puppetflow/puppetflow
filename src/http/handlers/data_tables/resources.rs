use laravel::auth::Authorizable;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::http::CurrentContext;
use crate::models::{DataTable, DataTableColumn, Flow};
use crate::proprietary::authorization::visibility::{self, SharedColumns};
use crate::proprietary::policies::{DataTablePolicy, FlowPolicy};

/// The data tables a flow's editor may reference, with their columns.
pub async fn index(
    CurrentContext {
        user,
        workspace,
        authorization,
    }: CurrentContext,
    flow: Flow,
) -> laravel::Result<Json<Value>> {
    if flow.workspace_id != workspace.id {
        return Err(laravel::abort(404));
    }
    user.authorize(FlowPolicy::view, &flow).await?;

    let tables = DataTable::query()
        .filter(DataTable::workspace_id.eq(&flow.workspace_id))
        .with(DataTable::user)
        .with(DataTable::team)
        .filter(visibility::shared_view(
            &authorization,
            &SharedColumns::of("data_tables").scope("visibility"),
        ))
        .order_by(DataTable::name.asc())
        .get()
        .await?;
    let table_ids: Vec<&str> = tables.iter().map(|table| table.id.as_str()).collect();
    let columns = if table_ids.is_empty() {
        Vec::new()
    } else {
        DataTableColumn::query()
            .filter(DataTableColumn::data_table_id.is_in(table_ids))
            .order_by(DataTableColumn::position.asc())
            .get()
            .await?
    };

    let mut resources = Vec::with_capacity(tables.len());
    for table in &tables {
        let owner = table.user.try_loaded();
        let team = table.team.try_loaded().and_then(Option::as_ref);
        resources.push(json!({
            "id": table.id,
            "name": table.name,
            "description": table.description,
            "visibility": table.visibility,
            "owner": owner.map(|owner| json!({ "id": owner.id, "name": owner.name })),
            "team": team.map(|team| json!({ "id": team.id, "name": team.name })),
            "can_manage": user.can(DataTablePolicy::update, table).await?,
            "columns": columns
                .iter()
                .filter(|column| column.data_table_id == table.id)
                .map(|column| json!({ "id": column.id, "name": column.name, "type": column.kind.value() }))
                .collect::<Vec<_>>(),
        }));
    }

    Ok(Json(Value::Array(resources)))
}
