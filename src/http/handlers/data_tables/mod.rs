pub mod columns;
pub mod resources;
pub mod rows;
pub mod tables;

use laravel::auth::Authorizable;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::Value;

use crate::http::CurrentWorkspace;
use crate::models::{DataTable, User};
use crate::proprietary::policies::DataTablePolicy;
use crate::services::data_table::rows::ColumnFilter;
use crate::support::{coerce, php_input};

fn current_workspace_id(request: &Request) -> String {
    request
        .extension::<CurrentWorkspace>()
        .map(|workspace| workspace.id.clone())
        .unwrap_or_default()
}

/// Whether the user may change the table of the current workspace, for form request authorization.
async fn can_update_in_workspace(request: &Request, table: &DataTable) -> laravel::Result<bool> {
    let Some(user) = request.user::<User>().await? else {
        return Ok(false);
    };

    Ok(table.workspace_id == current_workspace_id(request) && user.can(DataTablePolicy::update, table).await?)
}

async fn authorize_view(user: &User, workspace_id: &str, table: &DataTable) -> laravel::Result<()> {
    if table.workspace_id != workspace_id {
        return Err(laravel::abort(404));
    }

    user.authorize(DataTablePolicy::view, table).await
}

async fn authorize_update(user: &User, workspace_id: &str, table: &DataTable) -> laravel::Result<()> {
    if table.workspace_id != workspace_id {
        return Err(laravel::abort(404));
    }

    user.authorize(DataTablePolicy::update, table).await
}

/// The query string as PHP reads it, for the rules that depend on how a parameter is shaped.
fn query_input(request: &Request) -> Value {
    php_input::query(request.uri().query())
}

/// `$request->integer('per_page', 50)` clamped to 1..=100: a blank value counts as 0.
fn per_page(input: &Value) -> u64 {
    let value = match input.get("per_page") {
        None => 50,
        Some(Value::String(raw)) => php_intval(raw),
        Some(Value::Array(items)) => i64::from(!items.is_empty()),
        Some(Value::Object(map)) => i64::from(!map.is_empty()),
        Some(_) => 0,
    };

    u64::try_from(value.clamp(1, 100)).unwrap_or(50)
}

fn php_intval(raw: &str) -> i64 {
    let text = raw.trim_start();
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let digits: String = digits.chars().take_while(char::is_ascii_digit).collect();
    let value = digits
        .parse::<i64>()
        .unwrap_or(if digits.is_empty() { 0 } else { i64::MAX });

    if negative { -value } else { value }
}

/// The query string `filters` with the rules `sometimes|array|max:20`, `filters.*.column_id`
/// `required|string`, `filters.*.operator` `required|string|max:40` and `filters.*.value`
/// `nullable|string|max:2000`, reported in the order PHP reports them.
fn query_filters(input: &Value, errors: &mut InvalidInput) -> Vec<ColumnFilter> {
    let Some(filters) = input.get("filters") else {
        return Vec::new();
    };
    if !coerce::is_array(filters) {
        errors.add("filters", "The filters field must be an array.");
        return Vec::new();
    }
    let entries = coerce::array_entries(filters);
    if entries.len() > 20 {
        errors.add("filters", "The filters field must not have more than 20 items.");
    }

    let field = |entry: &Value, name: &str| entry.get(name).cloned().unwrap_or(Value::Null);
    for (key, entry) in &entries {
        check_filter_field(
            errors,
            &format!("filters.{key}.column_id"),
            &field(entry, "column_id"),
            true,
            None,
        );
    }
    for (key, entry) in &entries {
        check_filter_field(
            errors,
            &format!("filters.{key}.operator"),
            &field(entry, "operator"),
            true,
            Some(40),
        );
    }
    for (key, entry) in &entries {
        check_filter_field(
            errors,
            &format!("filters.{key}.value"),
            &field(entry, "value"),
            false,
            Some(2000),
        );
    }

    entries
        .into_iter()
        .filter_map(|(_, entry)| {
            Some(ColumnFilter {
                column_id: entry.get("column_id")?.as_str()?.to_owned(),
                operator: entry.get("operator")?.as_str()?.to_owned(),
                value: entry.get("value").and_then(Value::as_str).map(str::to_owned),
            })
        })
        .collect()
}

fn check_filter_field(errors: &mut InvalidInput, attribute: &str, value: &Value, required: bool, max: Option<usize>) {
    let size = match value {
        Value::Null => {
            if required {
                errors.add(attribute, format!("The {attribute} field is required."));
            }
            return;
        }
        Value::String(text) => text.chars().count(),
        Value::Array(items) if items.is_empty() && required => {
            errors.add(attribute, format!("The {attribute} field is required."));
            return;
        }
        Value::Object(map) if map.is_empty() && required => {
            errors.add(attribute, format!("The {attribute} field is required."));
            return;
        }
        other => {
            errors.add(attribute, format!("The {attribute} field must be a string."));
            coerce::array_len(other)
        }
    };
    if let Some(max) = max
        && size > max
    {
        let unit = if value.is_string() { "characters" } else { "items" };
        let verb = if value.is_string() {
            "be greater than"
        } else {
            "have more than"
        };
        errors.add(
            attribute,
            format!("The {attribute} field must not {verb} {max} {unit}."),
        );
    }
}

/// `filters` of a JSON body, validated by the input struct that holds them.
#[laravel::input]
pub struct FilterInput {
    #[validate(required)]
    pub column_id: String,
    #[validate(required, max_length(40))]
    pub operator: String,
    #[validate(max_length(2000))]
    pub value: Option<String>,
}

impl From<FilterInput> for ColumnFilter {
    fn from(filter: FilterInput) -> Self {
        Self {
            column_id: filter.column_id,
            operator: filter.operator,
            value: filter.value,
        }
    }
}
