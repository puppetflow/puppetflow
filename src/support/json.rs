use laravel::time::Timestamp;
use serde::Serializer;
use serde_json::{Map, Value};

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

/// Inserts `key` right after `after`, where the column sits in the table, or last without `after`.
pub fn insert_after(map: &mut Map<String, Value>, after: &str, key: &str, value: Value) {
    let index = map.keys().position(|existing| existing == after).map_or(map.len(), |index| index + 1);
    map.shift_insert(index, key.to_owned(), value);
}
