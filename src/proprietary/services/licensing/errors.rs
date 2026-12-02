// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

const DEFINITIVE_REJECTION_CODES: [&str; 2] = ["license_inactive", "license_instance_inactive"];

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct LicenseServerError {
    pub message: String,
    pub status_code: Option<u16>,
    pub error_code: Option<String>,
}

impl LicenseServerError {
    /// The server released the instance or suspended the license, as opposed to a transient failure.
    pub fn is_definitive_rejection(&self) -> bool {
        self.status_code == Some(403)
            && self
                .error_code
                .as_deref()
                .is_some_and(|code| DEFINITIVE_REJECTION_CODES.contains(&code))
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct LicenseRuntimeLocked(pub String);
