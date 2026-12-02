// Explicit proprietary scope: paid replay exposure and licensed run-retention branches in this
// handler are licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::collections::HashMap;

use laravel::db::{self, Builder, Condition, Expr, col};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::http::{CurrentContext, back_with_error, back_with_success};
use crate::models::{Flow, FlowRun, User};
use crate::policies::FlowRunPolicy;
use crate::proprietary::authorization::visibility;
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::runs::metadata_filter::{self, MetadataFilter};
use crate::services::flow::serialization as flow_serialization;
use crate::services::runs::search;
use crate::services::runs::serialization::{self, LIST_COLUMNS, Projection};
use crate::support::{coerce, php_input};

const STATUSES: [&str; 5] = ["pending", "running", "success", "error", "cancelled"];
const ACTIVE_STATUSES: [&str; 2] = ["pending", "running"];
const TERMINATED_STATUSES: [&str; 3] = ["success", "error", "cancelled"];
const CLIENT_VISIBLE: &[&str] = &["console_logs", "action_logs", "code_snapshot"];
const FLOW_COLUMNS: &[&str] = &[
    "id",
    "name",
    "icon_type",
    "icon_value",
    "icon_color",
    "icon_upload_path",
    "timeout_seconds",
    "flow_type",
    "nodal_graph",
    "finally_enabled",
    "keyboard_speed",
    "viewport_width",
    "viewport_height",
    "owner_id",
    "workspace_id",
];

#[laravel::input]
#[validate(authenticated)]
pub struct DestroyRuns {
    #[validate(required, min_items(1))]
    ids: Vec<i64>,
}

#[derive(db::FromRow)]
struct Stats {
    total: Option<i64>,
    pending: Option<i64>,
    running: Option<i64>,
    success: Option<i64>,
    error: Option<i64>,
    cancelled: Option<i64>,
}

pub async fn index(context: CurrentContext, request: Request) -> laravel::Result<Page> {
    let input = php_input::query(request.uri().query());
    let visible = visibility::flow_runs(&context.authorization).await?;

    let run_users: Vec<Value> = User::query()
        .filter(
            User::id.is_in(
                db::table("flow_runs")
                    .select(["flow_runs.triggered_by"])
                    .filter(visible.clone())
                    .filter(col("flow_runs.triggered_by").is_not_null()),
            ),
        )
        .order_by(User::name.asc())
        .get()
        .await?
        .iter()
        .map(|user| json!({ "id": user.id, "name": user.name }))
        .collect();

    let mut conditions = vec![visible];
    conditions.extend(filter_conditions(&input).await?);
    let filtered = || {
        conditions
            .iter()
            .cloned()
            .fold(FlowRun::query(), |query, condition| query.filter(condition))
            .latest(FlowRun::created_at)
    };

    let per_page = input
        .get("per_page")
        .map_or(50, |value| coerce::to_int(value).unwrap_or(0))
        .clamp(1, 100) as u64;

    let running_runs = paginate(filtered(), &ACTIVE_STATUSES, per_page, "running_page").await?;
    let terminated_runs = paginate(filtered(), &TERMINATED_STATUSES, per_page, "terminated_page").await?;

    let stats: Option<Stats> = conditions
        .iter()
        .cloned()
        .fold(db::table("flow_runs"), |query, condition| query.filter(condition))
        .select([
            db::raw!("COUNT(*)").alias("total"),
            status_sum("pending"),
            status_sum("running"),
            status_sum("success"),
            status_sum("error"),
            status_sum("cancelled"),
        ])
        .first()
        .await?;
    let stats = stats.map_or_else(
        || json!({ "total": 0, "pending": 0, "running": 0, "success": 0, "error": 0, "cancelled": 0 }),
        |stats| {
            json!({
                "total": stats.total.unwrap_or(0),
                "pending": stats.pending.unwrap_or(0),
                "running": stats.running.unwrap_or(0),
                "success": stats.success.unwrap_or(0),
                "error": stats.error.unwrap_or(0),
                "cancelled": stats.cancelled.unwrap_or(0),
            })
        },
    );

    let metadata_search = feature_flags::enabled("run_metadata_search_enabled").await?;
    let filters = json!({
        "statuses": normalize_statuses(&input),
        "date_from": input_value(&input, "date_from"),
        "date_to": input_value(&input, "date_to"),
        "legend": input_value(&input, "legend"),
        "duration_min_ms": input_value(&input, "duration_min_ms"),
        "duration_max_ms": input_value(&input, "duration_max_ms"),
        "flow_search": input_value(&input, "flow_search"),
        "triggered_by": input.get("triggered_by").and_then(Value::as_str).filter(|id| !id.is_empty()),
        "meta_filters": if metadata_search { normalize_meta_filters(&input) } else { Vec::new() },
        "meta_predicate": input.get("meta_predicate").cloned().unwrap_or_else(|| json!("and")),
        "meta_presence": if metadata_search { normalize_meta_presence(&input) } else { None },
        "per_page": per_page,
    });

    Ok(inertia::render(
        "Flow/Runs/Runs",
        props! {
            runningRuns => running_runs,
            terminatedRuns => terminated_runs,
            runUsers => run_users,
            stats,
            concurrentRunsLimit => feature_flags::limit("concurrent_runs_limit").await?,
            filters,
        },
    ))
}

