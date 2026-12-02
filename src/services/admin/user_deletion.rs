use laravel::db;
use laravel::validation::InvalidInput;

use crate::models::{DataTable, Flow, FlowRun, MediaAsset, User};
use crate::services::data_table::schema;
use crate::services::flow::persistence;
use crate::services::media::storage as media;
use crate::services::runs::cleanup;
use crate::services::storage::{paths, uploads};

/// Deletes the user with their data tables, media assets and owned flows, then removes their
/// artifacts and uploads once the transaction commits. Must run inside a transaction.
pub async fn delete(user: User) -> laravel::Result<()> {
    let owned_flows = Flow::query().filter(Flow::owner_id.eq(&user.id)).get().await?;
    let flow_ids: Vec<String> = owned_flows.iter().map(|flow| flow.id.clone()).collect();
    if persistence::has_active_runs(&flow_ids).await? {
        return Err(InvalidInput::new()
            .with(
                "user",
                "A user who owns a flow with an active or cancellation-requested run cannot be deleted.",
            )
            .into());
    }
    let runs = if flow_ids.is_empty() {
        Vec::new()
    } else {
        FlowRun::query().filter(FlowRun::flow_id.is_in(&flow_ids)).get().await?
    };

    let tables = DataTable::query().filter(DataTable::user_id.eq(&user.id)).get().await?;
    for table in &tables {
        schema::delete_data_table(table).await?;
    }

    let assets = MediaAsset::query()
        .filter(MediaAsset::user_id.eq(&user.id))
        .get()
        .await?;
    for asset in assets {
        media::delete_asset(asset).await?;
    }

    for flow in owned_flows {
        persistence::delete(flow).await?;
    }

    let user_id = user.id.clone();
    user.delete().await?;

    db::after_commit(async move || {
        cleanup::delete_user_artifacts(&user_id, &runs).await?;
        uploads::delete_directory(&paths::user_directory(&user_id)).await
    })
    .await
}
