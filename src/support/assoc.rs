//! Serializers for key-value data that the frontend has always received with empty maps as `[]`.

use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Serialize, Serializer};
use serde_json::Value;

/// Serializes a map, or `[]` when it's empty.
pub fn serialize<'a, M, K, V, S>(map: &'a M, serializer: S) -> Result<S::Ok, S::Error>
where
    &'a M: IntoIterator<Item = (&'a K, &'a V)>,
    K: Serialize + 'a,
    V: Serialize + 'a,
    S: Serializer,
{
    let mut entries = map.into_iter().peekable();
    if entries.peek().is_none() {
        return serializer.serialize_seq(Some(0))?.end();
    }

    serializer.collect_map(entries)
}

/// Serializes a JSON value with every empty object, at any depth, written as `[]`.
pub fn serialize_value<S: Serializer>(value: &Value, serializer: S) -> Result<S::Ok, S::Error> {
    Assoc(value).serialize(serializer)
}

pub fn serialize_value_option<S: Serializer>(value: &Option<Value>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => serialize_value(value, serializer),
        None => serializer.serialize_none(),
    }
}

/// The value as decoding it into PHP arrays and encoding it back leaves it: empty objects, and
/// objects keyed `0..n` in order, become lists.
pub fn php_roundtrip(value: Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.into_iter().map(php_roundtrip).collect()),
        Value::Object(map) => {
            let is_list = map.keys().enumerate().all(|(index, key)| *key == index.to_string());
            if is_list {
                Value::Array(map.into_iter().map(|(_, item)| php_roundtrip(item)).collect())
            } else {
                Value::Object(map.into_iter().map(|(key, item)| (key, php_roundtrip(item))).collect())
            }
        }
        scalar => scalar,
    }
}

/// A JSON value that serializes as [`php_roundtrip`] would leave it, without copying it.
pub struct PhpArray<'a>(pub &'a Value);

impl Serialize for PhpArray<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Value::Array(items) => serializer.collect_seq(items.iter().map(PhpArray)),
            Value::Object(map) if map.keys().enumerate().all(|(index, key)| *key == index.to_string()) => {
                serializer.collect_seq(map.values().map(PhpArray))
            }
            Value::Object(map) => serializer.collect_map(map.iter().map(|(key, item)| (key, PhpArray(item)))),
            scalar => scalar.serialize(serializer),
        }
    }
}

/// A JSON value that serializes empty objects as `[]`.
pub struct Assoc<'a>(pub &'a Value);

impl Serialize for Assoc<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Value::Array(items) => {
                let mut seq = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(&Assoc(item))?;
                }
                seq.end()
            }
            Value::Object(map) if map.is_empty() => serializer.serialize_seq(Some(0))?.end(),
            Value::Object(map) => {
                let mut object = serializer.serialize_map(Some(map.len()))?;
                for (key, item) in map {
                    object.serialize_entry(key, &Assoc(item))?;
                }
                object.end()
            }
            scalar => scalar.serialize(serializer),
        }
    }
}
