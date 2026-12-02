use laravel::validation::{Field, InputValue, RuleError, ValidationRule};

/// PHP's `array` rule on an untyped field: a JSON list or object.
pub struct PhpArray;

impl ValidationRule for PhpArray {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        match field.value {
            None | Some(InputValue::Null | InputValue::Array(_) | InputValue::Object(_)) => Ok(()),
            Some(_) => Err(field.reject("The :attribute field must be an array.")),
        }
    }
}
