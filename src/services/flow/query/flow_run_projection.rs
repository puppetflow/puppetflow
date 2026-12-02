use laravel::db::Builder;
use laravel::pagination::Paginator;
use serde_json::{Map, Value, json};

use crate::models::{Flow, FlowRun, User};
use crate::services::runs::search;
use crate::services::runs::serialization::{self, LIST_COLUMNS, Projection};
use crate::support::coerce;

const LATEST_RUN_COLUMNS: &[&str] = &[
    "id",
    "flow_id",
    "flow_version_id",
    "triggered_by",
    "trigger_id",
    "trigger_type",
    "status",
    "error_message",
    "duration_ms",
    "screenshots_count",
    "downloads_count",
    "has_recording",
    "recording_size_bytes",
    "screenshots_size_bytes",
    "downloads_size_bytes",
    "sniff_bodies_size_bytes",
    "flow_data_size_bytes",
    "console_logs_size_bytes",
    "storage_size_bytes",
    "legend",
    "meta",
    "resolved_secrets",
    "running_at",
    "cancellation_requested_at",
    "created_at",
    "updated_at",
    "input",
    "output",
];

const NODAL_RUN_COLUMNS: &[&str] = &[
    "id",
    "flow_id",
    "triggered_by",
    "trigger_type",
    "status",
    "input",
    "output",
    "created_at",
    "resolved_secrets",
];

/// The history filters a request may send; the rest of the query string is ignored.
const HISTORY_FILTERS: [&str; 6] = [
    "date_from",
    "date_to",
    "statuses",
    "meta_presence",
    "meta_filters",
    "meta_predicate",
];

pub struct LatestRuns {
    /// `latestRun`: the latest visible run, without logs nor code snapshot.
    pub latest_run: Value,
    /// `latest_nodal_run`: the latest manual run of the user with nodal preview data.
    pub latest_nodal_run: Value,
}

pub struct History {
    pub runs: Paginator<Value>,
    pub stats: Value,
}

pub async fn latest_runs(flow: &Flow, user: &User, can_view_runs: bool) -> laravel::Result<LatestRuns> {
    let latest_run = visible_runs(flow, user, can_view_runs)
        .latest(FlowRun::created_at)
        .first()
        .await?;
    let latest_run = match latest_run {
        Some(run) => serialization::client_run(&run, Projection::list(LATEST_RUN_COLUMNS)).await?,
        None => Value::Null,
    };

    Ok(LatestRuns {
        latest_run,
        latest_nodal_run: latest_nodal_run(flow, user).await?,
    })
}

/// The paginated run history of the flow, filtered by `filters` (the request input), and the
/// visible run counters.
pub async fn history(flow: &Flow, user: &User, can_view_runs: bool, filters: &Value) -> laravel::Result<History> {
    Ok(History {
        runs: history_runs(flow, user, can_view_runs, filters).await?,
        stats: stats(flow, user, can_view_runs).await?,
    })
}

/// The `runs` half of [`history`].
pub async fn history_runs(
    flow: &Flow,
    user: &User,
    can_view_runs: bool,
    filters: &Value,
) -> laravel::Result<Paginator<Value>> {
    let mut query = visible_runs(flow, user, can_view_runs).latest(FlowRun::created_at);
    for condition in search::filter_conditions(&history_filters(filters)).await? {
        query = query.filter(condition);
    }

    let per_page = filters
        .get("per_page")
        .map(|value| coerce::to_int(value).unwrap_or(0))
        .unwrap_or(20)
        .clamp(1, 100);
    let paginated = query.paginate(per_page as u64).await?;
    let mut items = serialization::client_runs(paginated.items(), Projection::list(LIST_COLUMNS))
        .await?
        .into_iter();
    Ok(paginated.map(|_| items.next().unwrap_or(Value::Null)))
}

fn visible_runs(flow: &Flow, user: &User, can_view_runs: bool) -> Builder<FlowRun> {
    let query = FlowRun::query().filter(FlowRun::flow_id.eq(&flow.id));
    if can_view_runs {
        query
    } else {
        query.filter(FlowRun::triggered_by.eq(&user.id))
    }
}

/// Only array `statuses` filter the history, unlike the runs search which also accepts a scalar.
fn history_filters(filters: &Value) -> Value {
    let mut selected = Map::new();
    for key in HISTORY_FILTERS {
        let Some(value) = filters.get(key) else {
            continue;
        };
        if key == "statuses" && !coerce::is_array(value) {
            continue;
        }
        selected.insert(key.to_owned(), value.clone());
    }

    Value::Object(selected)
}

/// The `stats` half of [`history`]: counters of every visible run, unfiltered.
pub async fn stats(flow: &Flow, user: &User, can_view_runs: bool) -> laravel::Result<Value> {
    let total = visible_runs(flow, user, can_view_runs).count().await?;
    let success = count_status(flow, user, can_view_runs, "success").await?;
    let failed = count_status(flow, user, can_view_runs, "error").await?;
    let cancelled = count_status(flow, user, can_view_runs, "cancelled").await?;
    let total_duration_ms: i64 = visible_runs(flow, user, can_view_runs)
        .sum(FlowRun::duration_ms)
        .await?
        .unwrap_or_default();

    Ok(json!({
        "total": total,
        "success": success,
        "failed": failed,
        "cancelled": cancelled,
        "total_duration_ms": total_duration_ms,
        "triggered_by_user": null,
    }))
}

async fn count_status(flow: &Flow, user: &User, can_view_runs: bool, status: &str) -> laravel::Result<u64> {
    visible_runs(flow, user, can_view_runs)
        .filter(FlowRun::status.eq(status))
        .count()
        .await
}

async fn latest_nodal_run(flow: &Flow, user: &User) -> laravel::Result<Value> {
    let run = FlowRun::query()
        .filter(FlowRun::flow_id.eq(&flow.id))
        .filter(FlowRun::trigger_type.eq("manual"))
        .filter(FlowRun::triggered_by.eq(&user.id))
        .filter(FlowRun::internal_meta.expr().is_not_null())
        .latest(FlowRun::created_at)
        .first()
        .await?;

    Ok(match run {
        Some(run) => serialization::client_run(&run, Projection::list(NODAL_RUN_COLUMNS).without_relations()).await?,
        None => Value::Null,
    })
}
