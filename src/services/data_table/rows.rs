use std::collections::HashMap;

use laravel::db::{self, Value as DbValue};
use laravel::pagination::{self, Paginator};
use laravel::stream::{BoxStream, StreamExt};
use serde::Deserialize;
use serde_json::{Map, Number, Value};

use crate::enums::DataTableColumnType;
use crate::models::{DataTable, DataTableColumn};
use crate::services::data_table::dialect::{is_postgres, timestamp_value};
use crate::services::data_table::sql::{Cell, PhysicalRow, Sql, quoted};
use crate::services::data_table::validator::{self, invalid};
use crate::services::data_table::{columns_of, time};

const MATCH_TYPES: [&str; 2] = ["allConditions", "anyCondition"];

/// A filter of the data table page: a column ID, an operator and an optional comparison value.
#[derive(Clone, Debug, Deserialize)]
pub struct ColumnFilter {
    pub column_id: String,
    pub operator: String,
    #[serde(default)]
    pub value: Option<String>,
}

/// A filter of flows and the public API: a column name, a condition and an optional value.
#[derive(Clone, Debug, Deserialize)]
pub struct RuntimeFilter {
    #[serde(rename = "keyName")]
    pub key_name: String,
    pub condition: String,
    #[serde(rename = "keyValue", default)]
    pub key_value: Value,
}

/// Rows keyed by column ID, as the data table page shows them.
pub async fn paginate(
    table: &DataTable,
    per_page: u64,
    filters: &[ColumnFilter],
    sort_column: Option<&str>,
    sort_direction: &str,
) -> laravel::Result<Paginator<Value>> {
    let columns = columns_of(table).await?;
    let conditions = column_filters(&columns, filters)?;
    let order = match sort_column {
        Some(column @ ("id" | "created_at" | "updated_at")) => Some(column.to_owned()),
        Some(column_id) => columns
            .iter()
            .find(|column| column.id == column_id)
            .map(|column| column.name.clone()),
        None => None,
    };
    let order = order
        .map(|column| Ok::<_, laravel::Error>(format!("{} {sort_direction}", quoted(&column)?)))
        .transpose()?;

    let page = page_of(table, conditions, order, per_page).await?;

    Ok(page.map(|row| serialize(&columns, &row)))
}

/// Rows keyed by column name, for the public API and MCP.
pub async fn paginate_named(
    table: &DataTable,
    per_page: u64,
    filters: &[RuntimeFilter],
    match_type: &str,
    order_by: Option<&str>,
    direction: &str,
) -> laravel::Result<Paginator<Value>> {
    let columns = columns_of(table).await?;
    let conditions = runtime_conditions(&columns, filters, match_type)?;
    let order = match order_by.filter(|order_by| !order_by.is_empty()) {
        Some(order_by) => {
            let direction = if direction.eq_ignore_ascii_case("desc") {
                "desc"
            } else {
                "asc"
            };
            Some(runtime_order(&columns, order_by, direction)?)
        }
        None => None,
    };

    let page = page_of(table, conditions, order, per_page).await?;

    Ok(page.map(|row| Value::Object(serialize_named(&columns, &row))))
}

/// Counts the rows of every table in a single `UNION ALL` query, by data table ID.
pub async fn count_rows_by_table(tables: &[DataTable]) -> laravel::Result<HashMap<String, i64>> {
    if tables.is_empty() {
        return Ok(HashMap::new());
    }

    let mut sql = Sql::default();
    for (index, table) in tables.iter().enumerate() {
        if index > 0 {
            sql.push(" UNION ALL ");
        }
        sql.push("SELECT CAST(")
            .bind(table.id.clone().into())
            .push(" AS TEXT) AS data_table_id, COUNT(*) AS total FROM ")
            .push(&quoted(&table.physical_name)?);
    }

    let rows = sql.query()?.select().await?;
    rows.iter()
        .map(|row| Ok((row.try_get::<String>("data_table_id")?, row.try_get::<i64>("total")?)))
        .collect()
}

/// Every matching row keyed by column ID, newest first, read one at a time.
pub async fn export_rows(
    table: &DataTable,
    filters: &[ColumnFilter],
    row_ids: Option<&[i64]>,
) -> laravel::Result<BoxStream<'static, laravel::Result<Value>>> {
    let columns = columns_of(table).await?;
    let mut conditions = column_filters(&columns, filters)?;
    if let Some(row_ids) = row_ids {
        conditions.push(ids_condition(row_ids));
    }

    let mut sql = select_from(table)?;
    push_where(&mut sql, conditions, " AND ");
    sql.push(" ORDER BY \"created_at\" DESC, \"id\" ASC");

    let rows = sql
        .query()?
        .cursor()
        .map(move |row| Ok(serialize(&columns, &PhysicalRow::read(&row?)?)));

    Ok(rows.boxed())
}

/// Every row matching public API filters keyed by column ID, newest first, read one at a time.
pub async fn export_rows_named(
    table: &DataTable,
    filters: &[RuntimeFilter],
    match_type: &str,
    row_ids: Option<&[i64]>,
) -> laravel::Result<BoxStream<'static, laravel::Result<Value>>> {
    let columns = columns_of(table).await?;
    let mut conditions = runtime_conditions(&columns, filters, match_type)?;
    if let Some(row_ids) = row_ids {
        conditions.push(ids_condition(row_ids));
    }

    let mut sql = select_from(table)?;
    push_where(&mut sql, conditions, " AND ");
    sql.push(" ORDER BY \"created_at\" DESC, \"id\" ASC");

    let rows = sql
        .query()?
        .cursor()
        .map(move |row| Ok(serialize(&columns, &PhysicalRow::read(&row?)?)));

    Ok(rows.boxed())
}

