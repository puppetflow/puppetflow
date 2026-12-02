use serde_json::{Map, Value};

use crate::config::services::Browser;
use crate::models::{User, Workspace};
use crate::services::storage::uploads;
use crate::support::{browser_language, json};

impl Workspace {
    /// The instance-wide browser user agent (`BROWSER_USER_AGENT`).
    pub fn instance_default_user_agent() -> Option<String> {
        let config = laravel::config();
        let value = config.section::<Browser>().user_agent.trim();

        (!value.is_empty()).then(|| value.to_owned())
    }

    /// The instance-wide browser language (`BROWSER_LANGUAGE`), or `None` for the runtime's default.
    pub fn instance_default_language() -> Option<String> {
        browser_language::normalize(Some(&laravel::config().section::<Browser>().language))
    }

    pub fn icon_url(&self) -> laravel::Result<Option<String>> {
        match &self.icon_upload_path {
            Some(path) if self.icon_type == "upload" && !path.is_empty() => {
                uploads::url(path, Some(version(self.updated_at.as_ref()))).map(Some)
            }
            _ => Ok(None),
        }
    }

    /// The workspace as the frontend receives a full workspace record, with `icon_url` appended.
    pub fn to_array(&self) -> laravel::Result<Map<String, Value>> {
        let Value::Object(mut map) = serde_json::to_value(self)? else {
            return Ok(Map::new());
        };
        map.shift_remove("owner");
        for (key, value) in [
            ("created_at", &self.created_at),
            ("updated_at", &self.updated_at),
            ("expires_at", &self.expires_at),
        ] {
            map.insert(key.to_owned(), value.as_ref().map(json::format).into());
        }
        map.insert("icon_url".to_owned(), self.icon_url()?.into());

        Ok(map)
    }
}

impl User {
    pub fn icon_url(&self) -> laravel::Result<Option<String>> {
        match &self.avatar_path {
            Some(path) if self.icon_type == "upload" && !path.is_empty() => self.avatar_url(),
            _ => Ok(None),
        }
    }

    pub fn avatar_url(&self) -> laravel::Result<Option<String>> {
        match &self.avatar_path {
            Some(path) if !path.is_empty() => uploads::url(path, Some(version(self.updated_at.as_ref()))).map(Some),
            _ => Ok(None),
        }
    }
}

fn version(updated_at: Option<&laravel::time::Timestamp>) -> i64 {
    updated_at.map_or(0, |updated_at| updated_at.as_second())
}
