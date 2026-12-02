use laravel::validation::{Field, InputValue, RuleError, ValidationRule};

/// PHP's `distinct` on a wildcard attribute such as `items.*` or `items.*.key`: each repeated value
/// fails under its own `items.N` or `items.N.key` key, compared with the same field of every item
/// in the innermost list.
pub struct DistinctItem;

impl ValidationRule for DistinctItem {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(value) = field.value else {
            return Ok(());
        };
        let segments: Vec<&str> = field.name.split('.').collect();
        let Some(index) = segments
            .iter()
            .rposition(|segment| segment.parse::<usize>().is_ok())
            .filter(|index| *index > 0)
        else {
            return Ok(());
        };
        let Some(InputValue::Array(items)) = lookup(field.input.get(segments[0]), &segments[1..index]) else {
            return Ok(());
        };
        let suffix = &segments[index + 1..];
        let duplicates = items
            .iter()
            .filter(|item| lookup(Some(item), suffix) == Some(value))
            .count();
        if duplicates > 1 {
            Err(field.reject(format!("The {} field has a duplicate value.", field.name)))
        } else {
            Ok(())
        }
    }
}

fn lookup<'a>(mut value: Option<&'a InputValue>, segments: &[&str]) -> Option<&'a InputValue> {
    for segment in segments {
        value = match value? {
            InputValue::Array(items) => segment.parse::<usize>().ok().and_then(|index| items.get(index)),
            InputValue::Object(object) => object.get(*segment),
            _ => None,
        };
    }
    value
}
