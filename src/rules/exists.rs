use laravel::db::{self, col};
use laravel::validation::{Field, InputValue, RuleError, ValidationRule};

use crate::http::CurrentWorkspace;

/// PHP's `Rule::exists($table, 'id')->where($column, <the route's record>)` on a list item, so that
/// each unknown item fails under its own `items.N` key alongside the other rules' errors.
pub struct ExistsUnderRoute {
    pub table: &'static str,
    pub column: &'static str,
    pub parameter: &'static str,
}

impl ExistsUnderRoute {
    /// A row of `table` whose `flow_id` is the route's `{flow}`.
    pub const fn flow(table: &'static str) -> Self {
        Self {
            table,
            column: "flow_id",
            parameter: "flow",
        }
    }
}

impl ValidationRule for ExistsUnderRoute {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(value) = field.value.and_then(|value| value.as_str()) else {
            return Ok(());
        };
        let request = field.request("exists").map_err(RuleError::Failed)?;
        let parent = request.route(self.parameter).unwrap_or_default().to_owned();
        let exists = db::table(self.table)
            .filter(col("id").eq(value) & col(self.column).eq(parent))
            .exists()
            .await
            .map_err(RuleError::Failed)?;
        if exists {
            Ok(())
        } else {
            Err(field.reject("The selected :attribute is invalid."))
        }
    }
}

/// PHP's `exists:<table>,<column>` on an untyped field.
pub struct ExistsIn {
    pub table: &'static str,
    pub column: &'static str,
}

impl ExistsIn {
    pub const fn id(table: &'static str) -> Self {
        Self { table, column: "id" }
    }
}

impl ValidationRule for ExistsIn {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let value = match field.value {
            None | Some(InputValue::Null) => return Ok(()),
            Some(InputValue::String(value)) => value.clone(),
            Some(InputValue::Number(number)) => number.to_string(),
            Some(_) => return Err(field.reject("The selected :attribute is invalid.")),
        };
        let exists = db::table(self.table)
            .filter(col(self.column).eq(value))
            .exists()
            .await
            .map_err(RuleError::Failed)?;
        if exists {
            Ok(())
        } else {
            Err(field.reject("The selected :attribute is invalid."))
        }
    }
}

/// PHP's `Rule::exists($table, $column)->where('workspace_id', <the session's workspace>)`, run on
/// the raw input so that its error keeps the field's place even when another field is malformed.
pub struct ExistsInWorkspace {
    pub table: &'static str,
    pub column: &'static str,
}

impl ExistsInWorkspace {
    pub const fn id(table: &'static str) -> Self {
        Self { table, column: "id" }
    }
}

impl ValidationRule for ExistsInWorkspace {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let value = match field.value {
            None | Some(InputValue::Null) => return Ok(()),
            Some(InputValue::String(value)) => value.clone(),
            Some(InputValue::Number(number)) => number.to_string(),
            Some(_) => return Err(field.reject("The selected :attribute is invalid.")),
        };
        let request = field.request("exists").map_err(RuleError::Failed)?;
        let workspace_id = request
            .extension::<CurrentWorkspace>()
            .map(|workspace| workspace.id.clone())
            .unwrap_or_default();
        let exists = db::table(self.table)
            .filter(col(self.column).eq(value) & col("workspace_id").eq(workspace_id))
            .exists()
            .await
            .map_err(RuleError::Failed)?;
        if exists {
            Ok(())
        } else {
            Err(field.reject("The selected :attribute is invalid."))
        }
    }
}