pub async fn runtime_rows(
    table: &DataTable,
    filters: &[RuntimeFilter],
    match_type: &str,
    limit: Option<i64>,
    order_by: Option<&str>,
    direction: &str,
    offset: i64,
) -> laravel::Result<Vec<Value>> {
    let columns = columns_of(table).await?;
    let conditions = runtime_conditions(&columns, filters, match_type)?;

    let mut sql = select_from(table)?;
    push_where(&mut sql, conditions, " AND ");
    match order_by.filter(|order_by| !order_by.is_empty()) {
        Some(order_by) => {
            let direction = if direction.eq_ignore_ascii_case("asc") {
                "asc"
            } else {
                "desc"
            };
            sql.push(" ORDER BY ")
                .push(&runtime_order(&columns, order_by, direction)?);
        }
        None => {
            sql.push(" ORDER BY \"updated_at\" DESC, \"id\" ASC");
        }
    }
    if let Some(limit) = limit {
        sql.push(&format!(" LIMIT {}", limit.max(1)));
    } else if offset > 0 {
        sql.push(if is_postgres()? { " LIMIT ALL" } else { " LIMIT -1" });
    }
    if offset > 0 {
        sql.push(&format!(" OFFSET {offset}"));
    }

    let rows = sql.query()?.select().await?;
    rows.iter()
        .map(|row| Ok(Value::Object(serialize_named(&columns, &PhysicalRow::read(row)?))))
        .collect()
}

pub async fn runtime_exists(table: &DataTable, filters: &[RuntimeFilter], match_type: &str) -> laravel::Result<bool> {
    assert_filters_present(filters)?;
    let columns = columns_of(table).await?;
    let conditions = runtime_conditions(&columns, filters, match_type)?;

    let mut inner = Sql::new(format!("SELECT 1 FROM {}", quoted(&table.physical_name)?));
    push_where(&mut inner, conditions, " AND ");
    let mut sql = Sql::new("SELECT EXISTS(");
    sql.append(inner).push(") AS present");

    let present = sql.query()?.select_one().await?;

    Ok(match present {
        Some(row) => match PhysicalRow::read(&row)?.get("present") {
            Cell::Boolean(present) => *present,
            Cell::Integer(present) => *present != 0,
            _ => false,
        },
        None => false,
    })
}

#[allow(clippy::too_many_arguments)]
pub async fn runtime_update(
    table: &DataTable,
    filters: &[RuntimeFilter],
    match_type: &str,
    values: &Value,
    dry_run: bool,
    allow_all: bool,
    named_values: bool,
) -> laravel::Result<Vec<Value>> {
    if !allow_all {
        assert_filters_present(filters)?;
    }

    db::transaction_with_attempts(3, async |_| {
        let columns = columns_of(table).await?;
        let conditions = runtime_conditions(&columns, filters, match_type)?;
        let mut sql = select_from(table)?;
        push_where(&mut sql, conditions, " AND ");
        push_lock(&mut sql)?;
        let rows = read_rows(sql).await?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }

        let updates = validate(&columns, values, true, named_values)?;
        if updates.is_empty() {
            return Err(invalid("values", "At least one value is required."));
        }
        let updated_at = laravel::now().timestamp();

        if dry_run {
            let mut states = Vec::with_capacity(rows.len() * 2);
            for before in rows {
                let mut after = before.clone();
                for (name, value) in &updates {
                    after.0.insert(name.clone(), cell_of(value));
                }
                after.0.insert("updated_at".to_owned(), Cell::Timestamp(updated_at));
                states.push(with_state(serialize_named(&columns, &before), "before"));
                states.push(with_state(serialize_named(&columns, &after), "after"));
            }

            return Ok(states);
        }

        let ids = row_ids(&rows)?;
        let postgres = is_postgres()?;
        let mut updated = Vec::new();
        for chunk in ids.chunks(500) {
            let mut sql = Sql::new(format!("UPDATE {} SET ", quoted(&table.physical_name)?));
            for (name, value) in &updates {
                let column = column_named(&columns, name);
                sql.push(&quoted(name)?)
                    .push(" = ")
                    .bind(bind_value(postgres, column, value)?)
                    .push(", ");
            }
            sql.push("\"updated_at\" = ")
                .bind(timestamp_value(postgres, updated_at));
            push_where(&mut sql, vec![ids_condition(chunk)], " AND ");
            sql.query()?.update().await?;

            let mut select = select_from(table)?;
            push_where(&mut select, vec![ids_condition(chunk)], " AND ");
            select.push(" ORDER BY \"id\" ASC");
            for row in read_rows(select).await? {
                updated.push(Value::Object(serialize_named(&columns, &row)));
            }
        }

        Ok(updated)
    })
    .await
}

