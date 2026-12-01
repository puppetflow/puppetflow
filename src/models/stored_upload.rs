use laravel::model::model;
use laravel::time::Timestamp;

#[model(table = "stored_uploads")]
pub struct StoredUpload {
    pub id: i64,
    pub path: String,
    pub storage_path: String,
    pub disk: String,
    pub size_bytes: i64,
    pub mime_type: Option<String>,
    pub checksum_sha256: String,
    pub status: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}
