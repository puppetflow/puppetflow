// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

pub mod checksum;
pub mod client;
pub mod errors;
pub mod file_store;
pub mod guard;
pub mod importer;
pub mod instance_id;
pub mod manager;
pub mod public_key;
pub mod system_identity;
pub mod verifier;

pub use errors::{LicenseRuntimeLocked, LicenseServerError};

use laravel::time::Timestamp;

/// Formats like `2026-10-05T19:30:00+00:00`.
pub fn iso8601(value: &Timestamp) -> String {
    value.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}
