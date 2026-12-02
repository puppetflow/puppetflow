use laravel::time::Timestamp;
use serde::Serializer;

const FORMAT: &str = "%Y-%m-%dT%H:%M:%S%.6fZ";

/// Serializes like the frontend has always received dates: `2026-10-05T19:30:00.000000Z`.
pub fn php_datetime<S: Serializer>(value: &Timestamp, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&format(value))
}

pub fn php_datetime_option<S: Serializer>(value: &Option<Timestamp>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => php_datetime(value, serializer),
        None => serializer.serialize_none(),
    }
}

pub fn format(value: &Timestamp) -> String {
    value.strftime(FORMAT).to_string()
}
