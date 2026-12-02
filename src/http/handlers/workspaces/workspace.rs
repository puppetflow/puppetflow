use std::collections::HashMap;
use std::sync::LazyLock;

use laravel::auth::Authenticated;
use laravel::db::{self, col};
use laravel::http::UploadedFile;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::{
    DatabaseRules, Field, InvalidInput, Rule, RuleError, Rules, Sometimes, ValidatesRequest, ValidationRule,
};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::config::puppetflow::Puppetflow;
use crate::dto::workspace::WorkspaceMutationData;
use crate::http::handlers::workspaces::shared::{iso8601, names, send_invitation, serialize_proxies, summary};
use crate::http::{CurrentContext, FlashMessage};
use crate::models::{
    Flow, McpAccessToken, McpOauthClient, McpOauthConnection, RegistrationRequest, User, Workspace,
    WorkspaceInvitation, WorkspaceMcpSetting, WorkspaceProxy,
};
use crate::proprietary::authorization::is_instance_admin;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_view};
use crate::proprietary::http::handlers::workspaces::private_libraries;
use crate::proprietary::models::{PrivateLibrary, WorkspaceTeam};
use crate::proprietary::policies::{WorkspacePolicy, WorkspaceTeamPolicy};
use crate::proprietary::services::feature_flags;
use crate::rules::{Boolean, ValidNodalGraph};
use crate::services::auth::{identity, session};
use crate::services::mcp::tool_service;
use crate::services::storage::uploads;
use crate::services::workspace::invitation::{self, Invited};
use crate::services::workspace::limits::Limits;
use crate::services::workspace::{cascade, managed_proxies, membership, provisioner, registration_approval};
use crate::support::json::format as php_date;
use crate::support::like::like;
use crate::support::{browser_language, identity_email};

const SAFE_REDIRECT_PREFIXES: [&str; 11] = [
    "/",
    "/flows",
    "/variables",
    "/ai-models",
    "/channels",
    "/mailboxes",
    "/snippets",
    "/workspace/",
    "/integrations",
    "/admin/",
    "/profile",
];

static RESOURCE_IDENTIFIER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:",
        r"(?:/|=)(?:flow|team|snip|chan|aim|intg|act|work|mbwa|var|fld|user|mbox|trig)_[A-Z0-9]{12}(?:[/?&#]|\n?\z)",
        r"|/(?:",
        r"[0-9]+",
        r"|[0-9A-HJKMNP-TV-Z]{26}",
        r"|[0-9A-F]{8}-[0-9A-F]{4}-[1-5][0-9A-F]{3}-[89AB][0-9A-F]{3}-[0-9A-F]{12}",
        r")(?:[/?#]|\n?\z)",
        r")",
    ))
    .expect("the resource identifier pattern is valid")
});

#[laravel::input]
pub struct StoreWorkspace {
    #[validate(required, max_length(255))]
    pub name: String,
    #[validate(date)]
    pub expires_at: Sometimes<Option<String>>,
}

impl ValidatesRequest for StoreWorkspace {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        Ok(request
            .user::<User>()
            .await?
            .is_some_and(|user| WorkspacePolicy::create(&user)))
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        if request
            .user::<User>()
            .await?
            .is_some_and(|user| is_instance_admin(&user))
        {
            return Ok(rules);
        }

        Ok(rules.field("expires_at", [Rule::prohibited()]))
    }
}

#[laravel::input]
pub struct UpdateWorkspace {
    #[validate(max_length(255))]
    name: Sometimes<String>,
    #[validate(max_length(255), regex(r"\A[a-z][a-z0-9_-]*\n?\z"))]
    lookup_key: Sometimes<Option<String>>,
    #[validate(min_value(0), max_value(100000))]
    runs_retention_default: Sometimes<i64>,
    #[validate(min_value(0), max_value(100000))]
    runs_retention_max: Sometimes<i64>,
    #[validate(min_value(0), max_value(9999999))]
    default_flow_timeout_seconds: Sometimes<i64>,
    #[validate(min_value(0), max_value(9999999))]
    max_flow_timeout_seconds: Sometimes<i64>,
    #[validate(min_value(0), max_value(255))]
    max_retries_default: Sometimes<i64>,
    #[validate(min_value(0), max_value(255))]
    max_retries_max: Sometimes<i64>,
    #[validate(min_value(320), max_value(3840))]
    viewport_width: Sometimes<i64>,
    #[validate(min_value(200), max_value(2160))]
    viewport_height: Sometimes<i64>,
    #[validate(min_value(0), max_value(10000))]
    keyboard_speed: Sometimes<i64>,
    #[validate(max_length(512), regex(r"\A[\x20-\x7E]+\n?\z"))]
    default_user_agent: Sometimes<Option<String>>,
    #[validate(max_length(64))]
    default_language: Sometimes<Option<String>>,
    click_markers_enabled: Sometimes<bool>,
    #[validate(between(0, 20))]
    debug_log_object_depth: Sometimes<i64>,
    #[validate(between(1, 1000))]
    debug_log_array_limit: Sometimes<i64>,
    #[validate(one_of("emoji", "color", "upload"))]
    icon_type: Sometimes<String>,
    #[validate(max_length(100))]
    icon_value: Sometimes<Option<String>>,
    #[validate(max_length(7))]
    icon_color: Sometimes<Option<String>>,
    allow_trigger_advertising: Sometimes<bool>,
    flow_run_access_follows_visibility: Sometimes<bool>,
    require_two_factor: Sometimes<bool>,
    #[validate(one_of("code", "nodal"))]
    default_flow_type: Sometimes<String>,
    #[validate(max_length(65000))]
    default_flow_code: Sometimes<Option<String>>,
    default_flow_nodal_graph: Sometimes<Option<Value>>,
}

impl ValidatesRequest for UpdateWorkspace {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let Some(workspace) = Workspace::find(current_workspace_id(request)?).await? else {
            return Ok(false);
        };

        user.can(WorkspacePolicy::update, &workspace).await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let language =
            Rule::regex(browser_language::PATTERN).map_err(|error| laravel::Error::msg(error.to_string()))?;

