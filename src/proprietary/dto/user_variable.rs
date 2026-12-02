// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::validation::InvalidInput;
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultReferenceInput {
    pub integration_id: String,
    pub provider: String,
    pub vault_id: String,
    pub item_id: String,
    pub field_label: String,
}

impl VaultReferenceInput {
    pub fn from_validated(
        validated: &Map<String, Value>,
        fallback_integration_id: Option<&str>,
    ) -> Result<Self, InvalidInput> {
        let integration_id = match validated.get("vault_integration_id") {
            None | Some(Value::Null) => fallback_integration_id,
            Some(value) => value.as_str(),
        };

        Ok(Self {
            integration_id: required_string(
                integration_id,
                "vault_integration_id",
                "A vault integration must be selected.",
            )?,
            provider: required_string(
                text(validated, "vault_provider"),
                "vault_provider",
                "A vault provider is required.",
            )?,
            vault_id: required_string(
                text(validated, "vault_vault_id"),
                "vault_vault_id",
                "A vault must be selected.",
            )?,
            item_id: required_string(
                text(validated, "vault_item_id"),
                "vault_item_id",
                "A vault item must be selected.",
            )?,
            field_label: required_string(
                text(validated, "vault_field_label"),
                "vault_field_label",
                "A vault field must be selected.",
            )?,
        })
    }

    /// The stored reference, such as `onepassword://vault/item/field`.
    pub fn to_reference(&self) -> String {
        format!(
            "{}://{}/{}/{}",
            self.provider,
            raw_url_encode(&self.vault_id),
            raw_url_encode(&self.item_id),
            raw_url_encode(&self.field_label),
        )
    }
}

fn text<'a>(validated: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    validated.get(key).and_then(Value::as_str)
}

fn required_string(value: Option<&str>, field: &str, message: &str) -> Result<String, InvalidInput> {
    match value {
        Some(value) if !value.is_empty() => Ok(value.to_owned()),
        _ => Err(InvalidInput::new().with(field, message)),
    }
}

/// Percent-encodes everything but ASCII letters, digits and `-_.~`.
fn raw_url_encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}
