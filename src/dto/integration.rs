use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::support::coerce;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrationValidationResult {
    pub valid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
}

impl IntegrationValidationResult {
    pub fn success(bot_name: Option<String>, username: Option<String>) -> Self {
        Self {
            valid: true,
            error: None,
            bot_name,
            username,
        }
    }

    pub fn failure(error: impl Into<String>) -> Self {
        Self {
            valid: false,
            error: Some(error.into()),
            bot_name: None,
            username: None,
        }
    }
}

/// An integration config as stored in the encrypted `config` column.
pub trait PersistedIntegrationConfig {
    fn to_array(&self) -> &Map<String, Value>;
}

/// The stored values behind a typed integration config, with lenient readers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct IntegrationConfigValues(Map<String, Value>);

impl IntegrationConfigValues {
    pub fn to_array(&self) -> &Map<String, Value> {
        &self.0
    }

    pub fn into_array(self) -> Map<String, Value> {
        self.0
    }

    pub fn string(&self, key: &str, default: &str) -> String {
        self.nullable_string(key).unwrap_or_else(|| default.to_owned())
    }

    pub fn nullable_string(&self, key: &str) -> Option<String> {
        self.0.get(key).and_then(coerce::scalar_string)
    }

    pub fn int_or_string(&self, key: &str) -> Option<IntOrString> {
        match self.0.get(key)? {
            Value::String(text) => Some(IntOrString::String(text.clone())),
            value => coerce::as_int(value).map(IntOrString::Int),
        }
    }

    pub fn replacing(&self, key: &str, value: impl Into<Value>) -> Self {
        let mut values = self.0.clone();
        values.insert(key.to_owned(), value.into());

        Self(values)
    }

    pub fn merging(&self, values: Map<String, Value>) -> Self {
        let mut merged = self.0.clone();
        merged.extend(values);

        Self(merged)
    }
}

impl From<Map<String, Value>> for IntegrationConfigValues {
    fn from(values: Map<String, Value>) -> Self {
        Self(values)
    }
}

impl From<Value> for IntegrationConfigValues {
    fn from(value: Value) -> Self {
        match value {
            Value::Object(values) => Self(values),
            _ => Self::default(),
        }
    }
}

impl From<&Value> for IntegrationConfigValues {
    fn from(value: &Value) -> Self {
        Self::from(value.clone())
    }
}

impl From<Option<Value>> for IntegrationConfigValues {
    fn from(value: Option<Value>) -> Self {
        value.map(Self::from).unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum IntOrString {
    Int(i64),
    String(String),
}

impl std::fmt::Display for IntOrString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Int(value) => write!(f, "{value}"),
            Self::String(value) => f.write_str(value),
        }
    }
}

impl From<IntOrString> for Value {
    fn from(value: IntOrString) -> Self {
        match value {
            IntOrString::Int(value) => value.into(),
            IntOrString::String(value) => value.into(),
        }
    }
}

/// Declares a typed integration config over [`IntegrationConfigValues`].
macro_rules! integration_config {
    ($(#[$meta:meta])* pub struct $name:ident;) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Default, PartialEq, ::serde::Serialize, ::serde::Deserialize)]
        #[serde(transparent)]
        pub struct $name($crate::dto::integration::IntegrationConfigValues);

        impl $name {
            pub fn from_array(values: impl Into<$crate::dto::integration::IntegrationConfigValues>) -> Self {
                Self(values.into())
            }

            pub fn into_array(self) -> ::serde_json::Map<String, ::serde_json::Value> {
                self.0.into_array()
            }

            pub fn into_value(self) -> ::serde_json::Value {
                ::serde_json::Value::Object(self.0.into_array())
            }
        }

        impl $crate::dto::integration::PersistedIntegrationConfig for $name {
            fn to_array(&self) -> &::serde_json::Map<String, ::serde_json::Value> {
                self.0.to_array()
            }
        }
    };
}

pub(crate) use integration_config;

integration_config! {
    pub struct MessengerConfig;
}

impl MessengerConfig {
    pub fn token(&self) -> String {
        self.0.string("token", "")
    }
}
