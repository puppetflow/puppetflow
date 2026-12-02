mod inspire;
mod mailbox;
mod runs;
mod safe_mode;
mod storage;
mod variables;

use laravel::prelude::*;
use laravel::schedule::{self, Schedule};

use crate::models::McpBrokerAuthorizationCode;

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule
        .command("triggers:run-scheduled")
        .every_minute()
        .without_overlapping_for(10.minutes())
        .on_one_runner();
    schedule
        .command("mailbox:maintain")
        .every_minute()
        .without_overlapping()
        .on_one_runner();
    schedule
        .command("storage:cleanup-pending")
        .every_minute()
        .without_overlapping()
        .on_one_runner();
    schedule
        .command("runs:reconcile-stale")
        .every_minute()
        .without_overlapping()
        .on_one_runner();
    schedule.command("entitlements:sync-stale").hourly().on_one_runner();
    schedule
        .call(prune_mcp_broker_authorization_codes)
        .name("mcp-broker:prune-authorization-codes")
        .hourly()
        .on_one_runner();
    schedule.command("license:ping").daily().on_one_runner();
}

async fn prune_mcp_broker_authorization_codes() -> laravel::Result<()> {
    McpBrokerAuthorizationCode::query()
        .filter(McpBrokerAuthorizationCode::expires_at.le(laravel::now().timestamp()))
        .delete()
        .await?;

    Ok(())
}

/// The integer value of an option the way PHP casts a numeric string, or `None` when it isn't numeric.
pub(crate) fn numeric_option(value: &str) -> Option<i64> {
    let value = value.trim_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);
    let unsigned = value.strip_prefix(['+', '-']).unwrap_or(value);
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(index) => (&unsigned[..index], Some(&unsigned[index + 1..])),
        None => (unsigned, None),
    };
    let digits = mantissa.replacen('.', "", 1);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if let Some(exponent) = exponent {
        let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        if exponent.is_empty() || !exponent.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
    }

    match value.parse::<i64>() {
        Ok(number) => Some(number),
        Err(_) => value.parse::<f64>().ok().map(|number| number as i64),
    }
}
