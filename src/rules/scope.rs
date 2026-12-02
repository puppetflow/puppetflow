use laravel::validation::{Field, RuleError, ValidationRule};

use crate::proprietary::services::feature_flags;

/// PHP's `in:` + `allowedScopes()`, declared on the field so that it runs even when another field
/// fails to decode.
pub struct AllowedScope(pub &'static str);

impl AllowedScope {
    pub const fn owner() -> Self {
        Self("owner")
    }

    pub const fn user() -> Self {
        Self("user")
    }
}

impl ValidationRule for AllowedScope {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(value) = field.value else {
            return Ok(());
        };
        let scopes = feature_flags::allowed_scopes(self.0).await.map_err(RuleError::Failed)?;
        let allowed = value
            .as_str()
            .is_some_and(|value| scopes.iter().any(|scope| scope == value));
        if allowed {
            Ok(())
        } else {
            Err(field.reject("The selected :attribute is invalid."))
        }
    }
}
