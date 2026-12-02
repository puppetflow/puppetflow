use laravel::auth::Authenticated;
use laravel::db::{self, col};
use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use super::input::{self, BROWSER_LANGUAGE, LOOKUP_KEY, PRINTABLE_ASCII, Rule};
use super::{error, iso8601, json_status};
use crate::dto::workspace::WorkspaceMutationData;
use crate::models::{Flow, User, Workspace};
use crate::proprietary::authorization::is_instance_admin;
use crate::proprietary::policies::WorkspacePolicy;
use crate::proprietary::services::feature_flags;
use crate::services::auth::identity;
use crate::services::workspace::limits::Limits;
use crate::services::workspace::provisioner;
use crate::support::like::like;

#[derive(serde::Deserialize)]
pub struct WorkspaceParams {
    workspace: String,
}

pub async fn index(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let input = input::all(&request);
    let mut query = Workspace::query().order_by(Workspace::name.asc());
    if !is_instance_admin(&user) {
        let memberships = db::table("user_workspace")
            .select(["workspace_id"])
            .filter(col("user_id").eq(user.id.as_str()));
        query = query
            .filter(Workspace::id.is_in(memberships))
            .filter(Workspace::expires_at.is_null() | Workspace::expires_at.gt(laravel::now().timestamp()));
    }
    if let Some(search) = input::string(&input, "search").filter(|search| !search.is_empty()) {
        let pattern = format!("%{search}%");
        query = query.filter(
            like(Workspace::name, &pattern)?
                | like(Workspace::slug, &pattern)?
                | like(Workspace::lookup_key, &pattern)?
                | like(Workspace::id, &pattern)?,
        );
    }
    let limit = input::integer_or(&input, "limit", 50).clamp(1, 100);

    let mut workspaces = Vec::new();
    for workspace in query.limit(limit as u64).get().await? {
        workspaces.push(serialize(&workspace).await?);
    }

    Ok(Json(Value::Array(workspaces)))
}

pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input = input::all(&request);
    let lookup_key = input.get("lookup_key").filter(|value| !value.is_null()).cloned();
    let mut existing = None;
    if let Some(lookup_key) = &lookup_key {
        let mut alone = Map::new();
        alone.insert("lookup_key".to_owned(), lookup_key.clone());
        input::validate(&alone, vec![("lookup_key", lookup_key_rules(None, false))]).await?;
        existing = Workspace::query()
            .filter(Workspace::lookup_key.eq(lookup_key.as_str().unwrap_or_default()))
            .first()
            .await?;
    }

    let validated = validate_payload(&input, existing.is_none(), existing.as_ref()).await?;
    let blank = blank_workspace()?;
    let data =
        mutation_data(&validated)?.normalized(existing.as_ref().unwrap_or(&blank), &Limits::current().await?, true)?;
    match &existing {
        Some(existing) if !user.can(WorkspacePolicy::update, existing).await? => {
            return Ok(error(403, "Forbidden."));
        }
        None if !WorkspacePolicy::create(&user) => return Ok(error(403, "Forbidden.")),
        _ => {}
    }

    let result = match lookup_key {
        None => provisioner::create(&user, &data, Some(&user), true).await,
        Some(_) => provisioner::upsert_by_lookup_key(&user, &data, &user).await,
    };
    let workspace = match result {
        Ok(workspace) => workspace,
        Err(failure) if is_http_error(&failure) => {
            let message = failure.to_string();
            let message = if message.is_empty() {
                "Workspace limit reached.".to_owned()
            } else {
                message
            };
            return Ok(error(failure.status().as_u16(), &message));
        }
        Err(failure) => return Err(failure),
    };

    identity::remember_workspace(&user, Some(&workspace)).await?;
    let status = if existing.is_some() {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };

    Ok(json_status(status, serialize(&workspace).await?))
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<WorkspaceParams>,
) -> laravel::Result<Response> {
    let workspace = match resolve(&params.workspace).await? {
        Some(workspace) if user.can(WorkspacePolicy::view, &workspace).await? => workspace,
        _ => return Ok(error(404, "Workspace not found.")),
    };

    Ok(Json(serialize(&workspace).await?).into_response())
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<WorkspaceParams>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(workspace) = resolve(&params.workspace).await? else {
        return Ok(error(404, "Workspace not found."));
    };
    if !user.can(WorkspacePolicy::update, &workspace).await? {
        return Ok(error(403, "Forbidden."));
    }

    let input = input::all(&request);
    let validated = validate_payload(&input, false, Some(&workspace)).await?;
    let data = mutation_data(&validated)?.normalized(&workspace, &Limits::current().await?, true)?;
    let workspace = provisioner::update(&workspace, &data).await?;

    Ok(Json(serialize(&workspace).await?).into_response())
}

