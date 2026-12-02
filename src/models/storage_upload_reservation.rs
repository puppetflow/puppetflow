use crate::support::json_column::JsonText;
use laravel::model::model;
use laravel::time::Timestamp;

#[model(table = "storage_upload_reservations")]
pub struct StorageUploadReservation {
    pub id: String,
    pub workspace_id: String,
    pub user_id: String,
    pub disk: String,
    pub status: String,
    pub expected_bytes: i64,
    pub payload: JsonText<serde_json::Value>,
    pub expires_at: Timestamp,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

impl StorageUploadReservation {
    pub const ID_PREFIX: &str = "upload";
}
