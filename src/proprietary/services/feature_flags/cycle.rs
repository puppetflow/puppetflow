// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::db::{self, col, values};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::FlowRun;
use crate::proprietary::dto::licensing::LicenseFeatureFlagValue;
use crate::proprietary::services::feature_flags::flags::{self, as_int};
use crate::proprietary::services::licensing::{iso8601, verifier};

const TABLE: &str = "run_cycle_usages";

/// Production runs used in the current subscription cycle. A cycle starts at `cycle_epoch` and repeats
/// every `cycle_freq` days; `cycle_runs_limit` caps its production runs (0 means no limit).
#[derive(Clone, Debug, Serialize)]
pub struct RunCycle {
    pub used: i64,
    pub limit: Option<i64>,
    pub exceeded: bool,
    pub starts_at: String,
    pub ends_at: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct RunCycleReservation {
    pub used: i64,
    pub limit: Option<i64>,
    pub exceeded: bool,
    pub reserved: bool,
    pub starts_at: String,
    pub ends_at: String,
}

#[derive(db::FromRow)]
struct Usage {
    id: i64,
    used: i64,
}

/// `None` when no cycle is configured (missing or invalid epoch or frequency).
pub async fn current() -> laravel::Result<Option<RunCycle>> {
    let Some((start, end)) = current_window().await? else {
        return Ok(None);
    };
    let limit = current_limit().await?;
    let used = usage_for_window(start, end).await?;

    Ok(Some(RunCycle {
        used,
        limit,
        exceeded: limit.is_some_and(|limit| used >= limit),
        starts_at: iso8601(&start),
        ends_at: iso8601(&end),
    }))
}

pub async fn quota_exceeded() -> laravel::Result<bool> {
    Ok(current().await?.is_some_and(|cycle| cycle.exceeded))
}

/// Atomically reserves one production run in the current cycle.
pub async fn reserve() -> laravel::Result<Option<RunCycleReservation>> {
    let Some((start, end)) = current_window().await? else {
        return Ok(None);
    };
    let limit = current_limit().await?;

    let reservation = db::transaction_with_attempts(3, async |_| {
        ensure_usage_row(start, end).await?;
        let usage: Usage = db::table(TABLE)
            .filter(col("starts_at").eq(start) & col("ends_at").eq(end))
            .lock_for_update()
            .first()
            .await?
            .ok_or_else(|| laravel::Error::msg("Unable to reserve the current run cycle."))?;

        let mut used = usage.used;
        if limit.is_some_and(|limit| used >= limit) {
            return Ok(RunCycleReservation {
                used,
                limit,
                exceeded: true,
                reserved: false,
                starts_at: iso8601(&start),
                ends_at: iso8601(&end),
            });
        }

        used += 1;
        db::table(TABLE)
            .filter(col("id").eq(usage.id))
            .update(values! { used: used, updated_at: laravel::now().timestamp() })
            .await?;

        Ok(RunCycleReservation {
            used,
            limit,
            exceeded: limit.is_some_and(|limit| used >= limit),
            reserved: true,
            starts_at: iso8601(&start),
            ends_at: iso8601(&end),
        })
    })
    .await?;

    Ok(Some(reservation))
}

/// Releases a cancelled production run from its cycle. The caller holds the run's row lock.
pub async fn release_cancelled_run(run: &FlowRun) -> laravel::Result<bool> {
    let Some(created_at) = run
        .created_at
        .filter(|_| run.status == "cancelled" && run.is_production)
    else {
        return Ok(false);
    };

    let usage: Option<Usage> = db::table(TABLE)
        .filter(col("starts_at").le(created_at) & col("ends_at").gt(created_at))
        .order_by(col("starts_at").desc())
        .lock_for_update()
        .first()
        .await?;
    let Some(usage) = usage.filter(|usage| usage.used > 0) else {
        return Ok(false);
    };

    db::table(TABLE)
        .filter(col("id").eq(usage.id))
        .update(values! { used: usage.used - 1, updated_at: laravel::now().timestamp() })
        .await?;

    Ok(true)
}

async fn current_window() -> laravel::Result<Option<(Timestamp, Timestamp)>> {
    let flags = flags::all().await?;
    let freq = flags.get("cycle_freq").and_then(as_int).unwrap_or(0);
    let raw_epoch = match flags.get("cycle_epoch") {
        Some(LicenseFeatureFlagValue::String(epoch)) => epoch.trim().to_owned(),
        Some(LicenseFeatureFlagValue::Int(epoch)) => epoch.to_string(),
        Some(LicenseFeatureFlagValue::Bool(true)) => "1".to_owned(),
        _ => String::new(),
    };
    if freq <= 0 || raw_epoch.is_empty() {
        return Ok(None);
    }
    let Ok(epoch) = verifier::parse_time(&raw_epoch) else {
        return Ok(None);
    };

    // Floor keeps the window containing now even when the epoch is in the future.
    let seconds = laravel::now().timestamp().as_second() - epoch.as_second();
    let days = seconds as f64 / 86_400.0;
    let elapsed = (days / freq as f64).floor() as i64;

    let start = epoch + (elapsed * freq * 86_400).seconds();
    let end = start + (freq * 86_400).seconds();

    Ok(Some((start, end)))
}

async fn current_limit() -> laravel::Result<Option<i64>> {
    let limit = flags::all()
        .await?
        .get("cycle_runs_limit")
        .and_then(as_int)
        .unwrap_or(0);

    Ok((limit > 0).then_some(limit))
}

async fn usage_for_window(start: Timestamp, end: Timestamp) -> laravel::Result<i64> {
    let window = db::table(TABLE).filter(col("starts_at").eq(start) & col("ends_at").eq(end));
    if let Some(used) = window.value::<i64>("used").await? {
        return Ok(used);
    }

    ensure_usage_row(start, end).await?;

    Ok(window.value::<i64>("used").await?.unwrap_or(0))
}

async fn ensure_usage_row(start: Timestamp, end: Timestamp) -> laravel::Result<()> {
    if db::table(TABLE)
        .filter(col("starts_at").eq(start) & col("ends_at").eq(end))
        .exists()
        .await?
    {
        return Ok(());
    }

    let historical_usage = FlowRun::query()
        .filter(
            FlowRun::created_at.ge(start)
                & FlowRun::created_at.lt(end)
                & FlowRun::is_production.eq(true)
                & FlowRun::status.ne("cancelled"),
        )
        .count()
        .await?;
    let now = laravel::now().timestamp();

    db::table(TABLE)
        .insert_or_ignore([values! {
            starts_at: start,
            ends_at: end,
            used: i64::try_from(historical_usage).unwrap_or(i64::MAX),
            created_at: now,
            updated_at: now,
        }])
        .await?;

    Ok(())
}
