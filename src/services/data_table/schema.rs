use laravel::db;
use laravel::model::{create, update};

use crate::enums::DataTableColumnType;
use crate::models::{DataTable, DataTableColumn};
use crate::services::data_table::validator::invalid;
use crate::services::data_table::{columns_of, dialect};
use crate::support::data_table_physical_table_name;
use crate::support::ids;

const OUT_OF_RANGE: i32 = 1_000_000;

/// The attributes of a new data table.
#[derive(Clone, Debug)]
pub struct NewDataTable {
    pub workspace_id: String,
    pub user_id: String,
    pub team_id: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub group: Option<String>,
    pub visibility: String,
}

/// The attributes an update changes. `None` keeps the current value.
#[derive(Clone, Debug, Default)]
pub struct DataTableChanges {
    pub user_id: Option<String>,
    pub team_id: Option<Option<String>>,
    pub name: Option<String>,
    pub description: Option<Option<String>>,
    pub group: Option<Option<String>>,
    pub visibility: Option<String>,
}

pub async fn create_data_table(attributes: NewDataTable) -> laravel::Result<DataTable> {
    db::transaction_with_attempts(3, async |_| {
        assert_table_name_valid(&attributes.name)?;

        let id = ids::generate(DataTable::ID_PREFIX);
        let physical_name =
            data_table_physical_table_name::from_id(&id).map_err(|error| laravel::Error::msg(error.to_string()))?;
        let table = create!(DataTable {
            id: &id,
            workspace_id: &attributes.workspace_id,
            user_id: &attributes.user_id,
            team_id: attributes.team_id.clone(),
            name: &attributes.name,
            description: attributes.description.clone(),
            group: attributes.group.clone(),
            visibility: &attributes.visibility,
            physical_name: &physical_name,
        })
        .await?;
        dialect::create_table(&table.physical_name).await?;

        Ok(table)
    })
    .await
}

pub async fn update_data_table(table: &DataTable, changes: DataTableChanges) -> laravel::Result<DataTable> {
    db::transaction_with_attempts(3, async |_| {
        let mut locked = lock_table(&table.id).await?;
        if let Some(name) = &changes.name {
            assert_table_name_valid(name)?;
        }

        let mut update = locked.update();
        if let Some(user_id) = &changes.user_id {
            update = update.user_id(user_id);
        }
        if let Some(team_id) = &changes.team_id {
            update = update.team_id(team_id.clone());
        }
        if let Some(name) = &changes.name {
            update = update.name(name);
        }
        if let Some(description) = &changes.description {
            update = update.description(description.clone());
        }
        if let Some(group) = &changes.group {
            update = update.group(group.clone());
        }
        if let Some(visibility) = &changes.visibility {
            update = update.visibility(visibility);
        }
        update.await?;

        Ok(locked)
    })
    .await
}

pub async fn delete_data_table(table: &DataTable) -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        let locked = lock_table(&table.id).await?;
        drop_with_rows(locked).await
    })
    .await
}

pub async fn delete_data_tables(workspace_id: &str, data_table_ids: &[String]) -> laravel::Result<usize> {
    db::transaction_with_attempts(3, async |_| {
        let tables = DataTable::query()
            .filter(DataTable::workspace_id.eq(workspace_id))
            .filter(DataTable::id.is_in(data_table_ids))
            .lock_for_update()
            .get()
            .await?;
        if tables.len() != data_table_ids.len() {
            return Err(invalid("ids", "One or more selected data tables do not exist."));
        }

        let count = tables.len();
        for table in tables {
            drop_with_rows(table).await?;
        }

        Ok(count)
    })
    .await
}

pub async fn add_column(
    table: &DataTable,
    name: &str,
    kind: DataTableColumnType,
    position: Option<i64>,
) -> laravel::Result<DataTableColumn> {
    assert_user_column_name(name)?;

    db::transaction_with_attempts(3, async |_| {
        let locked = lock_table(&table.id).await?;
        assert_column_name_available(&locked, name, None).await?;
        let count = i64::try_from(columns_of(&locked).await?.len()).unwrap_or_default();
        let target = position.unwrap_or(count).clamp(0, count);

        move_positions_out_of_range(&locked).await?;
        for mut column in columns_of(&locked).await? {
            let original = i64::from(column.position - OUT_OF_RANGE);
            let position = if original >= target { original + 1 } else { original };
            update!(column {
                position: position as i32
            })
            .await?;
        }

        dialect::add_column(&locked.physical_name, name, kind).await?;

        create!(DataTableColumn {
            id: ids::generate(DataTableColumn::ID_PREFIX),
            data_table_id: &locked.id,
            name,
            kind,
            position: target as i32,
        })
        .await
    })
    .await
}

