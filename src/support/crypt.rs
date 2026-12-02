use std::borrow::Cow;
use std::fmt;
use std::ops::Deref;

use laravel::crypt;
use laravel::db::{AnyRow, Decode, Nullable, Value};

use crate::support::json::php_encode;

/// An encrypted column that still reads rows written before encryption was introduced.
///
/// A `String` decrypts as its text and a `serde_json::Value` as JSON. A value that doesn't decrypt
/// is returned as stored, and a JSON value that doesn't decrypt falls back to the stored JSON, or
/// to an empty object. With `ENVELOPE`, the ciphertext is itself stored as a JSON string, and
/// stored JSON objects are read as plain values; such a column is written through `JsonText`.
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
        Ok(php_encode(self))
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
            php_encode(&serde_json::Value::String(ciphertext))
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

impl<T, const ENVELOPE: bool> SafeEncrypted<T, ENVELOPE> {
    /// The stored text: the ciphertext, or with `ENVELOPE` the ciphertext as a JSON string.
    pub fn payload(&self) -> &str {
        &self.payload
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
                .map(|stored| php_encode(&stored))
                .map_err(|_| error)?,
            Err(error) => return Err(error),
        };

        Self::read(stored)
    }
}

impl<T> Nullable for SafeEncrypted<T, false> {
    fn null() -> Value<'static> {
        Value::Text(None)
    }
}

impl<T> From<SafeEncrypted<T, false>> for Value<'_> {
    fn from(value: SafeEncrypted<T, false>) -> Self {
        Self::Text(Some(Cow::Owned(value.payload)))
    }
}

impl<'a, T> From<&'a SafeEncrypted<T, false>> for Value<'a> {
    fn from(value: &'a SafeEncrypted<T, false>) -> Self {
        Self::Text(Some(Cow::Borrowed(&value.payload)))
    }
}

fn is_array_like(value: &serde_json::Value) -> bool {
    value.is_object() || value.is_array()
}

fn empty_array() -> serde_json::Value {
    serde_json::Value::Array(Vec::new())
}
