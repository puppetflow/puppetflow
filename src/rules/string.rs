use laravel::validation::{Field, InputValue, RuleError, ValidationRule};

/// PHP's `string` rule on a field that isn't `nullable`: a blank or `null` value is not a string,
/// rather than a missing one.
pub struct PhpString;

impl ValidationRule for PhpString {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        match field.value {
            Some(InputValue::Null) => Err(field.reject("The :attribute field must be a string.")),
            _ => Ok(()),
        }
    }

    fn implicit(&self) -> bool {
        true
    }
}

/// PHP's `string` rule on an untyped field: anything given that isn't a string fails, `null`
/// included.
pub struct PhpStringValue;

impl ValidationRule for PhpStringValue {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        match field.value {
            None | Some(InputValue::String(_)) => Ok(()),
            Some(_) => Err(field.reject("The :attribute field must be a string.")),
        }
    }

    fn implicit(&self) -> bool {
        true
    }
}

/// PHP's `nullable|string` on an untyped field.
pub struct PhpNullableString;

impl ValidationRule for PhpNullableString {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        match field.value {
            None | Some(InputValue::Null | InputValue::String(_)) => Ok(()),
            Some(_) => Err(field.reject("The :attribute field must be a string.")),
        }
    }
}