pub async fn destroy_batch(
    CurrentContext {
        user, authorization, ..
    }: CurrentContext,
    Valid(input): Valid<DestroyRuns>,
) -> laravel::Result<Redirect> {
    let runs = FlowRun::query()
        .filter(visibility::flow_runs(&authorization).await?)
        .filter(FlowRun::id.is_in(input.ids))
        .latest(FlowRun::created_at)
        .get()
        .await?;

    for run in &runs {
        if !user.can(FlowRunPolicy::delete, run).await? {
            return Err(laravel::abort(403));
        }
    }

    if runs.iter().any(|run| ACTIVE_STATUSES.contains(&run.status.as_str())) {
        return Ok(back_with_error("Cannot delete active runs."));
    }

    crate::services::runs::cleanup::delete_runs(&runs).await?;

    Ok(back_with_success(format!("Deleted {} run(s).", runs.len())))
}

async fn paginate(
    query: Builder<FlowRun>,
    statuses: &[&str],
    per_page: u64,
    page_name: &str,
) -> laravel::Result<laravel::pagination::Paginator<Value>> {
    let paginated = query
        .filter(FlowRun::status.is_in(statuses.to_vec()))
        .paginate(per_page)
        .page_name(page_name)
        .await?
        .with_query_string();

    let flow_ids: Vec<String> = paginated.items().iter().map(|run| run.flow_id.clone()).collect();
    let flows: HashMap<String, Flow> = if flow_ids.is_empty() {
        HashMap::new()
    } else {
        Flow::query()
            .filter(Flow::id.is_in(flow_ids))
            .get()
            .await?
            .into_iter()
            .map(|flow| (flow.id.clone(), flow))
            .collect()
    };

    let mut serialized = serialization::client_runs(
        paginated.items(),
        Projection::list(LIST_COLUMNS).visible(CLIENT_VISIBLE),
    )
    .await?
    .into_iter();

    Ok(paginated.map(|run| {
        let mut array = serialized.next().unwrap_or(Value::Null);
        if let Value::Object(attributes) = &mut array {
            let flow = flows.get(&run.flow_id).map_or(Value::Null, |flow| {
                let mut attributes = flow_serialization::flow_columns(flow, FLOW_COLUMNS);
                attributes.insert("library_locked".to_owned(), Value::Bool(false));
                Value::Object(attributes)
            });
            let index = attributes
                .keys()
                .position(|key| key == "trigger")
                .unwrap_or(attributes.len());
            attributes.shift_insert(index, "flow".to_owned(), flow);
        }
        array
    }))
}

