use laravel::model::model;
use laravel::time::Timestamp;

#[model(table = "storage_deletions")]
pub struct StorageDeletion {
    pub id: i64,
    pub disk: String,
    pub storage_path: String,
    #[default]
    pub attempts: i32,
    pub last_error: Option<String>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}
