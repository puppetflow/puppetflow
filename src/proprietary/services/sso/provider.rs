// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use serde_json::{Map, Value, json};

use crate::proprietary::models::IdentityProvider;
use crate::proprietary::services::licensing::iso8601;

pub const SAML: &str = "saml";
pub const LDAP: &str = "ldap";
pub const TYPES: [&str; 2] = [SAML, LDAP];

const PROVISIONING_KEYS: [&str; 2] = ["provisioning_mode", "workspace_ids"];
const SAML_SAFE_KEYS: [&str; 7] = [
    "metadata_url",
    "idp_entity_id",
    "idp_sso_url",
    "email_attribute",
    "first_name_attribute",
    "last_name_attribute",
    "subject_attribute",
];
const LDAP_SAFE_KEYS: [&str; 10] = [
    "host",
    "port",
    "tls_mode",
    "base_dn",
    "bind_dn",
    "login_attribute",
    "user_filter",
    "id_attribute",
    "email_attribute",
    "name_attribute",
];

/// The identity provider of the type, or only one that is enabled and validated when `ready`.
pub async fn provider(kind: &str, ready: bool) -> laravel::Result<Option<IdentityProvider>> {
    let mut query = IdentityProvider::query().filter(IdentityProvider::kind.eq(kind));
    if ready {
        query = query
            .filter(IdentityProvider::is_enabled.eq(true))
            .filter(IdentityProvider::validated_at.is_not_null());
    }

    query.first().await
}

/// Both providers as the admin page shows them, without their secrets.
pub async fn sanitized() -> laravel::Result<Map<String, Value>> {
    let mut providers = Map::new();
    for kind in TYPES {
        providers.insert(kind.to_owned(), sanitize(provider(kind, false).await?.as_ref()));
    }

    Ok(providers)
}

fn sanitize(provider: Option<&IdentityProvider>) -> Value {
    let Some(provider) = provider else {
        return Value::Null;
    };
    let config = provider.config_map();
    let safe_keys: &[&str] = if provider.kind == SAML {
        &SAML_SAFE_KEYS
    } else {
        &LDAP_SAFE_KEYS
    };
    let safe: Map<String, Value> = config
        .iter()
        .filter(|(key, _)| safe_keys.contains(&key.as_str()) || PROVISIONING_KEYS.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let configured = |key: &str| config.get(key).is_some_and(is_filled);

    json!({
        "id": provider.id,
        "type": provider.kind,
        "name": provider.name,
        "is_enabled": provider.is_enabled,
        "jit_enabled": provider.jit_enabled,
        "validated_at": provider.validated_at.as_ref().map(iso8601),
        "config": safe,
        "idp_certificate_configured": configured("idp_certificate"),
        "sp_certificate_configured": configured("sp_certificate"),
        "sp_private_key_configured": configured("sp_private_key"),
        "bind_password_configured": configured("bind_password"),
    })
}

/// Whether PHP's `empty()` would say the value is filled.
pub fn is_filled(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(string) => !string.is_empty() && string != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

impl IdentityProvider {
    pub fn is_ready(&self) -> bool {
        self.is_enabled && self.validated_at.is_some()
    }

    pub fn config_map(&self) -> Map<String, Value> {
        match &*self.config {
            Value::Object(map) => map.clone(),
            _ => Map::new(),
        }
    }

    pub fn config_string(&self, key: &str, default: &str) -> String {
        match self.config.get(key) {
            Some(Value::String(value)) => value.clone(),
            Some(Value::Number(value)) => value.to_string(),
            Some(Value::Bool(true)) => "1".to_owned(),
            Some(Value::Bool(false)) => String::new(),
            _ => default.to_owned(),
        }
    }

    pub fn config_int(&self, key: &str, default: i64) -> i64 {
        match self.config.get(key) {
            Some(Value::Number(value)) => value.as_i64().or_else(|| value.as_f64().map(|value| value as i64)),
            Some(Value::String(value)) => value.trim().parse::<f64>().ok().map(|value| value as i64),
            _ => None,
        }
        .unwrap_or(default)
    }
}
