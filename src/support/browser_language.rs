//! A browser language preference as a comma-separated list of BCP 47 tags, such as `fr-FR,fr`.
//! Shared by the instance, workspace and flow levels.

use serde_json::Value;

use crate::support::coerce;

pub const MAX_LENGTH: usize = 64;

/// A comma-separated list of BCP 47 language tags, for `#[validate(max_length(64), regex(..))]`.
pub const PATTERN: &str = r"\A[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*([ \t\n\x0B\x0C\r]*,[ \t\n\x0B\x0C\r]*[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*)*\n?\z";

/// Trims each tag and drops empty entries, or returns `None` when nothing is left.
pub fn normalize(value: Option<&str>) -> Option<String> {
    let tags: Vec<&str> = value?
        .split(',')
        .map(coerce::trim)
        .filter(|tag| !tag.is_empty())
        .collect();

    (!tags.is_empty()).then(|| tags.join(","))
}

pub fn normalize_value(value: &Value) -> Option<String> {
    normalize(value.as_str())
}