        Ok(rules
            .field(
                "lookup_key",
                [Rule::unique(Workspace::lookup_key).ignore(current_workspace_id(request)?)],
            )
            .field("default_language", [language])
            .field(
                "default_flow_nodal_graph",
                [Rule::custom(IsArray), Rule::custom(ValidNodalGraph::flow())],
            ))
    }
}

impl UpdateWorkspace {
    fn validated(&self) -> Map<String, Value> {
        let mut validated = Map::new();
        put(&mut validated, "name", &self.name);
        put(&mut validated, "lookup_key", &self.lookup_key);
        put(&mut validated, "runs_retention_default", &self.runs_retention_default);
        put(&mut validated, "runs_retention_max", &self.runs_retention_max);
        put(
            &mut validated,
            "default_flow_timeout_seconds",
            &self.default_flow_timeout_seconds,
        );
        put(
            &mut validated,
            "max_flow_timeout_seconds",
            &self.max_flow_timeout_seconds,
        );
        put(&mut validated, "max_retries_default", &self.max_retries_default);
        put(&mut validated, "max_retries_max", &self.max_retries_max);
        put(&mut validated, "viewport_width", &self.viewport_width);
        put(&mut validated, "viewport_height", &self.viewport_height);
        put(&mut validated, "keyboard_speed", &self.keyboard_speed);
        put(&mut validated, "default_user_agent", &self.default_user_agent);
        put(&mut validated, "default_language", &self.default_language);
        put(&mut validated, "click_markers_enabled", &self.click_markers_enabled);
        put(&mut validated, "debug_log_object_depth", &self.debug_log_object_depth);
        put(&mut validated, "debug_log_array_limit", &self.debug_log_array_limit);
        put(&mut validated, "icon_type", &self.icon_type);
        put(&mut validated, "icon_value", &self.icon_value);
        put(&mut validated, "icon_color", &self.icon_color);
        put(
            &mut validated,
            "allow_trigger_advertising",
            &self.allow_trigger_advertising,
        );
        put(
            &mut validated,
            "flow_run_access_follows_visibility",
            &self.flow_run_access_follows_visibility,
        );
        put(&mut validated, "require_two_factor", &self.require_two_factor);
        put(&mut validated, "default_flow_type", &self.default_flow_type);
        put(&mut validated, "default_flow_code", &self.default_flow_code);
        put(
            &mut validated,
            "default_flow_nodal_graph",
            &self.default_flow_nodal_graph,
        );

        validated
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct TransferOwnership {
    #[validate(required, exists(User::id))]
    owner_id: String,
}

#[laravel::input]
pub struct AddMember {
    #[validate(required, email)]
    email: String,
    #[validate(required)]
    role: String,
    #[validate(Boolean)]
    can_create_workspace: Sometimes<Option<bool>>,
}

impl ValidatesRequest for AddMember {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        Ok(request.authenticated().await?)
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("role", [Rule::one_of(member_roles().await?)]))
    }
}

#[laravel::input]
pub struct UpdateMember {
    #[validate(required)]
    role: String,
    #[validate(Boolean)]
    can_create_workspace: Sometimes<Option<bool>>,
}

impl ValidatesRequest for UpdateMember {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        Ok(request.authenticated().await?)
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("role", [Rule::one_of(member_roles().await?)]))
    }
}

#[laravel::input]
pub struct ValidateInvitation {
    #[validate(required)]
    role: String,
}

impl ValidatesRequest for ValidateInvitation {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        Ok(request.authenticated().await?)
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("role", [Rule::one_of(member_roles().await?)]))
    }
}

#[laravel::input]
pub struct RemoveMembers {
    #[validate(required, min_items(1), distinct)]
    user_ids: Vec<String>,
}

impl ValidatesRequest for RemoveMembers {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        Ok(request.authenticated().await?)
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.each_value("user_ids", [Rule::exists(User::id)]))
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateIcon {
    #[validate(required, mimes("jpg", "jpeg", "png", "gif", "webp"), max_kilobytes(2048))]
    icon: UploadedFile,
}

/// Whether the request sent `can_create_workspace` at all, which only instance admins may do.
#[laravel::input]
struct MemberFlags {
    can_create_workspace: Sometimes<Option<Value>>,
}

#[laravel::input]
struct SwitchWorkspace {
    redirect: Option<String>,
}

#[laravel::query]
pub struct SwitchQuery {
    redirect: Option<String>,
}

#[laravel::query]
pub struct UsersSearch {
    id: Option<String>,
    q: Option<String>,
}

/// The `array` rule: a sent value must be a list or a map.
struct IsArray;

impl ValidationRule for IsArray {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        match field.value {
            None | Some(laravel::validation::InputValue::Null) => Ok(()),
            Some(laravel::validation::InputValue::Array(_) | laravel::validation::InputValue::Object(_)) => Ok(()),
            Some(_) => Err(field.reject("The default flow nodal graph field must be an array.")),
        }
    }
}

#[derive(db::FromRow)]
struct MemberPivot {
    workspace_id: String,
    user_id: String,
    role: String,
    created_at: Option<Timestamp>,
    updated_at: Option<Timestamp>,
}

#[derive(db::FromRow)]
struct TeamPivot {
    team_id: String,
    user_id: String,
    workspace_id: String,
    created_at: Option<Timestamp>,
    updated_at: Option<Timestamp>,
}

pub async fn create(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    user.authorize(WorkspacePolicy::create, ()).await?;
    feature_flags::abort_if_workspace_limit_reached().await?;

    Ok(inertia::render("Workspace/WorkspaceCreate/WorkspaceCreate", props! {}))
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    current: Session,
    request: Request,
) -> laravel::Result<Redirect> {
    let form: StoreWorkspace = request.validate().await?;
    user.authorize(WorkspacePolicy::create, ()).await?;
    feature_flags::abort_if_workspace_limit_reached().await?;

    let mut validated = Map::new();
    validated.insert("name".to_owned(), json!(form.name));
    put(&mut validated, "expires_at", &form.expires_at);
    let workspace = provisioner::create(&user, &mutation_data(&validated)?, Some(&user), true).await?;

    current.put(session::CURRENT_WORKSPACE, &workspace.id);
    identity::remember_workspace(&user, Some(&workspace)).await?;

    Ok(Redirect::to(session::dashboard_url()).with_success("Workspace created."))
}