pub async fn runtime_upsert(
    table: &DataTable,
    filters: &[RuntimeFilter],
    match_type: &str,
    values: &Value,
    dry_run: bool,
    named_values: bool,
) -> laravel::Result<Vec<Value>> {
    assert_filters_present(filters)?;

    db::transaction_with_attempts(3, async |_| {
        DataTable::query()
            .filter(DataTable::id.eq(&table.id))
            .lock_for_update()
            .first_or_fail()
            .await?;

        let columns = columns_of(table).await?;
        let conditions = runtime_conditions(&columns, filters, match_type)?;
        let mut sql = Sql::new(format!("SELECT 1 FROM {}", quoted(&table.physical_name)?));
        push_where(&mut sql, conditions, " AND ");
        sql.push(" LIMIT 1");
        if sql.query()?.select_one().await?.is_some() {
            return runtime_update(table, filters, match_type, values, dry_run, false, named_values).await;
        }

        let normalized = validate(&columns, values, false, named_values)?;
        if dry_run {
            let mut empty = Map::new();
            empty.insert("id".to_owned(), Value::Null);
            for column in &columns {
                empty.insert(column.name.clone(), Value::Null);
            }
            empty.insert("created_at".to_owned(), Value::Null);
            empty.insert("updated_at".to_owned(), Value::Null);

            let now = time::iso8601(laravel::now().timestamp());
            let mut after = Map::new();
            after.insert("id".to_owned(), 0.into());
            after.extend(normalized);
            after.insert("created_at".to_owned(), now.clone().into());
            after.insert("updated_at".to_owned(), now.into());

            return Ok(vec![with_state(empty, "before"), with_state(after, "after")]);
        }

        let row = insert_normalized(table, &columns, &normalized).await?;

        Ok(vec![Value::Object(serialize_named(&columns, &row))])
    })
    .await
}

pub async fn runtime_delete(
    table: &DataTable,
    filters: &[RuntimeFilter],
    match_type: &str,
    dry_run: bool,
) -> laravel::Result<Vec<Value>> {
    assert_filters_present(filters)?;

    db::transaction_with_attempts(3, async |_| {
        let columns = columns_of(table).await?;
        let conditions = runtime_conditions(&columns, filters, match_type)?;
        let mut sql = select_from(table)?;
        push_where(&mut sql, conditions, " AND ");
        push_lock(&mut sql)?;
        let rows = read_rows(sql).await?;
        let before: Vec<Map<String, Value>> = rows.iter().map(|row| serialize_named(&columns, row)).collect();

        if dry_run {
            let mut states = Vec::with_capacity(before.len() * 2);
            for row in before {
                let cleared: Map<String, Value> = row.keys().map(|key| (key.clone(), Value::Null)).collect();
                states.push(with_state(row, "before"));
                states.push(with_state(cleared, "after"));
            }

            return Ok(states);
        }

        if !rows.is_empty() {
            for chunk in row_ids(&rows)?.chunks(500) {
                let mut sql = Sql::new(format!("DELETE FROM {}", quoted(&table.physical_name)?));
                push_where(&mut sql, vec![ids_condition(chunk)], " AND ");
                sql.query()?.delete().await?;
            }
        }

        Ok(before.into_iter().map(Value::Object).collect())
    })
    .await
}

/// Inserts a row from values keyed by column ID, or by name when `named_values`.
pub async fn runtime_insert(table: &DataTable, values: &Value, named_values: bool) -> laravel::Result<Value> {
    let columns = columns_of(table).await?;
    let normalized = validate(&columns, values, false, named_values)?;
    let row = insert_normalized(table, &columns, &normalized).await?;

    Ok(Value::Object(serialize_named(&columns, &row)))
}

pub async fn create_many_named(table: &DataTable, rows: &[Value]) -> laravel::Result<usize> {
    let columns = columns_of(table).await?;
    let normalized = validator::validate_many_named(&columns, rows)?;

    insert_many_normalized(table, &columns, normalized).await
}

/// Inserts a row from values keyed by column ID, returned as the data table page shows it.
pub async fn create(table: &DataTable, values: &Map<String, Value>) -> laravel::Result<Value> {
    let columns = columns_of(table).await?;
    let normalized = validator::validate(&columns, values, false)?;
    let row = insert_normalized(table, &columns, &normalized).await?;

    Ok(serialize(&columns, &row))
}

pub async fn create_many(table: &DataTable, rows: &[Map<String, Value>]) -> laravel::Result<usize> {
    let columns = columns_of(table).await?;
    let normalized = validator::validate_many(&columns, rows)?;

    insert_many_normalized(table, &columns, normalized).await
}

/// Updates one row, failing with a `404` when it doesn't exist.
pub async fn update(table: &DataTable, row_id: i64, values: &Value, named_values: bool) -> laravel::Result<Value> {
    db::transaction_with_attempts(3, async |_| {
        let columns = columns_of(table).await?;
        let mut sql = Sql::new(format!("SELECT 1 FROM {}", quoted(&table.physical_name)?));
        push_where(&mut sql, vec![id_condition(row_id)], " AND ");
        push_lock(&mut sql)?;
        if sql.query()?.select_one().await?.is_none() {
            return Err(laravel::abort(404));
        }

        let updates = validate(&columns, values, true, named_values)?;
        if named_values && updates.is_empty() {
            return Err(invalid("values", "At least one value is required."));
        }

        let postgres = is_postgres()?;
        let mut sql = Sql::new(format!("UPDATE {} SET ", quoted(&table.physical_name)?));
        for (name, value) in &updates {
            let column = column_named(&columns, name);
            sql.push(&quoted(name)?)
                .push(" = ")
                .bind(bind_value(postgres, column, value)?)
                .push(", ");
        }
        sql.push("\"updated_at\" = ")
            .bind(timestamp_value(postgres, laravel::now().timestamp()));
        push_where(&mut sql, vec![id_condition(row_id)], " AND ");
        sql.query()?.update().await?;

        let row = find_raw(table, row_id).await?;
        Ok(if named_values {
            Value::Object(serialize_named(&columns, &row))
        } else {
            serialize(&columns, &row)
        })
    })
    .await
}

