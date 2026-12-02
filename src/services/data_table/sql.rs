use std::collections::HashMap;

use laravel::db::sqlx::{AssertSqlSafe, Row, TypeInfo, ValueRef};
use laravel::db::{self, AnyQuery, AnyRow, Value as DbValue};
use laravel::time::Timestamp;

use crate::services::data_table::dialect::identifier;

/// SQL written at run time against a physical data table, with `?` placeholders that
/// [`Sql::query`] numbers for PostgreSQL.
#[derive(Clone, Debug, Default)]
pub struct Sql {
    text: String,
    bindings: Vec<DbValue<'static>>,
}

impl Sql {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            bindings: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn push(&mut self, text: &str) -> &mut Self {
        self.text.push_str(text);
        self
    }

    pub fn bind(&mut self, value: DbValue<'static>) -> &mut Self {
        self.text.push('?');
        self.bindings.push(value);
        self
    }

    pub fn append(&mut self, other: Sql) -> &mut Self {
        self.text.push_str(&other.text);
        self.bindings.extend(other.bindings);
        self
    }

    /// Joins conditions with `AND` or `OR`, each in parentheses.
    pub fn join(conditions: Vec<Sql>, separator: &str) -> Sql {
        let mut joined = Sql::default();
        for (index, condition) in conditions.into_iter().enumerate() {
            if index > 0 {
                joined.push(separator);
            }
            joined.push("(").append(condition).push(")");
        }

        joined
    }

    pub fn query(self) -> laravel::Result<AnyQuery<'static>> {
        let connection = db::default_connection()?;
        let text = if connection.driver() == db::Driver::Postgres {
            numbered(&self.text)
        } else {
            self.text
        };

        let mut query = connection.query(AssertSqlSafe(text));
        for binding in self.bindings {
            query = query.bind(binding);
        }

        Ok(query)
    }
}

/// One stored value of a physical row, as the database returned it.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Null,
    Integer(i64),
    Float(f64),
    Boolean(bool),
    Text(String),
    Timestamp(Timestamp),
}

/// A physical row by column name.
#[derive(Clone, Debug, Default)]
pub struct PhysicalRow(pub HashMap<String, Cell>);

impl PhysicalRow {
    pub fn read(row: &AnyRow) -> laravel::Result<Self> {
        let mut cells = HashMap::new();
        for (index, name) in row.column_names().into_iter().enumerate() {
            cells.insert(name.to_owned(), cell(row, index)?);
        }

        Ok(Self(cells))
    }

    pub fn get(&self, column: &str) -> &Cell {
        self.0.get(column).unwrap_or(&Cell::Null)
    }

    pub fn id(&self) -> Option<i64> {
        match self.get("id") {
            Cell::Integer(id) => Some(*id),
            Cell::Text(id) if !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()) => id.parse().ok(),
            _ => None,
        }
    }
}

pub fn quoted(column: &str) -> laravel::Result<String> {
    identifier(column)
}

fn cell(row: &AnyRow, index: usize) -> laravel::Result<Cell> {
    let (is_null, kind) = match row {
        AnyRow::Postgres(native) => {
            let raw = native.try_get_raw(index)?;
            (raw.is_null(), raw.type_info().name().to_owned())
        }
        AnyRow::Sqlite(native) => {
            let raw = native.try_get_raw(index)?;
            (raw.is_null(), raw.type_info().name().to_owned())
        }
        #[allow(unreachable_patterns)]
        _ => (false, String::new()),
    };
    if is_null {
        return Ok(Cell::Null);
    }

    Ok(match kind.as_str() {
        "BOOL" | "BOOLEAN" => Cell::Boolean(row.try_get(index)?),
        "INT2" | "INT4" | "INT8" | "INTEGER" | "BIGINT" => Cell::Integer(row.try_get(index)?),
        "FLOAT4" | "FLOAT8" | "REAL" | "DOUBLE" => Cell::Float(row.try_get(index)?),
        "TIMESTAMPTZ" | "TIMESTAMP" => Cell::Timestamp(row.try_get(index)?),
        "BLOB" => Cell::Text(String::from_utf8_lossy(&row.try_get::<Vec<u8>>(index)?).into_owned()),
        _ => Cell::Text(row.try_get(index)?),
    })
}

fn numbered(text: &str) -> String {
    let mut numbered = String::with_capacity(text.len() + 16);
    let mut position = 0;
    for character in text.chars() {
        if character == '?' {
            position += 1;
            numbered.push('$');
            numbered.push_str(&position.to_string());
        } else {
            numbered.push(character);
        }
    }

    numbered
}