fn status_sum(status: &'static str) -> db::Selection {
    db::raw!("SUM(CASE WHEN flow_runs.status = {status} THEN 1 ELSE 0 END)").alias(status)
}

async fn filter_conditions(input: &Value) -> laravel::Result<Vec<Condition>> {
    let driver = db::default_connection()?.driver();
    let mut conditions = Vec::new();

    let date_from = input
        .get("date_from")
        .filter(|value| coerce::truthy(value))
        .and_then(coerce::scalar_string);
    let date_to = input
        .get("date_to")
        .filter(|value| coerce::truthy(value))
        .and_then(coerce::scalar_string);
    if let Some(date_from) = date_from {
        conditions.push(search::created_at(driver, ">=", date_from));
    }
    if let Some(date_to) = date_to {
        conditions.push(search::created_at(driver, "<=", date_to));
    }

    let statuses = normalize_statuses(input);
    if !statuses.is_empty() {
        conditions.push(col("flow_runs.status").is_in(statuses));
    }

    if let Some(triggered_by) = search::normalize_triggered_by(input).await? {
        conditions.push(col("flow_runs.triggered_by").eq(triggered_by));
    }

    let legend = scalar_trimmed(input.get("legend"));
    if !legend.is_empty() {
        conditions.push(search::like(
            driver,
            Expr::from(col("flow_runs.legend")),
            format!("%{legend}%"),
        ));
    }

    if let Some(minimum) = input.get("duration_min_ms") {
        conditions.push(col("flow_runs.duration_ms").ge(coerce::to_int(minimum).unwrap_or(0).max(0)));
    }
    if let Some(maximum) = input.get("duration_max_ms") {
        conditions.push(col("flow_runs.duration_ms").le(coerce::to_int(maximum).unwrap_or(0).max(0)));
    }

    let flow_search = scalar_trimmed(input.get("flow_search"));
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
            search::like(driver, Expr::from(col("flows.name")), pattern.clone())
                | search::like(driver, Expr::from(col("flows.id")), pattern),
        );
        matches.push(col("flow_runs.flow_id").is_in(flows));
        conditions.push(db::any(matches));
    }

    if feature_flags::enabled("run_metadata_search_enabled").await? {
        let meta_filters = normalize_meta_filters(input);
        let predicate = input.get("meta_predicate").map_or(Some("and"), Value::as_str);
        if let Some(condition) = metadata_filter::filters(&meta_filters, predicate)? {
            conditions.push(condition);
        }
        if let Some(condition) = metadata_filter::presence(normalize_meta_presence(input))? {
            conditions.push(condition);
        }
    }

    Ok(conditions)
}

fn normalize_statuses(input: &Value) -> Vec<String> {
    let statuses: Vec<&Value> = match input.get("statuses") {
        None | Some(Value::Null) => Vec::new(),
        Some(value) if coerce::is_array(value) => coerce::array_values(value).unwrap_or_default(),
        Some(value) => vec![value],
    };

    statuses
        .into_iter()
        .filter_map(Value::as_str)
        .filter(|status| STATUSES.contains(status))
        .map(str::to_owned)
        .collect()
}

fn normalize_meta_filters(input: &Value) -> Vec<MetadataFilter> {
    match input.get("meta_filters") {
        Some(value) if coerce::is_array(value) => metadata_filter::normalize(value),
        _ => Vec::new(),
    }
}

fn normalize_meta_presence(input: &Value) -> Option<&str> {
    input
        .get("meta_presence")
        .and_then(Value::as_str)
        .filter(|presence| ["any", "none"].contains(presence))
}

fn input_value(input: &Value, key: &str) -> Value {
    input.get(key).cloned().unwrap_or(Value::Null)
}

fn scalar_trimmed(value: Option<&Value>) -> String {
    value
        .and_then(coerce::scalar_string)
        .map(|text| coerce::trim(&text).to_owned())
        .unwrap_or_default()
}