/// Deletes one row, failing with a `404` when it doesn't exist.
pub async fn delete(table: &DataTable, row_id: i64) -> laravel::Result<()> {
    let mut sql = Sql::new(format!("DELETE FROM {}", quoted(&table.physical_name)?));
    push_where(&mut sql, vec![id_condition(row_id)], " AND ");
    if sql.query()?.delete().await? == 0 {
        return Err(laravel::abort(404));
    }

    Ok(())
}

pub async fn delete_many(table: &DataTable, row_ids: &[i64]) -> laravel::Result<u64> {
    if row_ids.is_empty() {
        return Ok(0);
    }

    let mut sql = Sql::new(format!("DELETE FROM {}", quoted(&table.physical_name)?));
    push_where(&mut sql, vec![ids_condition(row_ids)], " AND ");

    sql.query()?.delete().await
}

pub async fn find_named(table: &DataTable, row_id: i64) -> laravel::Result<Value> {
    let columns = columns_of(table).await?;
    let row = find_raw(table, row_id).await?;

    Ok(Value::Object(serialize_named(&columns, &row)))
}

/// A row keyed by column ID with the values as stored, as the data table page shows it.
pub fn serialize(columns: &[DataTableColumn], row: &PhysicalRow) -> Value {
    let mut values = Map::new();
    for column in columns {
        values.insert(column.id.clone(), cast(column, row.get(&column.name)));
    }

    serde_json::json!({
        "id": row.id(),
        "values": values,
        "created_at": raw(row.get("created_at")),
        "updated_at": raw(row.get("updated_at")),
    })
}

/// A row keyed by column name, with ISO 8601 date-times.
pub fn serialize_named(columns: &[DataTableColumn], row: &PhysicalRow) -> Map<String, Value> {
    let mut serialized = Map::new();
    serialized.insert("id".to_owned(), raw(row.get("id")));
    for column in columns {
        let value = cast(column, row.get(&column.name));
        let value = if column.kind == DataTableColumnType::Datetime {
            iso_value(row.get(&column.name))
        } else {
            value
        };
        serialized.insert(column.name.clone(), value);
    }
    serialized.insert("created_at".to_owned(), iso_value(row.get("created_at")));
    serialized.insert("updated_at".to_owned(), iso_value(row.get("updated_at")));

    serialized
}

fn validate(
    columns: &[DataTableColumn],
    values: &Value,
    partial: bool,
    named_values: bool,
) -> laravel::Result<Map<String, Value>> {
    if named_values {
        return validator::validate_named(columns, values, partial);
    }

    match values {
        Value::Object(values) => validator::validate(columns, values, partial),
        Value::Array(items) if items.is_empty() => validator::validate(columns, &Map::new(), partial),
        _ => Err(invalid("values", "The row contains unknown or reserved columns.")),
    }
}

async fn page_of(
    table: &DataTable,
    conditions: Vec<Sql>,
    order: Option<String>,
    per_page: u64,
) -> laravel::Result<Paginator<PhysicalRow>> {
    let page = pagination::current_page();

    let mut count = Sql::new(format!(
        "SELECT COUNT(*) AS aggregate FROM {}",
        quoted(&table.physical_name)?
    ));
    push_where(&mut count, conditions.clone(), " AND ");
    let total = match count.query()?.select_one().await? {
        Some(row) => row.try_get::<i64>("aggregate")?,
        None => 0,
    };

    let mut rows = Vec::new();
    if total > 0 {
        let mut sql = select_from(table)?;
        push_where(&mut sql, conditions, " AND ");
        if let Some(order) = order {
            sql.push(" ORDER BY ").push(&order);
        }
        sql.push(&format!(" LIMIT {per_page} OFFSET {}", (page - 1) * per_page));
        rows = read_rows(sql).await?;
    }

    Ok(Paginator::new(
        rows,
        u64::try_from(total).unwrap_or_default(),
        per_page,
        page,
    ))
}

fn column_filters(columns: &[DataTableColumn], filters: &[ColumnFilter]) -> laravel::Result<Vec<Sql>> {
    filters
        .iter()
        .map(|filter| {
            let Some(column) = columns.iter().find(|column| column.id == filter.column_id) else {
                return Err(invalid_filter("The selected data table column does not exist."));
            };
            if !filter_operators(column.kind).contains(&filter.operator.as_str()) {
                return Err(invalid_filter(format!(
                    "The {} operator is not valid for {} columns.",
                    filter.operator,
                    column.kind.value()
                )));
            }

            column_filter(column, &filter.operator, filter.value.as_deref())
        })
        .collect()
}

