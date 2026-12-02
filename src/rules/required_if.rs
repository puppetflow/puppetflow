use laravel::validation::{Field, InputValue, RuleError, ValidationRule};

/// PHP's `required_if:<other>,true` beside a `boolean` rule on `<other>`: the comparison is PHP's
/// loose `== true`, so any truthy value (such as `"x"`) makes the field required, and the message
/// names the value as given.
pub struct RequiredIfTrue(pub &'static str);

impl ValidationRule for RequiredIfTrue {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(other) = field.input.get(self.0) else {
            return Ok(());
        };
        let shown = match other {
            InputValue::Bool(true) => "true".to_owned(),
            InputValue::String(text) if !text.is_empty() && text != "0" => text.clone(),
            InputValue::Number(number) if number.as_f64().is_some_and(|number| number != 0.0) => number.to_string(),
            InputValue::Array(items) if !items.is_empty() => "Array".to_owned(),
            InputValue::Object(items) if !items.is_empty() => "Array".to_owned(),
            _ => return Ok(()),
        };
        let missing = match field.value {
            None | Some(InputValue::Null) => true,
            Some(InputValue::String(text)) => text.trim().is_empty(),
            Some(InputValue::Array(items)) => items.is_empty(),
            Some(InputValue::Object(items)) => items.is_empty(),
            Some(_) => false,
        };
        if missing {
            Err(field.reject(format!(
                "The :attribute field is required when {} is {shown}.",
                self.0.replace('_', " ")
            )))
        } else {
            Ok(())
        }
    }

    fn implicit(&self) -> bool {
        true
    }
}