/// Abort errors from provisioning answer as `{"error": ...}`, like other API errors.
fn is_http_error(failure: &laravel::Error) -> bool {
    failure.status().is_client_error()
        && !failure.is::<InvalidInput>()
        && failure.to_string() != "This action is unauthorized."
}

async fn resolve(identifier: &str) -> laravel::Result<Option<Workspace>> {
    if let Some(workspace) = Workspace::find(identifier.to_owned()).await? {
        return Ok(Some(workspace));
    }

    Workspace::query()
        .filter(Workspace::lookup_key.eq(identifier))
        .first()
        .await
}

fn mutation_data(validated: &Map<String, Value>) -> laravel::Result<WorkspaceMutationData> {
    WorkspaceMutationData::from_validated(validated).map_err(|error| laravel::abort_with(422, error.to_string()))
}

/// The settings a workspace without stored values is clamped against.
fn blank_workspace() -> laravel::Result<Workspace> {
    Ok(Workspace {
        id: String::new(),
        name: String::new(),
        slug: String::new(),
        created_at: None,
        updated_at: None,
        icon_type: String::new(),
        icon_value: None,
        icon_color: None,
        icon_upload_path: None,
        runs_retention_default: 0,
        runs_retention_max: 0,
        viewport_width: 0,
        viewport_height: 0,
        allow_trigger_advertising: false,
        owner_id: String::new(),
        require_two_factor: false,
        default_flow_code: None,
        lookup_key: None,
        default_flow_timeout_seconds: 0,
        max_flow_timeout_seconds: 0,
        max_retries_default: 0,
        max_retries_max: 0,
        default_flow_type: String::new(),
        default_flow_nodal_graph: None.into(),
        debug_log_object_depth: 0,
        debug_log_array_limit: 0,
        expires_at: None,
        keyboard_speed: 0,
        default_user_agent: None,
        default_language: None,
        flow_run_access_follows_visibility: false,
        click_markers_enabled: false,
        owner: Default::default(),
        __connection: Default::default(),
    })
}