/// Mirrors `FILTER_OPERATORS` of the data table page's column filter.
fn filter_operators(kind: DataTableColumnType) -> Vec<&'static str> {
    let mut operators = vec!["exists", "doesNotExist", "isEmpty", "isNotEmpty"];
    operators.extend(match kind {
        DataTableColumnType::String => &[
            "equals",
            "notEquals",
            "contains",
            "notContains",
            "startsWith",
            "notStartsWith",
            "endsWith",
            "notEndsWith",
        ][..],
        DataTableColumnType::Number => &[
            "equals",
            "notEquals",
            "greaterThan",
            "lessThan",
            "greaterThanOrEqual",
            "lessThanOrEqual",
        ][..],
        DataTableColumnType::Datetime => &[
            "equals",
            "notEquals",
            "after",
            "before",
            "afterOrEqual",
            "beforeOrEqual",
        ][..],
        DataTableColumnType::Boolean => &["isTrue", "isFalse", "equals", "notEquals"][..],
    });

    operators
}

fn column_filter(column: &DataTableColumn, operator: &str, value: Option<&str>) -> laravel::Result<Sql> {
    let name = quoted(&column.name)?;
    match operator {
        "exists" => return Ok(Sql::new(format!("{name} IS NOT NULL"))),
        "doesNotExist" => return Ok(Sql::new(format!("{name} IS NULL"))),
        "isEmpty" | "isNotEmpty" => return Ok(emptiness(&name, column.kind, operator == "isEmpty")),
        "isTrue" | "isFalse" => {
            let mut sql = Sql::new(format!("{name} = "));
            sql.bind(DbValue::Boolean(Some(operator == "isTrue")));
            return Ok(sql);
        }
        _ => {}
    }

    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return Err(invalid_filter("This filter operator requires a comparison value."));
    };
    let postgres = is_postgres()?;
    let normalized = match column.kind {
        DataTableColumnType::String => DbValue::Text(Some(value.to_owned().into())),
        DataTableColumnType::Number => match php_numeric(value) {
            Some(number) => DbValue::Double(Some(number)),
            None => return Err(invalid_filter("The filter value must be a number.")),
        },
        DataTableColumnType::Datetime => date_filter_value(postgres, value, false)?,
        DataTableColumnType::Boolean => match value {
            "true" => DbValue::Boolean(Some(true)),
            "false" => DbValue::Boolean(Some(false)),
            _ => return Err(invalid_filter("The filter value must be true or false.")),
        },
    };

    let like = |negated: bool, pattern: String| {
        let column = if postgres {
            format!("{name}::text")
        } else {
            name.clone()
        };
        let mut sql = Sql::new(format!("{column} {}like ", if negated { "not " } else { "" }));
        sql.bind(DbValue::Text(Some(pattern.into())));
        sql
    };

    Ok(match operator {
        "equals" => compare(&name, "=", normalized),
        "notEquals" => compare(&name, "!=", normalized),
        "contains" => like(false, format!("%{value}%")),
        "notContains" => like(true, format!("%{value}%")),
        "startsWith" => like(false, format!("{value}%")),
        "notStartsWith" => like(true, format!("{value}%")),
        "endsWith" => like(false, format!("%{value}")),
        "notEndsWith" => like(true, format!("%{value}")),
        "greaterThan" | "after" => compare(&name, ">", normalized),
        "lessThan" | "before" => compare(&name, "<", normalized),
        "greaterThanOrEqual" | "afterOrEqual" => compare(&name, ">=", normalized),
        "lessThanOrEqual" | "beforeOrEqual" => compare(&name, "<=", normalized),
        _ => return Err(invalid_filter("The data table filter operator is invalid.")),
    })
}

fn runtime_conditions(
    columns: &[DataTableColumn],
    filters: &[RuntimeFilter],
    match_type: &str,
) -> laravel::Result<Vec<Sql>> {
    if !MATCH_TYPES.contains(&match_type) {
        return Err(invalid_filter(
            "The filter match type must be allConditions or anyCondition.",
        ));
    }
    if filters.is_empty() {
        return Ok(Vec::new());
    }

    let conditions = filters
        .iter()
        .map(|filter| {
            let column = runtime_column(columns, &filter.key_name)?;
            runtime_condition(&column, &filter.condition, &filter.key_value)
        })
        .collect::<laravel::Result<Vec<_>>>()?;
    let separator = if match_type == "anyCondition" { " OR " } else { " AND " };

    Ok(vec![Sql::join(conditions, separator)])
}

struct RuntimeColumn {
    name: String,
    kind: DataTableColumnType,
    system: bool,
}

fn runtime_column(columns: &[DataTableColumn], name: &str) -> laravel::Result<RuntimeColumn> {
    let system = match name.to_lowercase().as_str() {
        "id" => Some(("id", DataTableColumnType::Number)),
        "created_at" => Some(("created_at", DataTableColumnType::Datetime)),
        "updated_at" => Some(("updated_at", DataTableColumnType::Datetime)),
        _ => None,
    };
    if let Some((name, kind)) = system {
        return Ok(RuntimeColumn {
            name: name.to_owned(),
            kind,
            system: true,
        });
    }

    columns
        .iter()
        .find(|column| column.name.to_lowercase() == name.to_lowercase())
        .map(|column| RuntimeColumn {
            name: column.name.clone(),
            kind: column.kind,
            system: false,
        })
        .ok_or_else(|| invalid_filter(format!("The {name} data table column does not exist.")))
}

fn runtime_order(columns: &[DataTableColumn], order_by: &str, direction: &str) -> laravel::Result<String> {
    let column = runtime_column(columns, order_by)?;
    let mut order = format!("{} {direction}", quoted(&column.name)?);
    if column.name != "id" {
        order.push_str(", \"id\" asc");
    }

    Ok(order)
}

