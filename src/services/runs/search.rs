use laravel::db::{self, Builder, Condition, Driver, Expr, col};
use serde_json::Value;

use crate::models::{FlowRun, User};
use crate::proprietary::authorization::visibility;
use crate::proprietary::services::feature_flags as flags;
use crate::proprietary::services::runs::metadata_filter::{self, MetadataFilter};
use crate::support::coerce;

pub const STATUSES: [&str; 5] = ["pending", "running", "success", "error", "cancelled"];

/// The columns of searched runs: every run column but the heavy logs and code snapshot.
pub const SEARCH_COLUMNS: &[&str] = &[
    "id",
    "flow_id",
    "flow_version_id",
    "triggered_by",
    "trigger_id",
    "trigger_type",
    "status",
    "input",
    "output",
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
    "webhook_info",
    "action_results",
    "running_at",
    "cancellation_requested_at",
    "resolved_secrets",
    "runtime_wait_id",
    "runtime_validation_message",
    "runtime_waiting_at",
    "runtime_continue_requested_at",
    "runtime_consumed_wait_id",
    "runtime_consumed_at",
    "created_at",
    "updated_at",
];

/// The runs `user` may see, in `workspace_id` or across their workspaces, latest first.
pub async fn visible_runs(user: &User, workspace_id: Option<&str>) -> laravel::Result<Builder<FlowRun>> {
    Ok(FlowRun::query()
        .filter(visibility::flow_runs_for_user(user, workspace_id).await?)
        .order_by(FlowRun::created_at.desc()))
}

/// The conditions of the run filters a request sends (`date_from`, `statuses`, `legend`, ...).
pub async fn filter_conditions(filters: &Value) -> laravel::Result<Vec<Condition>> {
    let driver = db::default_connection()?.driver();
    let mut conditions = Vec::new();

    let date_from = filters
        .get("date_from")
        .filter(|value| coerce::truthy(value))
        .and_then(coerce::scalar_string);
    let date_to = filters
        .get("date_to")
        .filter(|value| coerce::truthy(value))
        .and_then(coerce::scalar_string);
    if let Some(date_from) = date_from {
        conditions.push(created_at(driver, ">=", date_from));
    }
    if let Some(date_to) = date_to {
        conditions.push(created_at(driver, "<=", date_to));
    }

    let statuses = normalize_statuses(filters);
    if !statuses.is_empty() {
        conditions.push(col("flow_runs.status").is_in(statuses));
    }

    if let Some(triggered_by) = normalize_triggered_by(filters).await? {
        conditions.push(col("flow_runs.triggered_by").eq(triggered_by));
    }

    let legend = scalar_trimmed(filters.get("legend"));
    if !legend.is_empty() {
        conditions.push(like(driver, Expr::from(col("flow_runs.legend")), format!("%{legend}%")));
    }

    if let Some(minimum) = numeric_filter(filters.get("duration_min_ms")) {
        conditions.push(col("flow_runs.duration_ms").ge(minimum));
    }
    if let Some(maximum) = numeric_filter(filters.get("duration_max_ms")) {
        conditions.push(col("flow_runs.duration_ms").le(maximum));
    }

    let flow_search = scalar_trimmed(filters.get("flow_search").or_else(|| filters.get("search")));
    if !flow_search.is_empty() {
        let pattern = format!("%{flow_search}%");
        let mut matches = Vec::new();
        if flow_search.bytes().all(|byte| byte.is_ascii_digit()) {
            let id_pattern = pattern.clone();
            matches.push(Condition::from(db::raw!(
                "CAST(flow_runs.id AS TEXT) LIKE {id_pattern}"
            )));
        }
        let flows = db::table("flows").select(["flows.id"]).filter(
            like(driver, Expr::from(col("flows.name")), pattern.clone())
                | like(driver, Expr::from(col("flows.id")), pattern),
        );
        matches.push(col("flow_runs.flow_id").is_in(flows));
        conditions.push(db::any(matches));
    }

    if flags::enabled("run_metadata_search_enabled").await? {
        let meta_filters = normalize_meta_filters(filters);
        if !meta_filters.is_empty() {
            let predicate = filters.get("meta_predicate").and_then(Value::as_str).unwrap_or("and");
            if let Some(condition) = metadata_filter::filters(&meta_filters, Some(predicate))? {
                conditions.push(condition);
            }
        }
        let presence = filters
            .get("meta_presence")
            .and_then(Value::as_str)
            .filter(|presence| ["any", "none"].contains(presence));
        if let Some(condition) = metadata_filter::presence(presence)? {
            conditions.push(condition);
        }
    }

    Ok(conditions)
}

pub fn normalize_statuses(filters: &Value) -> Vec<String> {
    let mut statuses: Vec<Value> = match filters.get("statuses") {
        None | Some(Value::Null) => Vec::new(),
        Some(value) if coerce::is_array(value) => coerce::array_values(value)
            .unwrap_or_default()
            .into_iter()
            .cloned()
            .collect(),
        Some(value) => vec![value.clone()],
    };
    if let Some(status) = filters.get("status").filter(|status| coerce::truthy(status)) {
        statuses.push(status.clone());
    }

    statuses
        .iter()
        .filter_map(coerce::scalar_string)
        .filter(|status| STATUSES.contains(&status.as_str()))
        .collect()
}

pub fn normalize_meta_filters(filters: &Value) -> Vec<MetadataFilter> {
    match filters.get("meta_filters") {
        Some(value) if coerce::is_array(value) => metadata_filter::normalize(value),
        _ => Vec::new(),
    }
}

pub async fn normalize_triggered_by(filters: &Value) -> laravel::Result<Option<String>> {
    let Some(id) = filters
        .get("triggered_by")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    else {
        return Ok(None);
    };

    User::query().filter(User::id.eq(id)).value(User::id).await
}

/// PHP's `LIKE`: case-sensitive on PostgreSQL, case-insensitive elsewhere.
pub fn like(driver: Driver, expression: Expr, pattern: String) -> Condition {
    match driver {
        Driver::Postgres => expression.like_case_sensitive(pattern),
        _ => expression.like(pattern),
    }
}

pub fn created_at(driver: Driver, operator: &str, value: String) -> Condition {
    match (driver, operator) {
        (Driver::Postgres, ">=") => Condition::from(db::raw!("flow_runs.created_at >= CAST({value} AS TIMESTAMP)")),
        (Driver::Postgres, _) => Condition::from(db::raw!("flow_runs.created_at <= CAST({value} AS TIMESTAMP)")),
        (_, ">=") => col("flow_runs.created_at").ge(value),
        _ => col("flow_runs.created_at").le(value),
    }
}

fn scalar_trimmed(value: Option<&Value>) -> String {
    value
        .and_then(coerce::scalar_string)
        .map(|text| coerce::trim(&text).to_owned())
        .unwrap_or_default()
}

fn numeric_filter(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    let text = coerce::scalar_string(value)?;
    if text.is_empty() {
        return None;
    }

    Some(coerce::to_int(value).unwrap_or(0).max(0))
}
