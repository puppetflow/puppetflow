use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::enums::DataTableColumnType;
use crate::models::DataTable;

#[model(table = "data_table_columns")]
pub struct DataTableColumn {
    pub id: String,
    pub data_table_id: String,
    pub name: String,
    #[column("type")]
    #[serde(rename = "type")]
    pub kind: DataTableColumnType,
    pub position: i32,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub data_table: BelongsTo<DataTable>,
}

impl DataTableColumn {
    pub const ID_PREFIX: &str = "dcol";
}
