use laravel::validation::{Field, InputValue, RuleError, ValidationRule};
use serde_json::Value;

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

/// PHP's `boolean` rule on an untyped field, so that its error keeps the field's place among the
/// other fields' errors.
pub struct PhpBoolean;

impl ValidationRule for PhpBoolean {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let accepted = match field.value {
            None | Some(InputValue::Null | InputValue::Bool(_)) => true,
            Some(InputValue::Number(number)) => matches!(number.as_i64(), Some(0 | 1)),
            Some(InputValue::String(text)) => matches!(text.as_str(), "0" | "1"),
            Some(_) => false,
        };
        if accepted {
            Ok(())
        } else {
            Err(field.reject("The :attribute field must be true or false."))
        }
    }
}

/// The boolean that a value passing [`PhpBoolean`] stands for.
pub fn php_bool(value: &Value) -> bool {
    match value {
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_i64() == Some(1),
        Value::String(text) => text == "1",
        _ => false,
    }
}