pub async fn switch(
    Authenticated(user): Authenticated<User>,
    current: Session,
    workspace: Workspace,
    request: Request,
) -> laravel::Result<Redirect> {
    user.authorize(WorkspacePolicy::view, &workspace).await?;

    current.put(session::CURRENT_WORKSPACE, &workspace.id);
    identity::remember_workspace(&user, Some(&workspace)).await?;

    let body: SwitchWorkspace = request.parse()?;
    let redirect = match body.redirect {
        Some(redirect) => redirect,
        None => request
            .query::<SwitchQuery>()
            .await?
            .redirect
            .unwrap_or_else(|| "/".to_owned()),
    };

    let is_safe = SAFE_REDIRECT_PREFIXES.iter().any(|prefix| {
        if *prefix == "/" {
            redirect == "/"
        } else {
            redirect.starts_with(prefix)
        }
    });
    if !is_safe || RESOURCE_IDENTIFIER.is_match(&redirect) {
        return Ok(Redirect::to(session::dashboard_url()));
    }

    Ok(Redirect::to(laravel::url::to(&redirect)))
}

pub async fn settings(context: CurrentContext) -> laravel::Result<Page> {
    let CurrentContext {
        user,
        workspace,
        authorization,
    } = context;
    user.authorize(WorkspacePolicy::view, &workspace).await?;
    managed_proxies::sync_for_workspace(&workspace).await?;

    let is_owner = workspace.owner_id == user.id;
    let is_workspace_admin = user.can(WorkspacePolicy::update, &workspace).await?;
    let private_libraries_enabled = feature_flags::enabled("private_libraries_enabled").await?;
    let mcp_enabled = feature_flags::enabled("mcp_enabled").await?;
    let mcp_setting = if mcp_enabled {
        mcp_setting(&workspace, is_workspace_admin).await?
    } else {
        None
    };
    let default_mcp_tool_names = tool_service::default_tool_names().await?;

    let proxies = WorkspaceProxy::query()
        .filter(shared_view(
            &authorization,
            &SharedColumns::of("workspace_proxies")
                .scope("visibility")
                .always_visible("managed_by_env"),
        ))
        .order_by(WorkspaceProxy::label.asc())
        .get()
        .await?;

    let private_libraries = if private_libraries_enabled {
        let libraries = PrivateLibrary::query()
            .filter(PrivateLibrary::stale.eq(false))
            .filter(shared_view(
                &authorization,
                &SharedColumns::of("private_libraries").scope("visibility"),
            ))
            .order_by(PrivateLibrary::label.asc())
            .get()
            .await?;

        private_libraries::serialize_all(&libraries, true).await?
    } else {
        Vec::new()
    };

    let teams: Vec<Value> = if is_workspace_admin {
        WorkspaceTeam::query()
            .filter(WorkspaceTeam::workspace_id.eq(&workspace.id))
            .order_by(WorkspaceTeam::name.asc())
            .get()
            .await?
            .iter()
            .map(|team| json!({ "id": team.id, "name": team.name }))
            .collect()
    } else {
        Vec::new()
    };

    let mcp_settings = match &mcp_setting {
        Some(setting) => json!({
            "enabled": setting.enabled,
            "include_unexposed_flow_previews": setting.include_unexposed_flow_previews,
            "enabled_tools": tool_service::configured_tool_names(setting).await?,
        }),
        None => json!({
            "enabled": true,
            "include_unexposed_flow_previews": false,
            "enabled_tools": default_mcp_tool_names,
        }),
    };

    let manages_mcp = mcp_enabled && is_workspace_admin;
    let mcp_tools = if manages_mcp {
        tool_service::all_tools()
            .await?
            .iter()
            .map(|tool| {
                let name = tool.get("name").and_then(Value::as_str).unwrap_or_default();
                let description = tool.get("description").and_then(Value::as_str).unwrap_or_default();

                json!({
                    "name": name,
                    "description": tool_service::human_description(name, description),
                    "enabled_by_default": default_mcp_tool_names.iter().any(|default| default == name),
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    let (mcp_tokens, mcp_oauth_clients, mcp_oauth_connections) = if manages_mcp {
        (
            mcp_tokens(&workspace).await?,
            mcp_oauth_clients(&workspace).await?,
            mcp_oauth_connections(&workspace).await?,
        )
    } else {
        (Vec::new(), Vec::new(), Vec::new())
    };
    let mcp_flows = if mcp_enabled {
        let flows = Flow::query()
            .filter(shared_view(
                &authorization,
                &SharedColumns::of("flows").owner("owner_id").scope("visibility"),
            ))
            .order_by(Flow::name.asc())
            .get()
            .await?;

        serialize_mcp_flows(&flows).await?
    } else {
        Vec::new()
    };

    let mut workspace_json = workspace.to_array()?;
    let owner = match User::find(workspace.owner_id.clone()).await? {
        Some(owner) => json!({
            "id": owner.id,
            "name": owner.name,
            "icon_type": owner.icon_type,
            "icon_value": owner.icon_value,
            "icon_color": owner.icon_color,
            "avatar_path": owner.avatar_path,
            "updated_at": owner.updated_at.as_ref().map(php_date),
            "icon_url": owner.icon_url()?,
        }),
        None => Value::Null,
    };
    workspace_json.insert("owner".to_owned(), owner);

    let mcp_broker_endpoint = laravel::config().section::<Puppetflow>().mcp_broker.endpoint.clone();

    Ok(inertia::render(
        "Workspace/WorkspaceSettings/WorkspaceSettings",
        props! {
            workspace => workspace_json,
            isWorkspaceAdmin => is_workspace_admin,
            isOwner => is_owner || is_instance_admin(&user),
            proxies => serialize_proxies(&proxies).await?,
            privateLibrariesEnabled => private_libraries_enabled,
            mcpEnabled => mcp_enabled,
            privateLibraries => private_libraries,
            teams => teams,
            mcpBrokerEndpoint => mcp_broker_endpoint,
            mcpEndpoint => laravel::url::to("/api/mcp-server/http"),
            mcpInstanceOauthEndpoint => laravel::url::to("/mcp"),
            mcpOauthEndpoint => laravel::url::to(&format!("/api/workspaces/{}/mcp-server/http", workspace.id)),
            mcpOauthAuthorizeUrl => laravel::url::to("/oauth/authorize"),
            mcpOauthTokenUrl => laravel::url::to("/oauth/token"),
            mcpSettings => mcp_settings,
            mcpTools => mcp_tools,
            mcpTokens => mcp_tokens,
            mcpOauthClients => mcp_oauth_clients,
            mcpOauthConnections => mcp_oauth_connections,
            mcpFlows => mcp_flows,
        },
    ))
}

pub async fn members(context: CurrentContext) -> laravel::Result<Page> {
    let CurrentContext {
        user: current_user,
        workspace,
        authorization,
    } = context;
    let (pivots, users) = workspace_members(&workspace.id).await?;
    current_user.authorize(WorkspacePolicy::view, &workspace).await?;

    let is_admin = current_user.can(WorkspacePolicy::manage_members, &workspace).await?;
    let sharing_roles_enabled = feature_flags::sharing_roles_enabled().await?;
    let can_view_team_invitations = sharing_roles_enabled && authorization.workspace_role.as_deref() == Some("manager");

    let pending_invitations = if is_admin || can_view_team_invitations {
        pending_invitations(&workspace.id, (!is_admin).then_some(&authorization.team_ids)).await?
    } else {
        Vec::new()
    };

    let caller_role = if is_instance_admin(&current_user) {
        "admin".to_owned()
    } else if sharing_roles_enabled {
        pivots
            .iter()
            .find(|pivot| pivot.user_id == current_user.id)
            .map_or_else(|| "member".to_owned(), |pivot| pivot.role.clone())
    } else {
        "member".to_owned()
    };

    let flow_counts_by_owner = counts(
        db::table("flows")
            .filter(col("workspace_id").eq(workspace.id.as_str()))
            .pluck::<String>("owner_id")
            .await?,
    );

    let teams = if feature_flags::teams_enabled().await? {
        let mut query = WorkspaceTeam::query()
            .filter(WorkspaceTeam::workspace_id.eq(&workspace.id))
            .order_by(WorkspaceTeam::name.asc());
        if !is_admin {
            query = query.filter(WorkspaceTeam::id.is_in(&authorization.team_ids));
        }

        query.get().await?
    } else {
        Vec::new()
    };

    let flow_counts_by_team = counts(
        db::table("flows")
            .filter(col("workspace_id").eq(workspace.id.as_str()))
            .filter(col("visibility").eq("team"))
            .filter(col("team_id").is_not_null())
            .pluck::<String>("team_id")
            .await?,
    );
    let teams_json = serialize_teams(&current_user, &teams, &pivots, &flow_counts_by_team).await?;

    let visible_user_ids: Option<Vec<String>> = if caller_role == "manager" {
        Some(
            db::table("team_user")
                .filter(col("workspace_id").eq(workspace.id.as_str()))
                .filter(col("team_id").is_in(authorization.team_ids.clone()))
                .pluck::<String>("user_id")
                .await?,
        )
    } else {
        None
    };

    let mut members = Vec::new();
    for pivot in &pivots {
        if visible_user_ids
            .as_ref()
            .is_some_and(|visible| !visible.contains(&pivot.user_id))
        {
            continue;
        }
        let Some(user) = users.get(&pivot.user_id) else {
            continue;
        };

        members.push(json!({
            "id": user.id,
            "name": user.name,
            "email": user.email,
            "role": user.role,
            "can_create_workspace": user.can_create_workspace,
            "avatar_path": user.avatar_path,
            "icon_type": user.icon_type,
            "icon_value": user.icon_value,
            "icon_color": user.icon_color,
            "updated_at": user.updated_at.as_ref().map(php_date),
            "flows_count": flow_counts_by_owner.get(&user.id).copied().unwrap_or(0),
            "icon_url": user.icon_url()?,
            "pivot": member_pivot(pivot),
        }));
    }
    let mut workspace_json = workspace.to_array()?;
    workspace_json.insert("users".to_owned(), Value::Array(members));

    let registration_requests: Vec<Value> = if is_admin {
        RegistrationRequest::query()
            .order_by(RegistrationRequest::created_at.desc())
            .get()
            .await?
            .iter()
            .map(|request| {
                json!({
                    "id": request.id,
                    "name": request.name,
                    "email": request.email,
                    "email_verified_at": request.email_verified_at.as_ref().map(php_date),
                    "origin": request.origin,
                    "created_at": request.created_at.as_ref().map(php_date),
                })
            })
            .collect()
    } else {
        Vec::new()
    };

    Ok(inertia::render(
        "Workspace/WorkspaceMembers/WorkspaceMembers",
        props! {
            workspace => workspace_json,
            isWorkspaceAdmin => is_admin,
            callerWorkspaceRole => caller_role,
            canCreateTeam => current_user.can(WorkspaceTeamPolicy::create, &workspace).await?,
            pendingInvitations => pending_invitations,
            registrationRequests => registration_requests,
            teams => teams_json,
        },
    ))
}

pub async fn users_search(
    context: CurrentContext,
    Query(search): Query<UsersSearch>,
) -> laravel::Result<Json<Vec<Value>>> {
    let CurrentContext {
        user,
        workspace,
        authorization,
    } = context;
    user.authorize(WorkspacePolicy::view, &workspace).await?;

    let pivots: Vec<MemberPivot> = db::table("user_workspace")
        .select(["workspace_id", "user_id", "role", "created_at", "updated_at"])
        .filter(col("workspace_id").eq(workspace.id.as_str()))
        .get()
        .await?;
    let mut query =
        User::query().filter(User::id.is_in(pivots.iter().map(|pivot| pivot.user_id.clone()).collect::<Vec<_>>()));

    let restricted = feature_flags::sharing_roles_enabled().await?
        && authorization.workspace_role.as_deref() == Some("manager")
        && !authorization.is_instance_admin();
    if restricted {
        let visible_user_ids: Vec<String> = db::table("team_user")
            .filter(col("workspace_id").eq(workspace.id.as_str()))
            .filter(col("team_id").is_in(authorization.team_ids.clone()))
            .pluck::<String>("user_id")
            .await?;
        query = query.filter(User::id.is_in(visible_user_ids));
    }

    if let Some(id) = search.id.filter(|id| !id.is_empty()) {
        query = query.filter(User::id.eq(id));
    } else if let Some(search) = search.q.filter(|search| !search.is_empty()) {
        let pattern = format!("%{search}%");
        query = query.filter(like(User::name, &pattern)? | like(User::email, &pattern)?);
    }

    let users = query.order_by(User::name.asc()).limit(50).get().await?;

    Ok(Json(
        users
            .iter()
            .filter_map(|user| {
                let pivot = pivots.iter().find(|pivot| pivot.user_id == user.id)?;

                Some(json!({
                    "id": user.id,
                    "name": user.name,
                    "email": user.email,
                    "workspace_role": pivot.role,
                    "icon_url": null,
                    "pivot": member_pivot(pivot),
                }))
            })
            .collect(),
    ))
}

pub async fn transfer_ownership(context: CurrentContext, request: Request) -> laravel::Result<Redirect> {
    let CurrentContext { user, workspace, .. } = context;
    user.authorize(WorkspacePolicy::transfer_ownership, &workspace).await?;
    let form: TransferOwnership = request.validate().await?;

    let new_owner = User::query()
        .filter(User::id.eq(&form.owner_id))
        .filter(is_member_of(&workspace.id))
        .first()
        .await?
        .or_abort(404)?;
    provisioner::transfer_ownership(&workspace, &new_owner, Some(&user)).await?;

    Ok(Redirect::back().with_success(format!("Ownership transferred to {}.", new_owner.name)))
}

pub async fn update(context: CurrentContext, request: Request) -> laravel::Result<Redirect> {
    let CurrentContext { user, workspace, .. } = context;
    let form: UpdateWorkspace = request.validate().await?;
    user.authorize(WorkspacePolicy::update, &workspace).await?;

    let data = mutation_data(&form.validated())?.normalized(&workspace, &Limits::current().await?, false)?;
    provisioner::update(&workspace, &data).await?;

    Ok(Redirect::back().with_success("Workspace updated."))
}

pub async fn add_member(context: CurrentContext, request: Request) -> laravel::Result<Redirect> {
    let CurrentContext { user, workspace, .. } = context;
    user.authorize(WorkspacePolicy::manage_members, &workspace).await?;
    abort_unless_admin_sets_workspace_creation(&request, &user)?;
    let form: AddMember = request.validate().await?;

    if form.role == "admin" {
        user.authorize(WorkspacePolicy::update, &workspace).await?;
    }

    let email = identity_email::normalize(&form.email);
    let invited = invitation::invite_or_attach(
        &workspace,
        &email,
        &form.role,
        &user,
        form.can_create_workspace.present().copied().flatten(),
        Some(&user),
        None,
    )
    .await?;
    let Invited::Invitation(invitation) = invited else {
        return Ok(Redirect::back().with_success("Member added."));
    };

    if let Err(error) = send_invitation(&invitation).await {
        return Ok(invite_error(&error));
    }

    Ok(Redirect::back().with_success(format!("Invitation sent to {email}.")))
}

pub async fn resend_invitation(
    context: CurrentContext,
    Params(invitation_id): Params<i64>,
) -> laravel::Result<Redirect> {
    let CurrentContext { user, workspace, .. } = context;
    let invitation = WorkspaceInvitation::query()
        .filter(WorkspaceInvitation::id.eq(invitation_id))
        .filter(WorkspaceInvitation::workspace_id.eq(&workspace.id))
        .filter(WorkspaceInvitation::expires_at.gt(laravel::now().timestamp()))
        .first()
        .await?
        .or_abort(404)?;

    let renewed = match invitation::renew(&invitation, Some(&user)).await {
        Ok(renewed) => renewed,
        Err(error) => return Ok(invite_error(&error)),
    };
    if let Err(error) = send_invitation(&renewed).await {
        return Ok(invite_error(&error));
    }

    Ok(Redirect::back().with_success(format!("Invitation resent to {}.", renewed.email)))
}

pub async fn cancel_invitation(
    context: CurrentContext,
    Params(invitation_id): Params<i64>,
) -> laravel::Result<Redirect> {
    let CurrentContext { user, workspace, .. } = context;
    let invitation = WorkspaceInvitation::query()
        .filter(WorkspaceInvitation::id.eq(invitation_id))
        .filter(WorkspaceInvitation::workspace_id.eq(&workspace.id))
        .first()
        .await?
        .or_abort(404)?;
    invitation::cancel(&invitation, Some(&user)).await?;

    Ok(Redirect::back().with_success("Invitation cancelled."))
}

pub async fn validate_invitation(
    context: CurrentContext,
    Params(invitation_id): Params<i64>,
    request: Request,
) -> laravel::Result<Redirect> {
    let CurrentContext {
        user: actor, workspace, ..
    } = context;
    let form: ValidateInvitation = request.validate().await?;

    let invitation = WorkspaceInvitation::query()
        .filter(WorkspaceInvitation::id.eq(invitation_id))
        .filter(WorkspaceInvitation::workspace_id.eq(&workspace.id))
        .filter(WorkspaceInvitation::registration_submitted_at.is_not_null())
        .first()
        .await?
        .or_abort(404)?;
    let is_workspace_admin = actor.can(WorkspacePolicy::manage_members, &workspace).await?;
    let role = if is_workspace_admin {
        form.role.as_str()
    } else {
        "member"
    };

    if role == "admin" {
        actor.authorize(WorkspacePolicy::update, &workspace).await?;
    }

    let provisioned = invitation::provision_user(&invitation, Some(&actor), Some(role)).await?;
    let message = if provisioned.created {
        format!("Account created and added to workspace for {}.", invitation.email)
    } else {
        format!("Workspace membership updated for {}.", provisioned.user.email)
    };

    Ok(Redirect::back().with_success(message))
}

pub async fn approve_registration_request(
    context: CurrentContext,
    Params(registration_request_id): Params<i64>,
) -> laravel::Result<Redirect> {
    let CurrentContext { user, workspace, .. } = context;
    user.authorize(WorkspacePolicy::manage_members, &workspace).await?;

    let pending = RegistrationRequest::find(registration_request_id)
        .await?
        .or_abort(404)?;
    registration_approval::approve(&pending, &[(workspace.id.clone(), "member".to_owned())], &user, false).await?;

    Ok(Redirect::back().with_success("Invitation request approved and added to this workspace."))
}

pub async fn reject_registration_request(
    context: CurrentContext,
    Params(registration_request_id): Params<i64>,
) -> laravel::Result<Redirect> {
    let CurrentContext { user, workspace, .. } = context;
    user.authorize(WorkspacePolicy::manage_members, &workspace).await?;

    let pending = RegistrationRequest::find(registration_request_id)
        .await?
        .or_abort(404)?;
    registration_approval::reject(&pending).await?;

    Ok(Redirect::back().with_success("Invitation request rejected."))
}

pub async fn update_member(
    context: CurrentContext,
    Params(user_id): Params<String>,
    request: Request,
) -> laravel::Result<Redirect> {
    let CurrentContext {
        user: actor, workspace, ..
    } = context;
    actor.authorize(WorkspacePolicy::manage_members, &workspace).await?;
    let can_create_workspace = abort_unless_admin_sets_workspace_creation(&request, &actor)?;
    let form: UpdateMember = request.validate().await?;

    let user = User::query()
        .filter(User::id.eq(&user_id))
        .first()
        .await?
        .or_abort(404)?;
    membership::change_role(
        &workspace,
        &user,
        &form.role,
        Some(&actor),
        can_create_workspace.then(|| form.can_create_workspace.present().copied().flatten().unwrap_or(false)),
    )
    .await?;

    Ok(Redirect::back().with_success("Member updated."))
}

pub async fn remove_member(context: CurrentContext, Params(user_id): Params<String>) -> laravel::Result<Redirect> {
    let CurrentContext {
        user: actor, workspace, ..
    } = context;
    actor.authorize(WorkspacePolicy::manage_members, &workspace).await?;

    let user = User::query()
        .filter(User::id.eq(&user_id))
        .first()
        .await?
        .or_abort(404)?;
    membership::remove(&workspace, &user, Some(&actor)).await?;

    Ok(Redirect::back().with_success("Member removed."))
}

pub async fn remove_members(context: CurrentContext, request: Request) -> laravel::Result<Redirect> {
    let CurrentContext {
        user: actor, workspace, ..
    } = context;
    actor.authorize(WorkspacePolicy::manage_members, &workspace).await?;
    let form: RemoveMembers = request.validate().await?;

    let members = User::query()
        .filter(User::id.is_in(&form.user_ids))
        .filter(is_member_of(&workspace.id))
        .order_by(User::id.asc())
        .get()
        .await?;
    if members.len() != form.user_ids.len() {
        return Err(InvalidInput::new()
            .with("user_ids", "Every selected user must belong to this workspace.")
            .into());
    }

    db::transaction_with_attempts(3, async |_| {
        for member in &members {
            membership::remove(&workspace, member, Some(&actor)).await?;
        }

        Ok(())
    })
    .await?;

    let count = members.len();

    Ok(Redirect::back().with_success(if count == 1 {
        "Member removed.".to_owned()
    } else {
        format!("{count} members removed.")
    }))
}

pub async fn update_icon(context: CurrentContext, request: Request) -> laravel::Result<Redirect> {
    let CurrentContext { user, workspace, .. } = context;
    user.authorize(WorkspacePolicy::update, &workspace).await?;
    let form: UpdateIcon = request.validate().await?;

    let old_path = workspace.icon_upload_path.clone();
    let filename = uploads::store_raster_image(&form.icon, &cascade::icon_upload_dir(&workspace)).await?;

    let mut icon = Map::new();
    icon.insert("icon_type".to_owned(), json!("upload"));
    icon.insert("icon_value".to_owned(), Value::Null);
    icon.insert("icon_color".to_owned(), Value::Null);
    icon.insert("icon_upload_path".to_owned(), json!(filename));
    let data = mutation_data(&icon)?;
    let saved = db::transaction(async |_| provisioner::update(&workspace, &data).await).await;
    if let Err(error) = saved {
        let persisted = Workspace::query()
            .filter(Workspace::id.eq(&workspace.id))
            .filter(Workspace::icon_upload_path.eq(&filename))
            .exists()
            .await
            .unwrap_or_else(|verification| {
                tracing::error!("{verification}");
                true
            });
        if !persisted && let Err(cleanup) = uploads::delete(&filename).await {
            tracing::error!("{cleanup}");
        }

        return Err(error);
    }

    if let Some(old_path) = old_path.filter(|old_path| *old_path != filename)
        && let Err(error) = uploads::delete(&old_path).await
    {
        tracing::error!("{error}");
    }

    Ok(Redirect::back().with_success("Workspace icon updated."))
}

pub async fn destroy(context: CurrentContext, current: Session) -> laravel::Result<Redirect> {
    let CurrentContext { user, workspace, .. } = context;
    user.authorize(WorkspacePolicy::delete, &workspace).await?;

    db::transaction_with_attempts(3, async |_| cascade::delete_workspace(workspace.clone()).await).await?;

    match identity::member_workspaces(&user).first().await? {
        Some(next) => {
            current.put(session::CURRENT_WORKSPACE, &next.id);
            identity::remember_workspace(&user, Some(&next)).await?;
        }
        None => {
            current.forget(session::CURRENT_WORKSPACE);
            update!(User::query().filter(User::id.eq(&user.id)) {
                last_workspace_id: None::<String>,
            })
            .await?;
        }
    }

    Ok(Redirect::to(session::dashboard_url()).with_success("Workspace deleted."))
}

pub async fn destroy_icon(context: CurrentContext) -> laravel::Result<Redirect> {
    let CurrentContext { user, workspace, .. } = context;
    user.authorize(WorkspacePolicy::update, &workspace).await?;

    let old_path = workspace.icon_upload_path.clone();
    let mut icon = Map::new();
    icon.insert("icon_type".to_owned(), json!("emoji"));
    icon.insert("icon_value".to_owned(), Value::Null);
    icon.insert("icon_color".to_owned(), Value::Null);
    icon.insert("icon_upload_path".to_owned(), Value::Null);
    provisioner::update(&workspace, &mutation_data(&icon)?).await?;

    if let Some(old_path) = old_path
        && let Err(error) = uploads::delete(&old_path).await
    {
        tracing::error!("{error}");
    }

    Ok(Redirect::back().with_success("Workspace icon removed."))
}

/// Roles assignable on invitations and member updates. Without sharing roles, everyone is a
/// plain member.
async fn member_roles() -> laravel::Result<Vec<&'static str>> {
    Ok(if feature_flags::sharing_roles_enabled().await? {
        vec!["admin", "manager", "member"]
    } else {
        vec!["member"]
    })
}

/// Aborts when someone other than an instance admin sends `can_create_workspace`, and says
/// whether the request sent it.
fn abort_unless_admin_sets_workspace_creation(request: &Request, actor: &User) -> laravel::Result<bool> {
    let flags: MemberFlags = request.parse()?;
    let sent = !flags.can_create_workspace.is_missing();
    if sent && !is_instance_admin(actor) {
        return Err(laravel::abort(403));
    }

    Ok(sent)
}

async fn mcp_setting(workspace: &Workspace, is_workspace_admin: bool) -> laravel::Result<Option<WorkspaceMcpSetting>> {
    let existing = WorkspaceMcpSetting::query()
        .filter(WorkspaceMcpSetting::workspace_id.eq(&workspace.id))
        .first()
        .await?;

    Ok(match existing {
        Some(setting) if setting.stale => None,
        Some(setting) => Some(setting),
        None if is_workspace_admin => Some(
            create!(WorkspaceMcpSetting {
                workspace_id: &workspace.id,
                enabled: true,
                ..
            })
            .await?,
        ),
        None => None,
    })
}

async fn mcp_tokens(workspace: &Workspace) -> laravel::Result<Vec<Value>> {
    let tokens = McpAccessToken::query()
        .filter(McpAccessToken::workspace_id.eq(&workspace.id))
        .filter(McpAccessToken::revoked_at.is_null())
        .filter(McpAccessToken::stale.eq(false))
        .order_by(McpAccessToken::created_at.desc())
        .get()
        .await?;
    let users = names("users", tokens.iter().map(|token| Some(token.user_id.clone()))).await?;

    Ok(tokens
        .iter()
        .map(|token| {
            json!({
                "id": token.id,
                "name": token.name,
                "token_preview": token.token_preview,
                "last_used_at": token.last_used_at.as_ref().map(iso8601),
                "created_at": token.created_at.as_ref().map(iso8601),
                "user": summary(&users, Some(&token.user_id)),
            })
        })
        .collect())
}

async fn mcp_oauth_clients(workspace: &Workspace) -> laravel::Result<Vec<Value>> {
    let clients = McpOauthClient::query()
        .filter(McpOauthClient::workspace_id.eq(workspace.id.as_str()))
        .filter(McpOauthClient::revoked_at.is_null())
        .filter(McpOauthClient::stale.eq(false))
        .order_by(McpOauthClient::created_at.desc())
        .get()
        .await?;
    let users = names("users", clients.iter().map(|client| client.user_id.clone())).await?;

    Ok(clients
        .iter()
        .map(|client| {
            json!({
                "id": client.id,
                "oauth_client_id": client.oauth_client_id,
                "name": client.name,
                "redirect_uri": client.redirect_uri,
                "created_at": client.created_at.as_ref().map(iso8601),
                "user": summary(&users, client.user_id.as_deref()),
            })
        })
        .collect())
}

async fn mcp_oauth_connections(workspace: &Workspace) -> laravel::Result<Vec<Value>> {
    let connections = McpOauthConnection::query()
        .filter(McpOauthConnection::workspace_id.eq(&workspace.id))
        .filter(McpOauthConnection::revoked_at.is_null())
        .filter(McpOauthConnection::stale.eq(false))
        .order_by(McpOauthConnection::last_used_at.desc())
        .get()
        .await?;
    let users = names(
        "users",
        connections.iter().map(|connection| Some(connection.user_id.clone())),
    )
    .await?;

    Ok(connections
        .iter()
        .map(|connection| {
            json!({
                "id": connection.id,
                "oauth_client_id": connection.oauth_client_id,
                "client_name": connection.client_name,
                "last_used_at": connection.last_used_at.as_ref().map(iso8601),
                "created_at": connection.created_at.as_ref().map(iso8601),
                "user": summary(&users, Some(&connection.user_id)),
            })
        })
        .collect())
}

async fn serialize_mcp_flows(flows: &[Flow]) -> laravel::Result<Vec<Value>> {
    let owners = names("users", flows.iter().map(|flow| Some(flow.owner_id.clone()))).await?;
    let teams = names("workspace_teams", flows.iter().map(|flow| flow.team_id.clone())).await?;

    Ok(flows
        .iter()
        .map(|flow| {
            json!({
                "id": flow.id,
                "name": flow.name,
                "description": flow.description,
                "visibility": flow.visibility,
                "team": summary(&teams, flow.team_id.as_deref()),
                "owner": summary(&owners, Some(&flow.owner_id)),
                "is_published": flow.is_published,
                "available_in_mcp": flow.available_in_mcp,
                "updated_at": flow.updated_at.as_ref().map(iso8601),
            })
        })
        .collect())
}

/// The workspace's membership rows and their users, by user id.
async fn workspace_members(workspace_id: &str) -> laravel::Result<(Vec<MemberPivot>, HashMap<String, User>)> {
    let mut pivots: Vec<MemberPivot> = db::table("user_workspace")
        .select(["workspace_id", "user_id", "role", "created_at", "updated_at"])
        .filter(col("workspace_id").eq(workspace_id))
        .get()
        .await?;
    let users = User::query()
        .filter(User::id.is_in(pivots.iter().map(|pivot| pivot.user_id.clone()).collect::<Vec<_>>()))
        .get()
        .await?;
    // Members come in the order of the users table, as the joined relationship query returns them.
    pivots.sort_by_key(|pivot| users.iter().position(|user| user.id == pivot.user_id));

    Ok((pivots, users.into_iter().map(|user| (user.id.clone(), user)).collect()))
}

async fn pending_invitations(workspace_id: &str, team_ids: Option<&Vec<String>>) -> laravel::Result<Vec<Value>> {
    let mut query = WorkspaceInvitation::query()
        .filter(WorkspaceInvitation::workspace_id.eq(workspace_id))
        .filter(WorkspaceInvitation::expires_at.gt(laravel::now().timestamp()))
        .order_by(WorkspaceInvitation::created_at.desc());
    if let Some(team_ids) = team_ids {
        query = query.filter(WorkspaceInvitation::team_id.is_in(team_ids));
    }
    let invitations = query.get().await?;
    let teams = names(
        "workspace_teams",
        invitations.iter().map(|invitation| invitation.team_id.clone()),
    )
    .await?;

    Ok(invitations
        .iter()
        .map(|invitation| {
            json!({
                "id": invitation.id,
                "team_id": invitation.team_id,
                "email": invitation.email,
                "role": invitation.role,
                "can_create_workspace": invitation.can_create_workspace,
                "token": invitation.token,
                "registration_name": invitation.registration_name,
                "registration_submitted_at": invitation.registration_submitted_at.as_ref().map(php_date),
                "registration_email_verified_at": invitation.registration_email_verified_at.as_ref().map(php_date),
                "created_at": invitation.created_at.as_ref().map(php_date),
                "team": summary(&teams, invitation.team_id.as_deref()),
            })
        })
        .collect())
}

async fn serialize_teams(
    current_user: &User,
    teams: &[WorkspaceTeam],
    workspace_pivots: &[MemberPivot],
    flow_counts: &HashMap<String, i64>,
) -> laravel::Result<Vec<Value>> {
    if teams.is_empty() {
        return Ok(Vec::new());
    }

    let team_pivots: Vec<TeamPivot> = db::table("team_user")
        .select(["team_id", "user_id", "workspace_id", "created_at", "updated_at"])
        .filter(col("team_id").is_in(teams.iter().map(|team| team.id.clone()).collect::<Vec<_>>()))
        .get()
        .await?;
    let users: HashMap<String, User> = User::query()
        .filter(
            User::id.is_in(
                team_pivots
                    .iter()
                    .map(|pivot| pivot.user_id.clone())
                    .collect::<Vec<_>>(),
            ),
        )
        .get()
        .await?
        .into_iter()
        .map(|user| (user.id.clone(), user))
        .collect();

    let mut serialized = Vec::with_capacity(teams.len());
    for team in teams {
        let mut team_users = Vec::new();
        for pivot in team_pivots.iter().filter(|pivot| pivot.team_id == team.id) {
            let Some(user) = users.get(&pivot.user_id) else {
                continue;
            };
            let workspace_role = workspace_pivots
                .iter()
                .find(|member| member.user_id == user.id)
                .map_or("member", |member| member.role.as_str());

            team_users.push(json!({
                "id": user.id,
                "name": user.name,
                "icon_type": user.icon_type,
                "icon_value": user.icon_value,
                "icon_color": user.icon_color,
                "avatar_path": user.avatar_path,
                "updated_at": user.updated_at.as_ref().map(php_date),
                "workspace_role": workspace_role,
                "icon_url": user.icon_url()?,
                "pivot": {
                    "team_id": pivot.team_id,
                    "user_id": pivot.user_id,
                    "workspace_id": pivot.workspace_id,
                    "created_at": pivot.created_at.as_ref().map(php_date),
                    "updated_at": pivot.updated_at.as_ref().map(php_date),
                },
            }));
        }

        serialized.push(json!({
            "id": team.id,
            "workspace_id": team.workspace_id,
            "name": team.name,
            "created_at": team.created_at.as_ref().map(php_date),
            "updated_at": team.updated_at.as_ref().map(php_date),
            "flows_count": flow_counts.get(&team.id).copied().unwrap_or(0),
            "can_manage_members": current_user.can(WorkspaceTeamPolicy::manage_members, team).await?,
            "can_update": current_user.can(WorkspaceTeamPolicy::update, team).await?,
            "can_delete": current_user.can(WorkspaceTeamPolicy::delete, team).await?,
            "users": team_users,
        }));
    }

    Ok(serialized)
}

fn member_pivot(pivot: &MemberPivot) -> Value {
    json!({
        "workspace_id": pivot.workspace_id,
        "user_id": pivot.user_id,
        "role": pivot.role,
        "created_at": pivot.created_at.as_ref().map(php_date),
        "updated_at": pivot.updated_at.as_ref().map(php_date),
    })
}

fn counts(keys: Vec<String>) -> HashMap<String, i64> {
    let mut counts = HashMap::new();
    for key in keys {
        *counts.entry(key).or_insert(0) += 1;
    }

    counts
}

fn is_member_of(workspace_id: &str) -> db::Condition {
    db::exists(
        db::table("user_workspace")
            .filter(col("user_workspace.user_id").eq(col("users.id")))
            .filter(col("user_workspace.workspace_id").eq(workspace_id.to_owned())),
    )
}

fn invite_error(error: &laravel::Error) -> Redirect {
    Redirect::back().with_errors(InvalidInput::new().with("invite_error", error.to_string()))
}

fn mutation_data(validated: &Map<String, Value>) -> laravel::Result<WorkspaceMutationData> {
    WorkspaceMutationData::from_validated(validated).map_err(|error| laravel::abort_with(422, error.to_string()))
}

fn put<T: serde::Serialize>(validated: &mut Map<String, Value>, key: &str, value: &Sometimes<T>) {
    if let Some(value) = value.present() {
        validated.insert(key.to_owned(), json!(value));
    }
}

fn current_workspace_id(request: &Request) -> laravel::Result<String> {
    Ok(request
        .session()?
        .get::<String>(session::CURRENT_WORKSPACE)
        .unwrap_or_default())
}
