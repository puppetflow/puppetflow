use serde_json::{Map, Value, json};

use crate::models::Workspace;
use crate::support::{browser_language, coerce};

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct InvalidArgument(String);

/// The instance-wide limits that clamp a workspace's runtime settings.
pub trait WorkspaceLimits {
    fn maximum_retention_limit(&self) -> i64;

    fn maximum_timeout_seconds(&self) -> i64;

    fn maximum_retries_limit(&self) -> i64;

    /// Aborts with a 404 when the feature flag is off.
    fn abort_if_disabled(&self, flag: &str) -> laravel::Result<()>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceMutationData {
    pub name: Option<String>,
    pub slug: Option<String>,
    pub lookup_key: Option<String>,
    pub expires_at: Option<String>,
    pub icon_type: Option<String>,
    pub icon_value: Option<String>,
    pub icon_color: Option<String>,
    pub icon_upload_path: Option<String>,
    pub runtime_settings: WorkspaceRuntimeSettings,
    present: Vec<&'static str>,
}

impl WorkspaceMutationData {
    const FIELDS: [&'static str; 8] = [
        "name",
        "slug",
        "lookup_key",
        "expires_at",
        "icon_type",
        "icon_value",
        "icon_color",
        "icon_upload_path",
    ];

    pub fn named(name: &str, slug: Option<&str>) -> Self {
        let mut data = Map::new();
        data.insert("name".into(), name.into());
        if let Some(slug) = slug {
            data.insert("slug".into(), slug.into());
        }

        Self::from_validated(&data).expect("a name and slug are valid workspace data")
    }

    pub fn from_validated(validated: &Map<String, Value>) -> Result<Self, InvalidArgument> {
        Ok(Self {
            name: optional_string(validated, "name")?,
            slug: optional_string(validated, "slug")?,
            lookup_key: optional_nullable_string(validated, "lookup_key")?,
            expires_at: optional_nullable_string(validated, "expires_at")?,
            icon_type: optional_string(validated, "icon_type")?,
            icon_value: optional_nullable_string(validated, "icon_value")?,
            icon_color: optional_nullable_string(validated, "icon_color")?,
            icon_upload_path: optional_nullable_string(validated, "icon_upload_path")?,
            runtime_settings: WorkspaceRuntimeSettings::from_validated(validated)?,
            present: present(validated, &Self::FIELDS),
        })
    }

    pub fn normalized(
        &self,
        workspace: &Workspace,
        limits: &impl WorkspaceLimits,
        clear_icon_upload_path_when_not_upload: bool,
    ) -> laravel::Result<Self> {
        let mut data = self.clone();
        data.runtime_settings = self.runtime_settings.normalized(workspace, limits)?;

        if clear_icon_upload_path_when_not_upload && data.icon_type.as_deref() != Some("upload") {
            data.icon_upload_path = None;
            if !data.present.contains(&"icon_upload_path") {
                data.present.push("icon_upload_path");
            }
        }

        Ok(data)
    }

    pub fn has_name(&self) -> bool {
        self.present.contains(&"name")
    }

