use crate::support::json_column::JsonText;
use laravel::auth::{Authenticatable, RememberToken};
use laravel::crypt::Encrypted;
use laravel::hash::PasswordHash;
use laravel::model::model;
use laravel::time::Timestamp;

#[model(table = "users")]
#[derive(Authenticatable)]
pub struct User {
    pub id: String,
    pub name: String,
    pub email: String,
    pub avatar_path: Option<String>,
    pub email_verified_at: Option<Timestamp>,
    #[serde(skip)]
    pub password: PasswordHash,
    #[default]
    pub role: String,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub timezone: String,
    #[default]
    pub explorer_view_mode: String,
    #[default]
    pub icon_type: String,
    pub icon_value: Option<String>,
    pub icon_color: Option<String>,
    #[serde(skip)]
    pub two_factor_secret: Option<Encrypted<String>>,
    #[serde(skip)]
    pub two_factor_recovery_codes: Option<Encrypted<String>>,
    pub two_factor_confirmed_at: Option<Timestamp>,
    #[default]
    pub can_create_workspace: bool,
    pub google_id: Option<String>,
    pub github_id: Option<String>,
    pub last_workspace_id: Option<String>,
    #[default]
    pub onboarding_versions: JsonText<Option<serde_json::Value>>,
}

impl User {
    pub const ID_PREFIX: &str = "user";
}
