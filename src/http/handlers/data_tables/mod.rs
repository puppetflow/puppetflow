pub mod columns;
pub mod resources;
pub mod rows;
pub mod tables;

use laravel::auth::Authorizable;
use laravel::prelude::*;
use laravel::validation::InvalidInput;

use crate::http::CurrentWorkspace;
use crate::models::{DataTable, User};
use crate::proprietary::policies::DataTablePolicy;
use crate::services::data_table::rows::ColumnFilter;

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

/// The `per_page` query parameter as PHP's `$request->integer('per_page', 50)`, clamped to 1..=100.
fn per_page(raw: Option<&str>) -> u64 {
    let value = raw.map_or(50, php_intval);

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

/// One `filters[n]` entry of a query string, checked by [`checked_filters`].
#[laravel::input]
pub struct FilterQuery {
    pub column_id: Option<String>,
    pub operator: Option<String>,
    pub value: Option<String>,
}

/// The query string filters with the rules of PHP's `filters.*` validation.
fn checked_filters(filters: Vec<FilterQuery>, errors: &mut InvalidInput) -> Vec<ColumnFilter> {
    if filters.len() > 20 {
        errors.add("filters", "The filters field must not have more than 20 items.");
    }

    let mut checked = Vec::with_capacity(filters.len());
    for (index, filter) in filters.into_iter().enumerate() {
        let column_id = filter.column_id.filter(|value| !value.is_empty());
        let operator = filter.operator.filter(|value| !value.is_empty());
        if column_id.is_none() {
            errors.add(
                format!("filters.{index}.column_id"),
                format!("The filters.{index}.column_id field is required."),
            );
        }
        match &operator {
            None => {
                errors.add(
                    format!("filters.{index}.operator"),
                    format!("The filters.{index}.operator field is required."),
                );
            }
            Some(operator) if operator.chars().count() > 40 => {
                errors.add(
                    format!("filters.{index}.operator"),
                    format!("The filters.{index}.operator field must not be greater than 40 characters."),
                );
            }
            Some(_) => {}
        }
        if filter.value.as_ref().is_some_and(|value| value.chars().count() > 2000) {
            errors.add(
                format!("filters.{index}.value"),
                format!("The filters.{index}.value field must not be greater than 2000 characters."),
            );
        }

        if let (Some(column_id), Some(operator)) = (column_id, operator) {
            checked.push(ColumnFilter {
                column_id,
                operator,
                value: filter.value,
            });
        }
    }

    checked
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
