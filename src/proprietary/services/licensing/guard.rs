// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use crate::proprietary::services::licensing::errors::LicenseRuntimeLocked;
use crate::proprietary::services::licensing::manager;

/// Fails with [`LicenseRuntimeLocked`] until a usable license is active. `context` names what is locked,
/// `runtime` by default.
pub async fn ensure(context: &str) -> laravel::Result<()> {
    if manager::ensure_usable().await? {
        return Ok(());
    }

    Err(LicenseRuntimeLocked(format!(
        "Puppetflow {context} is locked until a valid license is activated."
    ))
    .into())
}