/// Mirrors `FILTER_OPERATORS` of the flow editor's data table input.
fn runtime_condition(column: &RuntimeColumn, operator: &str, value: &Value) -> laravel::Result<Sql> {
    let name = quoted(&column.name)?;
    if operator == "isEmpty" || operator == "isNotEmpty" {
        return Ok(emptiness(&name, column.kind, operator == "isEmpty"));
    }
    if operator == "isTrue" || operator == "isFalse" {
        if column.kind != DataTableColumnType::Boolean {
            return Err(invalid_filter(format!(
                "The {operator} operator is only valid for boolean columns."
            )));
        }
        return Ok(compare(&name, "=", DbValue::Boolean(Some(operator == "isTrue"))));
    }
    if !["eq", "neq", "gt", "gte", "lt", "lte", "like", "ilike"].contains(&operator) {
        return Err(invalid_filter(format!(
            "The {operator} data table filter operator is invalid."
        )));
    }
    let is_like = operator == "like" || operator == "ilike";
    if is_like && column.kind != DataTableColumnType::String {
        return Err(invalid_filter(format!(
            "The {operator} operator is only valid for string columns."
        )));
    }

    let postgres = is_postgres()?;
    let normalized = runtime_filter_value(postgres, column, value)?;
    let Some(normalized) = normalized else {
        return match operator {
            "eq" => Ok(Sql::new(format!("{name} IS NULL"))),
            "neq" => Ok(Sql::new(format!("{name} IS NOT NULL"))),
            _ => Err(invalid_filter(format!(
                "The {operator} operator requires a comparison value."
            ))),
        };
    };

    if is_like {
        let DbValue::Text(Some(text)) = &normalized else {
            return Err(invalid_filter(format!(
                "The {operator} operator requires a string value."
            )));
        };
        let text = text.to_string();
        let mut sql;
        if postgres {
            sql = Sql::new(if operator == "like" {
                format!("{name} LIKE ")
            } else {
                format!("LOWER({name}) LIKE LOWER(")
            });
            sql.bind(DbValue::Text(Some(like_pattern(&text).into())));
            sql.push(if operator == "like" {
                " ESCAPE '!'"
            } else {
                ") ESCAPE '!'"
            });
        } else {
            sql = Sql::new(if operator == "like" {
                format!("instr({name}, ")
            } else {
                format!("instr(LOWER({name}), LOWER(")
            });
            sql.bind(DbValue::Text(Some(text.into())));
            sql.push(if operator == "like" { ") > 0" } else { ")) > 0" });
        }

        return Ok(sql);
    }

    Ok(match operator {
        "eq" => compare(&name, "=", normalized),
        "neq" => {
            let mut sql = Sql::new(format!("{name} != "));
            sql.bind(normalized).push(&format!(" OR {name} IS NULL"));
            sql
        }
        "gt" => compare(&name, ">", normalized),
        "gte" => compare(&name, ">=", normalized),
        "lt" => compare(&name, "<", normalized),
        _ => compare(&name, "<=", normalized),
    })
}

fn runtime_filter_value(
    postgres: bool,
    column: &RuntimeColumn,
    value: &Value,
) -> laravel::Result<Option<DbValue<'static>>> {
    if value.is_null() {
        return Ok(None);
    }

    let normalized = match column.kind {
        DataTableColumnType::String => match value {
            Value::String(text) => DbValue::Text(Some(text.clone().into())),
            _ => return Err(invalid_filter("The filter value must be a string.")),
        },
        DataTableColumnType::Number => match value {
            Value::Number(number) => number_value(number),
            Value::String(text) => match php_numeric(text) {
                Some(number) if text.to_lowercase().contains(['.', 'e']) => DbValue::Double(Some(number)),
                Some(_) => DbValue::BigInteger(Some(php_int(text))),
                None => return Err(invalid_filter("The filter value must be a number.")),
            },
            _ => return Err(invalid_filter("The filter value must be a number.")),
        },
        DataTableColumnType::Datetime => match value {
            Value::String(text) => date_filter_value(postgres, text, column.system)?,
            _ => return Err(invalid_filter("The filter value must be a valid date and time.")),
        },
        DataTableColumnType::Boolean => match value {
            Value::Bool(flag) => DbValue::Boolean(Some(*flag)),
            Value::Number(number) if number.as_i64() == Some(1) => DbValue::Boolean(Some(true)),
            Value::Number(number) if number.as_i64() == Some(0) => DbValue::Boolean(Some(false)),
            Value::String(text) if text == "1" || text == "true" => DbValue::Boolean(Some(true)),
            Value::String(text) if text == "0" || text == "false" => DbValue::Boolean(Some(false)),
            _ => return Err(invalid_filter("The filter value must be true or false.")),
        },
    };

    Ok(Some(normalized))
}

fn emptiness(name: &str, kind: DataTableColumnType, is_empty: bool) -> Sql {
    let mut sql = Sql::new(if is_empty {
        format!("{name} IS NULL")
    } else {
        format!("{name} IS NOT NULL")
    });
    if kind == DataTableColumnType::String {
        if is_empty {
            sql.push(&format!(" OR {name} = "));
        } else {
            sql.push(&format!(" AND {name} != "));
        }
        sql.bind(DbValue::Text(Some("".into())));
    }

    sql
}

fn compare(name: &str, operator: &str, value: DbValue<'static>) -> Sql {
    let mut sql = Sql::new(format!("{name} {operator} "));
    sql.bind(value);
    sql
}