    /// The fields the request sent, followed by the runtime settings it sent.
    pub fn to_array(&self) -> Map<String, Value> {
        let values = [
            ("name", json!(self.name)),
            ("slug", json!(self.slug)),
            ("lookup_key", json!(self.lookup_key)),
            ("expires_at", json!(self.expires_at)),
            ("icon_type", json!(self.icon_type)),
            ("icon_value", json!(self.icon_value)),
            ("icon_color", json!(self.icon_color)),
            ("icon_upload_path", json!(self.icon_upload_path)),
        ];

        let mut array = only_present(values, &self.present);
        array.extend(self.runtime_settings.to_array());

        array
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceRuntimeSettings {
    pub runs_retention_default: Option<i64>,
    pub runs_retention_max: Option<i64>,
    pub default_flow_timeout_seconds: Option<i64>,
    pub max_flow_timeout_seconds: Option<i64>,
    pub max_retries_default: Option<i64>,
    pub max_retries_max: Option<i64>,
    pub viewport_width: Option<i64>,
    pub viewport_height: Option<i64>,
    pub keyboard_speed: Option<i64>,
    pub default_user_agent: Option<String>,
    pub default_language: Option<String>,
    pub click_markers_enabled: Option<bool>,
    pub debug_log_object_depth: Option<i64>,
    pub debug_log_array_limit: Option<i64>,
    pub allow_trigger_advertising: Option<bool>,
    pub flow_run_access_follows_visibility: Option<bool>,
    pub require_two_factor: Option<bool>,
    pub default_flow_type: Option<String>,
    pub default_flow_code: Option<String>,
    pub default_flow_nodal_graph: Option<Value>,
    present: Vec<&'static str>,
}

impl WorkspaceRuntimeSettings {
    const FIELDS: [&'static str; 20] = [
        "runs_retention_default",
        "runs_retention_max",
        "default_flow_timeout_seconds",
        "max_flow_timeout_seconds",
        "max_retries_default",
        "max_retries_max",
        "viewport_width",
        "viewport_height",
        "keyboard_speed",
        "default_user_agent",
        "default_language",
        "click_markers_enabled",
        "debug_log_object_depth",
        "debug_log_array_limit",
        "allow_trigger_advertising",
        "flow_run_access_follows_visibility",
        "require_two_factor",
        "default_flow_type",
        "default_flow_code",
        "default_flow_nodal_graph",
    ];

    pub fn from_validated(validated: &Map<String, Value>) -> Result<Self, InvalidArgument> {
        Ok(Self {
            runs_retention_default: optional_int(validated, "runs_retention_default")?,
            runs_retention_max: optional_int(validated, "runs_retention_max")?,
            default_flow_timeout_seconds: optional_int(validated, "default_flow_timeout_seconds")?,
            max_flow_timeout_seconds: optional_int(validated, "max_flow_timeout_seconds")?,
            max_retries_default: optional_int(validated, "max_retries_default")?,
            max_retries_max: optional_int(validated, "max_retries_max")?,
            viewport_width: optional_int(validated, "viewport_width")?,
            viewport_height: optional_int(validated, "viewport_height")?,
            keyboard_speed: optional_int(validated, "keyboard_speed")?,
            default_user_agent: optional_nullable_string(validated, "default_user_agent")?,
            default_language: optional_nullable_string(validated, "default_language")?,
            click_markers_enabled: optional_bool(validated, "click_markers_enabled")?,
            debug_log_object_depth: optional_int(validated, "debug_log_object_depth")?,
            debug_log_array_limit: optional_int(validated, "debug_log_array_limit")?,
            allow_trigger_advertising: optional_bool(validated, "allow_trigger_advertising")?,
            flow_run_access_follows_visibility: optional_bool(validated, "flow_run_access_follows_visibility")?,
            require_two_factor: optional_bool(validated, "require_two_factor")?,
            default_flow_type: optional_nullable_string(validated, "default_flow_type")?,
            default_flow_code: optional_nullable_string(validated, "default_flow_code")?,
            default_flow_nodal_graph: optional_nullable_array(validated, "default_flow_nodal_graph")?,
            present: present(validated, &Self::FIELDS),
        })
    }

    /// Clamps the sent limits to the workspace's and the instance's maximums.
    pub fn normalized(&self, workspace: &Workspace, limits: &impl WorkspaceLimits) -> laravel::Result<Self> {
        let mut data = self.clone();

        let global_retention_max = limits.maximum_retention_limit();
        if let Some(max) = data.runs_retention_max
            && global_retention_max > 0
        {
            data.runs_retention_max = Some(clamp(max, global_retention_max));
        }

        let retention_max = positive_minimum(&[
            global_retention_max,
            data.runs_retention_max
                .unwrap_or(i64::from(workspace.runs_retention_max))
                .max(0),
        ]);
        if let Some(default) = data.runs_retention_default
            && retention_max > 0
        {
            data.runs_retention_default = Some(clamp(default, retention_max));
        }

        let global_max = limits.maximum_timeout_seconds();
        match data.max_flow_timeout_seconds {
            Some(max) if max > 0 && global_max > 0 => {
                data.max_flow_timeout_seconds = Some(max.min(global_max));
            }
            Some(max) if max <= 0 && global_max > 0 => {
                data.max_flow_timeout_seconds = Some(global_max);
            }
            _ => {}
        }

        if let Some(default) = data.default_flow_timeout_seconds {
            let workspace_max = data
                .max_flow_timeout_seconds
                .unwrap_or(i64::from(workspace.max_flow_timeout_seconds))
                .max(0);
            let effective_max = positive_minimum(&[global_max, workspace_max]);

            if effective_max > 0 {
                data.default_flow_timeout_seconds = Some(clamp(default, effective_max));
            }
        }

        let global_max_retries = limits.maximum_retries_limit();
        if let Some(max) = data.max_retries_max
            && global_max_retries > 0
        {
            data.max_retries_max = Some(clamp(max, global_max_retries));
        }

        let workspace_max_retries = data
            .max_retries_max
            .unwrap_or(i64::from(workspace.max_retries_max))
            .max(0);
        let max_retries_max = if workspace_max_retries > 0 {
            workspace_max_retries.min(global_max_retries)
        } else {
            global_max_retries
        };
        if let Some(default) = data.max_retries_default
            && max_retries_max > 0
        {
            data.max_retries_default = Some(clamp(default, max_retries_max));
        }

        if data.has("default_user_agent") {
            data.default_user_agent = data
                .default_user_agent
                .as_deref()
                .map(coerce::trim)
                .filter(|user_agent| !user_agent.is_empty())
                .map(str::to_owned);
        }

        if data.has("default_language") {
            data.default_language = browser_language::normalize(data.default_language.as_deref());
        }

        if data.require_two_factor == Some(true) {
            limits.abort_if_disabled("two_factor_enforcement_enabled")?;
        }

        Ok(data)
    }

    pub fn has(&self, field: &str) -> bool {
        self.present.contains(&field)
    }

    /// The settings the request sent.
    pub fn to_array(&self) -> Map<String, Value> {
        let values = [
            ("runs_retention_default", json!(self.runs_retention_default)),
            ("runs_retention_max", json!(self.runs_retention_max)),
            ("default_flow_timeout_seconds", json!(self.default_flow_timeout_seconds)),
            ("max_flow_timeout_seconds", json!(self.max_flow_timeout_seconds)),
            ("max_retries_default", json!(self.max_retries_default)),
            ("max_retries_max", json!(self.max_retries_max)),
            ("viewport_width", json!(self.viewport_width)),
            ("viewport_height", json!(self.viewport_height)),
            ("keyboard_speed", json!(self.keyboard_speed)),
            ("default_user_agent", json!(self.default_user_agent)),
            ("default_language", json!(self.default_language)),
            ("click_markers_enabled", json!(self.click_markers_enabled)),
            ("debug_log_object_depth", json!(self.debug_log_object_depth)),
            ("debug_log_array_limit", json!(self.debug_log_array_limit)),
            ("allow_trigger_advertising", json!(self.allow_trigger_advertising)),
            (
                "flow_run_access_follows_visibility",
                json!(self.flow_run_access_follows_visibility),
            ),
            ("require_two_factor", json!(self.require_two_factor)),
            ("default_flow_type", json!(self.default_flow_type)),
            ("default_flow_code", json!(self.default_flow_code)),
            ("default_flow_nodal_graph", json!(self.default_flow_nodal_graph)),
        ];

        only_present(values, &self.present)
    }
}

fn present(validated: &Map<String, Value>, fields: &[&'static str]) -> Vec<&'static str> {
    validated
        .keys()
        .filter_map(|key| fields.iter().copied().find(|field| field == key))
        .collect()
}

fn only_present<const N: usize>(values: [(&str, Value); N], present: &[&str]) -> Map<String, Value> {
    values
        .into_iter()
        .filter(|(key, _)| present.contains(key))
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

fn clamp(value: i64, max: i64) -> i64 {
    if value > 0 { value.min(max) } else { max }
}

fn positive_minimum(limits: &[i64]) -> i64 {
    limits.iter().copied().filter(|limit| *limit > 0).min().unwrap_or(0)
}

fn optional_string(data: &Map<String, Value>, key: &str) -> Result<Option<String>, InvalidArgument> {
    match data.get(key) {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(InvalidArgument(format!("{key} must be a string."))),
    }
}

fn optional_nullable_string(data: &Map<String, Value>, key: &str) -> Result<Option<String>, InvalidArgument> {
    match data.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(InvalidArgument(format!("{key} must be a string or null."))),
    }
}

fn optional_int(data: &Map<String, Value>, key: &str) -> Result<Option<i64>, InvalidArgument> {
    let Some(value) = data.get(key) else {
        return Ok(None);
    };
    if let Some(value) = coerce::as_int(value) {
        return Ok(Some(value));
    }

    match value {
        Value::String(text) if is_integer_string(text) => Ok(coerce::to_int(value)),
        _ => Err(InvalidArgument(format!("{key} must be an integer."))),
    }
}

fn optional_bool(data: &Map<String, Value>, key: &str) -> Result<Option<bool>, InvalidArgument> {
    let Some(value) = data.get(key) else {
        return Ok(None);
    };

    match value {
        Value::Bool(flag) => Ok(Some(*flag)),
        Value::String(text) if text == "0" || text == "1" => Ok(Some(text == "1")),
        value => match coerce::as_int(value) {
            Some(number @ (0 | 1)) => Ok(Some(number == 1)),
            _ => Err(InvalidArgument(format!("{key} must be a boolean."))),
        },
    }
}

fn optional_nullable_array(data: &Map<String, Value>, key: &str) -> Result<Option<Value>, InvalidArgument> {
    match data.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) if coerce::is_array(value) => Ok(Some(value.clone())),
        Some(_) => Err(InvalidArgument(format!("{key} must be an array or null."))),
    }
}

fn is_integer_string(text: &str) -> bool {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let digits = text.strip_prefix('-').unwrap_or(text);

    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}