/// The payload, with `preferences` and `appearance` flattened into it, checked and reduced to
/// the fields that have rules.
async fn validate_payload(
    input: &Map<String, Value>,
    require_name: bool,
    workspace: Option<&Workspace>,
) -> laravel::Result<Map<String, Value>> {
    let mut payload = Map::new();
    for group in ["preferences", "appearance"] {
        if let Some(Value::Object(values)) = input.get(group) {
            payload.extend(values.clone());
        }
    }
    for (key, value) in input {
        if key != "preferences" && key != "appearance" {
            payload.insert(key.clone(), value.clone());
        }
    }

    let rules = workspace_rules(require_name, workspace);
    let fields: Vec<&str> = rules.iter().map(|(field, _)| *field).collect();
    let validated = payload
        .iter()
        .filter(|(key, _)| fields.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    input::validate(&payload, rules).await?;

    Ok(validated)
}

fn workspace_rules(require_name: bool, workspace: Option<&Workspace>) -> Vec<(&'static str, Vec<Rule>)> {
    let bounded = |min: i64, max: i64| vec![Rule::Sometimes, Rule::Integer, Rule::Min(min), Rule::Max(max)];

    vec![
        (
            "name",
            vec![
                if require_name { Rule::Required } else { Rule::Sometimes },
                Rule::String,
                Rule::Max(255),
            ],
        ),
        ("lookup_key", lookup_key_rules(workspace, true)),
        ("expires_at", vec![Rule::Sometimes, Rule::Nullable, Rule::Date]),
        ("runs_retention_default", bounded(0, 100_000)),
        ("runs_retention_max", bounded(0, 100_000)),
        ("default_flow_timeout_seconds", bounded(0, 9_999_999)),
        ("max_flow_timeout_seconds", bounded(0, 9_999_999)),
        ("max_retries_default", bounded(0, 255)),
        ("max_retries_max", bounded(0, 255)),
        ("viewport_width", bounded(320, 3840)),
        ("viewport_height", bounded(200, 2160)),
        ("keyboard_speed", bounded(0, 10_000)),
        (
            "default_user_agent",
            vec![
                Rule::Sometimes,
                Rule::Nullable,
                Rule::String,
                Rule::Max(512),
                Rule::Regex(&PRINTABLE_ASCII),
            ],
        ),
        (
            "default_language",
            vec![
                Rule::Sometimes,
                Rule::Nullable,
                Rule::String,
                Rule::Max(crate::support::browser_language::MAX_LENGTH as i64),
                Rule::Regex(&BROWSER_LANGUAGE),
            ],
        ),
        ("click_markers_enabled", vec![Rule::Sometimes, Rule::Boolean]),
        ("icon_type", vec![Rule::Sometimes, Rule::one_of(["emoji", "color"])]),
        ("icon_value", vec![Rule::Nullable, Rule::String, Rule::Max(100)]),
        ("icon_color", vec![Rule::Nullable, Rule::String, Rule::Max(7)]),
        ("allow_trigger_advertising", vec![Rule::Sometimes, Rule::Boolean]),
        (
            "flow_run_access_follows_visibility",
            vec![Rule::Sometimes, Rule::Boolean],
        ),
        ("require_two_factor", vec![Rule::Sometimes, Rule::Boolean]),
        (
            "default_flow_code",
            vec![Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(65_000)],
        ),
    ]
}

fn lookup_key_rules(workspace: Option<&Workspace>, enforce_unique: bool) -> Vec<Rule> {
    let mut rules = vec![
        Rule::Sometimes,
        Rule::Nullable,
        Rule::String,
        Rule::Max(255),
        Rule::Regex(&LOOKUP_KEY),
    ];
    if enforce_unique {
        rules.push(Rule::unique(
            "workspaces",
            "lookup_key",
            workspace.map(|workspace| workspace.id.clone()),
            Vec::new(),
        ));
    }

    rules
}

async fn serialize(workspace: &Workspace) -> laravel::Result<Value> {
    let owner_exists = User::query().filter(User::id.eq(&workspace.owner_id)).exists().await?;
    let flows_count = Flow::query()
        .filter(Flow::workspace_id.eq(&workspace.id))
        .count()
        .await?;
    let users_count = db::table("user_workspace")
        .filter(col("workspace_id").eq(workspace.id.as_str()))
        .count()
        .await?;
    let require_two_factor =
        feature_flags::enabled("two_factor_enforcement_enabled").await? && workspace.require_two_factor;

    Ok(json!({
        "id": workspace.id,
        "name": workspace.name,
        "slug": workspace.slug,
        "lookup_key": workspace.lookup_key,
        "owner_id": owner_exists.then_some(&workspace.owner_id),
        "expires_at": iso8601(workspace.expires_at.as_ref()),
        "preferences": {
            "runs_retention_default": workspace.runs_retention_default,
            "runs_retention_max": workspace.runs_retention_max,
            "default_flow_timeout_seconds": workspace.default_flow_timeout_seconds,
            "max_flow_timeout_seconds": workspace.max_flow_timeout_seconds,
            "max_retries_default": workspace.max_retries_default,
            "max_retries_max": workspace.max_retries_max,
            "viewport_width": workspace.viewport_width,
            "viewport_height": workspace.viewport_height,
            "keyboard_speed": workspace.keyboard_speed,
            "default_user_agent": workspace.default_user_agent,
            "default_language": workspace.default_language,
            "click_markers_enabled": workspace.click_markers_enabled,
            "allow_trigger_advertising": workspace.allow_trigger_advertising,
            "flow_run_access_follows_visibility": workspace.flow_run_access_follows_visibility,
            "require_two_factor": require_two_factor,
            "default_flow_code": workspace.default_flow_code,
        },
        "appearance": {
            "icon_type": workspace.icon_type,
            "icon_value": workspace.icon_value,
            "icon_color": workspace.icon_color,
            "icon_url": workspace.icon_url()?,
        },
        "flows_count": flows_count,
        "users_count": users_count,
        "created_at": iso8601(workspace.created_at.as_ref()),
        "updated_at": iso8601(workspace.updated_at.as_ref()),
    }))
}
