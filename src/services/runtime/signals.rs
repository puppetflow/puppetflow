use laravel::db;
use laravel::model::update;
use laravel::str::Uuid;

use crate::models::FlowRun;

/// The outcome of a human validation signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalResult {
    Accepted,
    Inactive,
    NotWaiting,
    Pending,
    Stale,
    Continued,
}

impl SignalResult {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Inactive => "inactive",
            Self::NotWaiting => "not_waiting",
            Self::Pending => "pending",
            Self::Stale => "stale",
            Self::Continued => "continued",
        }
    }
}

/// The runtime starts waiting for a human to validate `wait_id`.
pub async fn declare_waiting(
    run_id: i64,
    wait_id: Uuid,
    validation_message: Option<String>,
) -> laravel::Result<SignalResult> {
    db::transaction_with_attempts(3, async |_| {
        let Some(mut locked) = lock_run(run_id).await? else {
            return Ok(SignalResult::Inactive);
        };
        if locked.status != "running" {
            return Ok(SignalResult::Inactive);
        }

        if let Some(current) = locked.runtime_wait_id {
            return Ok(if current == wait_id {
                SignalResult::Accepted
            } else {
                SignalResult::Stale
            });
        }

        update!(locked {
            runtime_wait_id: Some(wait_id),
            runtime_validation_message: validation_message.clone(),
            runtime_waiting_at: Some(laravel::now().timestamp()),
            runtime_continue_requested_at: None,
            runtime_consumed_wait_id: None,
            runtime_consumed_at: None,
        })
        .await?;

        Ok(SignalResult::Accepted)
    })
    .await
}

/// A user asks the waiting run to continue.
pub async fn request_continuation(run_id: i64, wait_id: Uuid) -> laravel::Result<SignalResult> {
    db::transaction_with_attempts(3, async |_| {
        let Some(mut locked) = lock_run(run_id).await? else {
            return Ok(SignalResult::Inactive);
        };
        if locked.status != "running" {
            return Ok(SignalResult::Inactive);
        }

        let Some(current) = locked.runtime_wait_id else {
            return Ok(if locked.runtime_consumed_wait_id == Some(wait_id) {
                SignalResult::Accepted
            } else {
                SignalResult::NotWaiting
            });
        };
        if current != wait_id {
            return Ok(SignalResult::Stale);
        }
        if locked.runtime_continue_requested_at.is_some() {
            return Ok(SignalResult::Accepted);
        }

        update!(locked {
            runtime_continue_requested_at: Some(laravel::now().timestamp())
        })
        .await?;

        Ok(SignalResult::Accepted)
    })
    .await
}

/// The runtime polls whether the user asked it to continue, consuming the request.
pub async fn consume_continuation(run_id: i64, wait_id: Uuid) -> laravel::Result<SignalResult> {
    db::transaction_with_attempts(3, async |_| {
        let Some(mut locked) = lock_run(run_id).await? else {
            return Ok(SignalResult::Inactive);
        };
        if locked.status != "running" {
            return Ok(SignalResult::Inactive);
        }

        if locked.runtime_wait_id != Some(wait_id) {
            return Ok(if locked.runtime_consumed_wait_id == Some(wait_id) {
                SignalResult::Continued
            } else {
                SignalResult::Stale
            });
        }
        if locked.runtime_continue_requested_at.is_none() {
            return Ok(SignalResult::Pending);
        }

        update!(locked {
            runtime_wait_id: None,
            runtime_validation_message: None::<String>,
            runtime_waiting_at: None,
            runtime_continue_requested_at: None,
            runtime_consumed_wait_id: Some(wait_id),
            runtime_consumed_at: Some(laravel::now().timestamp()),
        })
        .await?;

        Ok(SignalResult::Continued)
    })
    .await
}

/// The runtime stops waiting for `wait_id`; returns whether it was the current wait.
pub async fn clear_waiting(run_id: i64, wait_id: Uuid) -> laravel::Result<bool> {
    db::transaction_with_attempts(3, async |_| {
        let Some(mut locked) = lock_run(run_id).await? else {
            return Ok(false);
        };
        if locked.runtime_wait_id != Some(wait_id) {
            return Ok(false);
        }

        update!(locked {
            runtime_wait_id: None,
            runtime_validation_message: None::<String>,
            runtime_waiting_at: None,
            runtime_continue_requested_at: None,
        })
        .await?;

        Ok(true)
    })
    .await
}

/// Forgets any validation wait of a run that stopped.
pub async fn expire_waiting(run_id: i64) -> laravel::Result<()> {
    update!(FlowRun::query()
        .filter(FlowRun::id.eq(run_id))
        .filter(!FlowRun::runtime_wait_id.is_null() | !FlowRun::runtime_consumed_wait_id.is_null()) {
        runtime_wait_id: None,
        runtime_validation_message: None::<String>,
        runtime_waiting_at: None,
        runtime_continue_requested_at: None,
        runtime_consumed_wait_id: None,
        runtime_consumed_at: None,
    })
    .await?;

    Ok(())
}

async fn lock_run(run_id: i64) -> laravel::Result<Option<FlowRun>> {
    FlowRun::query()
        .filter(FlowRun::id.eq(run_id))
        .lock_for_update()
        .first()
        .await
}
