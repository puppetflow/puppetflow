use laravel::validation::{Field, InputValue, RuleError, ValidationRule};

/// The `boolean` rule without `nullable`: a field sent as `null` is not true or false.
pub struct Boolean;

impl ValidationRule for Boolean {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        match field.value {
            Some(InputValue::Null) => Err(field.reject("The :attribute field must be true or false.")),
            _ => Ok(()),
        }
    }
}