/// A date filter as the column stores it: ISO 8601 text for user columns, `Y-m-d H:i:s` for the
/// timestamps on SQLite, a `timestamptz` on PostgreSQL.
fn date_filter_value(postgres: bool, value: &str, database_format: bool) -> laravel::Result<DbValue<'static>> {
    let Some(timestamp) = time::parse(value) else {
        return Err(invalid_filter("The filter value must be a valid date and time."));
    };

    Ok(match (postgres, database_format) {
        (true, _) => DbValue::Timestamp(Some(timestamp)),
        (false, true) => timestamp_value(false, timestamp),
        (false, false) => DbValue::Text(Some(time::iso8601(timestamp).into())),
    })
}

fn like_pattern(value: &str) -> String {
    format!("%{}%", value.replace('!', "!!").replace('%', "!%").replace('_', "!_"))
}

fn invalid_filter(message: impl Into<String>) -> laravel::Error {
    invalid("filters", message)
}

fn assert_filters_present(filters: &[RuntimeFilter]) -> laravel::Result<()> {
    if filters.is_empty() {
        return Err(invalid(
            "filters",
            "At least one filter is required for this operation.",
        ));
    }

    Ok(())
}

fn select_from(table: &DataTable) -> laravel::Result<Sql> {
    Ok(Sql::new(format!("SELECT * FROM {}", quoted(&table.physical_name)?)))
}

fn push_where(sql: &mut Sql, conditions: Vec<Sql>, separator: &str) {
    if conditions.is_empty() {
        return;
    }
    sql.push(" WHERE ").append(Sql::join(conditions, separator));
}

fn push_lock(sql: &mut Sql) -> laravel::Result<()> {
    if is_postgres()? {
        sql.push(" FOR UPDATE");
    }

    Ok(())
}

fn id_condition(row_id: i64) -> Sql {
    compare("\"id\"", "=", DbValue::BigInteger(Some(row_id)))
}

fn ids_condition(row_ids: &[i64]) -> Sql {
    if row_ids.is_empty() {
        return Sql::new("0 = 1");
    }

    let mut sql = Sql::new("\"id\" IN (");
    for (index, id) in row_ids.iter().enumerate() {
        if index > 0 {
            sql.push(", ");
        }
        sql.bind(DbValue::BigInteger(Some(*id)));
    }
    sql.push(")");

    sql
}

async fn read_rows(sql: Sql) -> laravel::Result<Vec<PhysicalRow>> {
    sql.query()?.select().await?.iter().map(PhysicalRow::read).collect()
}

async fn find_raw(table: &DataTable, row_id: i64) -> laravel::Result<PhysicalRow> {
    let mut sql = select_from(table)?;
    push_where(&mut sql, vec![id_condition(row_id)], " AND ");

    match sql.query()?.select_one().await? {
        Some(row) => PhysicalRow::read(&row),
        None => Err(laravel::abort(404)),
    }
}

async fn insert_normalized(
    table: &DataTable,
    columns: &[DataTableColumn],
    row: &Map<String, Value>,
) -> laravel::Result<PhysicalRow> {
    let postgres = is_postgres()?;
    let now = laravel::now().timestamp();
    let mut names = Vec::new();
    let mut values = Sql::default();
    for (name, value) in row {
        names.push(quoted(name)?);
        values
            .bind(bind_value(postgres, column_named(columns, name), value)?)
            .push(", ");
    }
    names.push("\"created_at\"".to_owned());
    names.push("\"updated_at\"".to_owned());
    values
        .bind(timestamp_value(postgres, now))
        .push(", ")
        .bind(timestamp_value(postgres, now));

    let mut sql = Sql::new(format!(
        "INSERT INTO {} ({}) VALUES (",
        quoted(&table.physical_name)?,
        names.join(", ")
    ));
    sql.append(values).push(") RETURNING \"id\"");
    let id = sql
        .query()?
        .insert_returning_id()
        .await?
        .ok_or_else(|| laravel::Error::msg("The inserted data table row could not be loaded."))?;

    find_raw(table, id).await
}

async fn insert_many_normalized(
    table: &DataTable,
    columns: &[DataTableColumn],
    rows: Vec<Map<String, Value>>,
) -> laravel::Result<usize> {
    let column_count = rows.first().map_or(0, Map::len) + 2;
    let chunk_size = (900 / column_count.max(1)).clamp(1, 500);
    let postgres = is_postgres()?;

    db::transaction_with_attempts(3, async |_| {
        let now = laravel::now().timestamp();
        for chunk in rows.chunks(chunk_size) {
            let Some(first) = chunk.first() else {
                continue;
            };
            let mut names: Vec<String> = first.keys().map(|name| quoted(name)).collect::<laravel::Result<_>>()?;
            names.push("\"created_at\"".to_owned());
            names.push("\"updated_at\"".to_owned());

            let mut sql = Sql::new(format!(
                "INSERT INTO {} ({}) VALUES ",
                quoted(&table.physical_name)?,
                names.join(", ")
            ));
            for (index, row) in chunk.iter().enumerate() {
                if index > 0 {
                    sql.push(", ");
                }
                sql.push("(");
                for (name, value) in row {
                    sql.bind(bind_value(postgres, column_named(columns, name), value)?)
                        .push(", ");
                }
                sql.bind(timestamp_value(postgres, now))
                    .push(", ")
                    .bind(timestamp_value(postgres, now))
                    .push(")");
            }
            sql.query()?.insert().await?;
        }

        Ok(rows.len())
    })
    .await
}

