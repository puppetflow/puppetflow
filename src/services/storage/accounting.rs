use laravel::db::sqlx::AssertSqlSafe;
use laravel::db::{self, Driver};
use serde::Serialize;

use crate::models::{FlowRun, FlowRunArtifact};
use crate::services::storage::deletions::STATUS_READY;
use crate::services::storage::sniff;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RunStorageSizes {
    pub recording_size_bytes: i64,
    pub screenshots_size_bytes: i64,
    pub downloads_size_bytes: i64,
    pub sniff_bodies_size_bytes: i64,
    pub flow_data_size_bytes: i64,
    pub console_logs_size_bytes: i64,
    pub storage_size_bytes: i64,
}

pub async fn calculate(run_id: i64) -> laravel::Result<RunStorageSizes> {
    let recording = artifact_size(run_id, "type = 'recording' AND relative_path = 'recording.mp4'").await?;
    let screenshots = artifact_size(run_id, "type = 'screenshots'").await?;
    let downloads = artifact_size(run_id, "type = 'downloads'").await?;
    let sniff_bodies = sniff::total_bytes(run_id).await?;
    let flow_data = json_size(run_id, "internal_meta").await?;
    let console_logs = json_size(run_id, "console_logs").await?;

    Ok(RunStorageSizes {
        recording_size_bytes: recording,
        screenshots_size_bytes: screenshots,
        downloads_size_bytes: downloads,
        sniff_bodies_size_bytes: sniff_bodies,
        flow_data_size_bytes: flow_data,
        console_logs_size_bytes: console_logs,
        storage_size_bytes: recording + screenshots + downloads + sniff_bodies + flow_data + console_logs,
    })
}

/// Recomputes the stored size counters of a run, and copies them onto `run`.
pub async fn refresh(run: &mut FlowRun) -> laravel::Result<()> {
    if !FlowRun::query().filter(FlowRun::id.eq(run.id)).exists().await? {
        return Ok(());
    }

    let sizes = calculate(run.id).await?;
    db::table("flow_runs")
        .filter(db::col("id").eq(run.id))
        .update(db::values! {
            recording_size_bytes: sizes.recording_size_bytes,
            screenshots_size_bytes: sizes.screenshots_size_bytes,
            downloads_size_bytes: sizes.downloads_size_bytes,
            sniff_bodies_size_bytes: sizes.sniff_bodies_size_bytes,
            flow_data_size_bytes: sizes.flow_data_size_bytes,
            console_logs_size_bytes: sizes.console_logs_size_bytes,
            storage_size_bytes: sizes.storage_size_bytes,
        })
        .await?;

    run.recording_size_bytes = sizes.recording_size_bytes;
    run.screenshots_size_bytes = sizes.screenshots_size_bytes;
    run.downloads_size_bytes = sizes.downloads_size_bytes;
    run.sniff_bodies_size_bytes = sizes.sniff_bodies_size_bytes;
    run.flow_data_size_bytes = sizes.flow_data_size_bytes;
    run.console_logs_size_bytes = sizes.console_logs_size_bytes;
    run.storage_size_bytes = sizes.storage_size_bytes;

    Ok(())
}

async fn artifact_size(run_id: i64, condition: &'static str) -> laravel::Result<i64> {
    let size: Option<i64> = FlowRunArtifact::query()
        .filter(FlowRunArtifact::flow_run_id.eq(run_id) & FlowRunArtifact::status.eq(STATUS_READY))
        .sum(db::raw!(AssertSqlSafe(format!(
            "CASE WHEN {condition} THEN size_bytes ELSE 0 END"
        ))))
        .await?;

    Ok(size.unwrap_or(0).max(0))
}

/// The size of a JSON column as stored, without decoding it.
async fn json_size(run_id: i64, column: &'static str) -> laravel::Result<i64> {
    let text = match db::default_connection()?.driver() {
        Driver::Postgres => format!("CAST({column} AS text)"),
        Driver::MySql | Driver::MariaDb => format!("CAST({column} AS CHAR)"),
        Driver::Sqlite => column.to_owned(),
    };
    let raw: Option<String> = db::table("flow_runs")
        .filter(db::col("id").eq(run_id))
        .value(db::raw!(AssertSqlSafe(text)))
        .await?;

    Ok(raw.filter(|raw| raw != "null").map_or(0, |raw| raw.len() as i64))
}
