use std::collections::HashMap;

use laravel::cache;
use laravel::db::{self, Driver, col};
use laravel::model::update;
use laravel::prelude::*;

use crate::config::puppetflow::Puppetflow;
use crate::models::{Flow, FlowRun};

/// Assigns the run to a worker queue (`"1"`..`"n"`): the flow's pinned queue, or the least loaded one.
pub async fn assign(run: &mut FlowRun, flow: &Flow) -> laravel::Result<String> {
    let queues_counter = laravel::config().section::<Puppetflow>().queues_counter;

    if let Some(pinned) = flow.queue_index.map(i64::from)
        && pinned >= 1
        && pinned <= queues_counter
    {
        persist(run, pinned).await?;

        return Ok(pinned.to_string());
    }

    if queues_counter == 1 {
        persist(run, 1).await?;

        return Ok("1".to_owned());
    }

    Ok(assign_serialized(run, queues_counter).await?.to_string())
}

/// On PostgreSQL the advisory lock is released at commit, so the next dispatcher always sees the
/// assignment written here; other drivers serialize through a cache mutex around the transaction.
async fn assign_serialized(run: &mut FlowRun, queues_counter: i64) -> laravel::Result<i64> {
    if db::default_connection()?.driver() == Driver::Postgres {
        return db::transaction(async |_| {
            db::query!("SELECT pg_advisory_xact_lock(hashtext('puppetflow:queues'), hashtext('routing'))")
                .statement()
                .await?;
            route(run, queues_counter).await
        })
        .await;
    }

    cache::lock("puppetflow:queues:routing", 10.seconds())?
        .block(10.seconds())
        .get(async || db::transaction(async |_| route(run, queues_counter).await).await)
        .await
}

async fn route(run: &mut FlowRun, queues_counter: i64) -> laravel::Result<i64> {
    let index = least_loaded_queue_index(run.id, queues_counter).await?;
    persist(run, index).await?;

    Ok(index)
}

/// Active runs already assigned to a queue are its backlog. Ties go to the lowest index.
async fn least_loaded_queue_index(run_id: i64, queues_counter: i64) -> laravel::Result<i64> {
    let backlogs: Vec<(i32, i64)> = db::table("flow_runs")
        .filter(col("id").ne(run_id))
        .filter(col("status").is_in(["pending", "running"]))
        .filter(col("queue_index").is_not_null())
        .group_by(["queue_index"])
        .select((col("queue_index"), col("*").count().alias("backlog")))
        .get()
        .await?;
    let backlogs: HashMap<i64, i64> = backlogs
        .into_iter()
        .map(|(index, backlog)| (i64::from(index), backlog))
        .collect();

    let mut best = 1;
    let mut smallest = i64::MAX;
    for index in 1..=queues_counter {
        let backlog = backlogs.get(&index).copied().unwrap_or(0);
        if backlog < smallest {
            smallest = backlog;
            best = index;
        }
    }

    Ok(best)
}

async fn persist(run: &mut FlowRun, index: i64) -> laravel::Result<()> {
    update!(run {
        queue_index: Some(i32::try_from(index).unwrap_or(i32::MAX))
    })
    .await?;

    Ok(())
}
