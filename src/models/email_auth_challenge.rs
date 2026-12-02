use crate::support::json_column::JsonText;
use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

#[model(table = "email_auth_challenges")]
pub struct EmailAuthChallenge {
    pub id: Uuid,
    pub email: String,
    pub intent: String,
    #[default]
    pub context: JsonText<Option<serde_json::Value>>,
    #[serde(skip)]
    pub pin_hash: String,
    #[serde(skip)]
    pub token_hash: String,
    #[default]
    pub attempts: i16,
    pub ip_address: Option<String>,
    pub expires_at: Timestamp,
    pub last_sent_at: Timestamp,
    pub consumed_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}
