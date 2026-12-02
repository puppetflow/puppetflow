use laravel::db::{self, Condition, Driver, Expr};

/// A plain SQL `like`: case-sensitive on PostgreSQL, case-insensitive on SQLite and MySQL.
pub fn like(expression: impl Into<Expr>, pattern: impl Into<String>) -> laravel::Result<Condition> {
    let expression = expression.into();
    Ok(match db::default_connection()?.driver() {
        Driver::Postgres => expression.like_case_sensitive(pattern.into()),
        _ => expression.like(pattern.into()),
    })
}
