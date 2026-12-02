// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::console::{Console, command};

use crate::proprietary::services::feature_flags;

/// Synchronize stale resources with current entitlements.
#[command("entitlements:sync-stale", verbatim_doc_comment)]
pub async fn sync_stale(console: &mut Console) -> laravel::Result<()> {
    for (resource, state) in feature_flags::sync_stale_states().await? {
        let status = if state.stale { "stale" } else { "fresh" };
        let enabled = if state.enabled { "enabled" } else { "disabled" };
        console.line(format!("{resource}: {status} ({enabled}), updated {}", state.updated));
    }

    Ok(())
}