fn column_named<'a>(columns: &'a [DataTableColumn], name: &str) -> Option<&'a DataTableColumn> {
    columns.iter().find(|column| column.name == name)
}

/// A validated value bound with its column's type, so PostgreSQL accepts typed `NULL`s too.
fn bind_value(postgres: bool, column: Option<&DataTableColumn>, value: &Value) -> laravel::Result<DbValue<'static>> {
    let kind = column.map_or(DataTableColumnType::String, |column| column.kind);

    Ok(match (kind, value) {
        (DataTableColumnType::String, Value::Null) => DbValue::Text(None),
        (DataTableColumnType::Number, Value::Null) => DbValue::Double(None),
        (DataTableColumnType::Boolean, Value::Null) => DbValue::Boolean(None),
        (DataTableColumnType::Datetime, Value::Null) if postgres => DbValue::Timestamp(None),
        (DataTableColumnType::Datetime, Value::Null) => DbValue::Text(None),
        (DataTableColumnType::Number, Value::Number(number)) => DbValue::Double(number.as_f64()),
        (DataTableColumnType::Datetime, Value::String(text)) if postgres => DbValue::Timestamp(Some(
            time::parse(text).ok_or_else(|| laravel::Error::msg("invalid datetime"))?,
        )),
        (_, Value::Bool(flag)) => DbValue::Boolean(Some(*flag)),
        (_, Value::Number(number)) => number_value(number),
        (_, Value::String(text)) => DbValue::Text(Some(text.clone().into())),
        (_, other) => DbValue::Text(Some(other.to_string().into())),
    })
}

fn number_value(number: &Number) -> DbValue<'static> {
    match number.as_i64() {
        Some(integer) => DbValue::BigInteger(Some(integer)),
        None => DbValue::Double(number.as_f64()),
    }
}

fn cell_of(value: &Value) -> Cell {
    match value {
        Value::Null => Cell::Null,
        Value::Bool(flag) => Cell::Boolean(*flag),
        Value::Number(number) => match number.as_i64() {
            Some(integer) => Cell::Integer(integer),
            None => Cell::Float(number.as_f64().unwrap_or_default()),
        },
        Value::String(text) => Cell::Text(text.clone()),
        other => Cell::Text(other.to_string()),
    }
}

fn row_ids(rows: &[PhysicalRow]) -> laravel::Result<Vec<i64>> {
    let mut ids = rows
        .iter()
        .map(|row| {
            row.id()
                .ok_or_else(|| laravel::Error::msg("The data table row ID is invalid."))
        })
        .collect::<laravel::Result<Vec<_>>>()?;
    ids.sort_unstable();

    Ok(ids)
}

fn with_state(mut row: Map<String, Value>, state: &str) -> Value {
    row.insert("dry_run_state".to_owned(), state.into());
    Value::Object(row)
}

/// Booleans arrive as `1`, `'1'`, `'t'` or `'true'` depending on the driver.
fn cast(column: &DataTableColumn, cell: &Cell) -> Value {
    if column.kind != DataTableColumnType::Boolean {
        return raw(cell);
    }

    match cell {
        Cell::Null => Value::Null,
        Cell::Boolean(flag) => Value::Bool(*flag),
        Cell::Integer(value) => Value::Bool(*value == 1),
        Cell::Text(value) => Value::Bool(value == "1" || value == "t" || value == "true"),
        _ => Value::Bool(false),
    }
}

fn raw(cell: &Cell) -> Value {
    match cell {
        Cell::Null => Value::Null,
        Cell::Integer(value) => (*value).into(),
        // `json_encode` drops a zero fraction.
        Cell::Float(value) if value.fract() == 0.0 && value.abs() < 1e15 => (*value as i64).into(),
        Cell::Float(value) => Number::from_f64(*value).map_or(Value::Null, Value::Number),
        Cell::Boolean(value) => Value::Bool(*value),
        Cell::Text(value) => Value::String(value.clone()),
        Cell::Timestamp(value) => Value::String(time::postgres_text(*value)),
    }
}

fn iso_value(cell: &Cell) -> Value {
    match cell {
        Cell::Null => Value::Null,
        Cell::Timestamp(value) => time::iso8601(*value).into(),
        Cell::Text(value) => time::parse(value).map_or(Value::Null, |timestamp| time::iso8601(timestamp).into()),
        Cell::Integer(value) => laravel::time::Timestamp::from_second(*value)
            .map_or(Value::Null, |timestamp| time::iso8601(timestamp).into()),
        _ => Value::Null,
    }
}

/// PHP's `is_numeric`: an optionally signed decimal or exponent number, with surrounding whitespace.
fn php_numeric(value: &str) -> Option<f64> {
    let trimmed = value.trim_matches([' ', '\t', '\n', '\r', '\u{b}', '\u{c}']);
    let valid = !trimmed.is_empty()
        && trimmed
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'+' | b'-' | b'.' | b'e' | b'E'))
        && trimmed.bytes().any(|byte| byte.is_ascii_digit());

    valid.then(|| trimmed.parse::<f64>().ok()).flatten()
}

fn php_int(value: &str) -> i64 {
    let trimmed = value.trim();
    trimmed
        .parse::<i64>()
        .unwrap_or_else(|_| trimmed.parse::<f64>().map_or(0, |number| number as i64))
}