pub async fn update_column(
    column: &DataTableColumn,
    name: Option<&str>,
    position: Option<i64>,
) -> laravel::Result<DataTableColumn> {
    if let Some(name) = name {
        assert_user_column_name(name)?;
    }

    db::transaction_with_attempts(3, async |_| {
        let mut locked = DataTableColumn::query()
            .filter(DataTableColumn::id.eq(&column.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let table = lock_table(&locked.data_table_id).await?;
        let mut new_name = locked.name.clone();
        let mut new_position = locked.position;

        if let Some(name) = name.filter(|name| *name != locked.name) {
            assert_column_name_available(&table, name, Some(&locked.id)).await?;
            dialect::rename_column(&table.physical_name, &locked.name, name).await?;
            new_name = name.to_owned();
        }

        if let Some(position) = position.filter(|position| *position != i64::from(locked.position)) {
            let columns = columns_of(&table).await?;
            let last = i64::try_from(columns.len())
                .unwrap_or_default()
                .saturating_sub(1)
                .max(0);
            let target = position.clamp(0, last);
            let mut ordered: Vec<String> = columns
                .iter()
                .filter(|item| item.id != locked.id)
                .map(|item| item.id.clone())
                .collect();
            ordered.insert(
                usize::try_from(target).unwrap_or_default().min(ordered.len()),
                locked.id.clone(),
            );

            move_positions_out_of_range(&table).await?;
            for (index, id) in ordered.iter().enumerate() {
                update!(DataTableColumn::query().filter(DataTableColumn::id.eq(id)) { position: index as i32 }).await?;
            }
            new_position = target as i32;
        }

        update!(locked {
            name: new_name,
            position: new_position
        })
        .await?;
        locked.refresh().await?;

        Ok(locked)
    })
    .await
}

pub async fn delete_column(column: &DataTableColumn) -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        let locked = DataTableColumn::query()
            .filter(DataTableColumn::id.eq(&column.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let table = lock_table(&locked.data_table_id).await?;
        let position = locked.position;

        dialect::drop_column(&table.physical_name, &locked.name).await?;
        locked.delete().await?;
        DataTableColumn::query()
            .filter(DataTableColumn::data_table_id.eq(&table.id))
            .filter(DataTableColumn::position.gt(position))
            .decrement(DataTableColumn::position, 1)
            .await?;

        Ok(())
    })
    .await
}

/// Puts the columns in the given order, which must list every column exactly once.
pub async fn reorder_columns(table: &DataTable, column_ids: &[String]) -> laravel::Result<Vec<DataTableColumn>> {
    db::transaction_with_attempts(3, async |_| {
        let locked = lock_table(&table.id).await?;
        let columns = columns_of(&locked).await?;

        let mut unique = column_ids.to_vec();
        unique.sort();
        unique.dedup();
        let all_known = column_ids
            .iter()
            .all(|id| columns.iter().any(|column| &column.id == id));
        if column_ids.len() != columns.len() || unique.len() != column_ids.len() || !all_known {
            return Err(invalid(
                "ids",
                "The column order must contain every table column exactly once.",
            ));
        }

        move_positions_out_of_range(&locked).await?;
        for (position, id) in column_ids.iter().enumerate() {
            update!(DataTableColumn::query().filter(DataTableColumn::id.eq(id)) { position: position as i32 }).await?;
        }

        columns_of(&locked).await
    })
    .await
}

pub fn assert_user_column_name(name: &str) -> laravel::Result<()> {
    if data_table_physical_table_name::assert_valid_identifier(name).is_err() {
        return Err(invalid(
            "name",
            "Column names must start with a letter and contain only letters, numbers, and underscores.",
        ));
    }
    if ["id", "created_at", "updated_at"].contains(&name.to_lowercase().as_str()) {
        return Err(invalid("name", "This column name is reserved."));
    }

    Ok(())
}

fn assert_table_name_valid(name: &str) -> laravel::Result<()> {
    if name.trim().is_empty() || name.chars().count() > 128 {
        return Err(invalid(
            "name",
            "Table names must contain between 1 and 128 characters.",
        ));
    }

    Ok(())
}

/// Deletes a data table and its physical table, wherever a data table gets deleted.
pub async fn drop_with_rows(table: DataTable) -> laravel::Result<()> {
    dialect::drop_table(&table.physical_name).await?;
    table.delete().await?;

    Ok(())
}

async fn lock_table(id: &str) -> laravel::Result<DataTable> {
    DataTable::query()
        .filter(DataTable::id.eq(id))
        .lock_for_update()
        .first_or_fail()
        .await
}

async fn move_positions_out_of_range(table: &DataTable) -> laravel::Result<()> {
    DataTableColumn::query()
        .filter(DataTableColumn::data_table_id.eq(&table.id))
        .increment(DataTableColumn::position, OUT_OF_RANGE)
        .await?;

    Ok(())
}

async fn assert_column_name_available(table: &DataTable, name: &str, except_id: Option<&str>) -> laravel::Result<()> {
    let lowered = name.to_lowercase();
    let mut query = DataTableColumn::query()
        .filter(DataTableColumn::data_table_id.eq(&table.id))
        .filter(db::raw!("LOWER(name) = {lowered}"));
    if let Some(except_id) = except_id {
        query = query.filter(DataTableColumn::id.ne(except_id));
    }

    if query.exists().await? {
        return Err(invalid("name", "A column with this name already exists."));
    }

    Ok(())
}
