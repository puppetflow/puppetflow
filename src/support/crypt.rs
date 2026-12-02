use std::borrow::Cow;
use std::fmt;
use std::ops::Deref;

use laravel::crypt;
use laravel::db::{AnyRow, Decode, Nullable, Value};

/// An encrypted column that still reads rows written before encryption was introduced.
///
/// A `String` decrypts as its text and a `serde_json::Value` as JSON. A value that doesn't decrypt
/// is returned as stored, and a JSON value that doesn't decrypt falls back to the stored JSON, or
/// to an empty object. With `ENVELOPE`, the ciphertext is itself stored as a JSON string, and
/// stored JSON objects are read as plain values.
#[derive(Clone)]
pub struct SafeEncrypted<T, const ENVELOPE: bool = false> {
    value: T,
    payload: String,
}

pub trait SafePlain: Clone + Send + Sync + Sized + 'static {
    fn to_plaintext(&self) -> laravel::Result<String>;

    fn from_plaintext(plaintext: &str) -> Self;

    fn from_unencrypted(stored: &str, envelope: bool) -> Option<Self>;
}

impl SafePlain for String {
    fn to_plaintext(&self) -> laravel::Result<String> {
        Ok(self.clone())
    }

    fn from_plaintext(plaintext: &str) -> Self {
        plaintext.to_owned()
    }

    fn from_unencrypted(stored: &str, envelope: bool) -> Option<Self> {
        (!envelope).then(|| stored.to_owned())
    }
}

impl SafePlain for serde_json::Value {
    fn to_plaintext(&self) -> laravel::Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    fn from_plaintext(plaintext: &str) -> Self {
        serde_json::from_str(plaintext).unwrap_or_else(|_| empty_array())
    }

    fn from_unencrypted(stored: &str, envelope: bool) -> Option<Self> {
        if envelope {
            return None;
        }

        Some(
            serde_json::from_str::<serde_json::Value>(stored)
                .ok()
                .filter(is_array_like)
                .unwrap_or_else(empty_array),
        )
    }
}

impl<T: SafePlain, const ENVELOPE: bool> SafeEncrypted<T, ENVELOPE> {
    pub fn new(value: T) -> laravel::Result<Self> {
        let ciphertext = crypt::encrypt_string(&value.to_plaintext()?)?;
        let payload = if ENVELOPE {
            serde_json::to_string(&ciphertext)?
        } else {
            ciphertext
        };

        Ok(Self { value, payload })
    }

    pub fn into_inner(self) -> T {
        self.value
    }

    fn read(stored: String) -> laravel::Result<Self> {
        let mut ciphertext = stored.clone();

        if ENVELOPE {
            match serde_json::from_str::<serde_json::Value>(&stored) {
                Ok(serde_json::Value::String(inner)) => ciphertext = inner,
                Ok(decoded) if is_array_like(&decoded) => {
                    let value = T::from_plaintext(&decoded.to_string());
                    return Ok(Self { value, payload: stored });
                }
                _ => {}
            }
        }

        let value = match crypt::decrypt_string(&ciphertext) {
            Ok(plaintext) => T::from_plaintext(&plaintext),
            Err(error) => T::from_unencrypted(&stored, ENVELOPE).ok_or(error)?,
        };

        Ok(Self { value, payload: stored })
    }
}

impl<T, const ENVELOPE: bool> Deref for SafeEncrypted<T, ENVELOPE> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T, const ENVELOPE: bool> fmt::Debug for SafeEncrypted<T, ENVELOPE> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SafeEncrypted([redacted])")
    }
}

impl<T: SafePlain, const ENVELOPE: bool> Decode for SafeEncrypted<T, ENVELOPE> {
    fn decode(row: &AnyRow, index: usize) -> laravel::Result<Self> {
        let stored = match String::decode(row, index) {
            Ok(stored) => stored,
            Err(error) if ENVELOPE => serde_json::Value::decode(row, index)
                .map(|stored| stored.to_string())
                .map_err(|_| error)?,
            Err(error) => return Err(error),
        };

        Self::read(stored)
    }
}

impl<T, const ENVELOPE: bool> Nullable for SafeEncrypted<T, ENVELOPE> {
    fn null() -> Value<'static> {
        if ENVELOPE { Value::Json(None) } else { Value::Text(None) }
    }
}

impl<T, const ENVELOPE: bool> From<SafeEncrypted<T, ENVELOPE>> for Value<'_> {
    fn from(value: SafeEncrypted<T, ENVELOPE>) -> Self {
        if ENVELOPE {
            return envelope_value(&value.payload);
        }

        Self::Text(Some(Cow::Owned(value.payload)))
    }
}

impl<'a, T, const ENVELOPE: bool> From<&'a SafeEncrypted<T, ENVELOPE>> for Value<'a> {
    fn from(value: &'a SafeEncrypted<T, ENVELOPE>) -> Self {
        if ENVELOPE {
            return envelope_value(&value.payload);
        }

        Self::Text(Some(Cow::Borrowed(&value.payload)))
    }
}

/// Bound as JSON so it fits both `json` columns and, through PostgreSQL's assignment cast, `text` ones.
fn envelope_value(payload: &str) -> Value<'static> {
    Value::json(
        serde_json::from_str::<serde_json::Value>(payload)
            .unwrap_or_else(|_| serde_json::Value::String(payload.to_owned())),
    )
}

fn is_array_like(value: &serde_json::Value) -> bool {
    value.is_object() || value.is_array()
}

fn empty_array() -> serde_json::Value {
    serde_json::Value::Array(Vec::new())
}
