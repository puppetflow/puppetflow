use laravel::model::model;
use laravel::time::Timestamp;

#[model(table = "registration_requests")]
pub struct RegistrationRequest {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: Option<String>,
    pub email_verified_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub origin: String,
}
