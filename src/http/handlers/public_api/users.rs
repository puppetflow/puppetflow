use std::collections::HashMap;

use laravel::auth::Authenticated;
use laravel::db::{self, col};
use laravel::hash;
use laravel::http::StatusCode;
use laravel::model::update;
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use super::input::{self, Rule};
use super::{bound_user, error, iso8601, json_status, to_json};
use crate::models::{Setting, User, Workspace};
use crate::proprietary::authorization::is_instance_admin;
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::workspace::teams;
use crate::services::auth::challenges;
use crate::services::auth::identity::{self, NewUser};
use crate::services::workspace::{membership, rows, user_identity};
use crate::support::identity_email;
use crate::support::like::like;

#[derive(serde::Deserialize)]
pub struct UserParams {
    user: String,
}

pub async fn index(Authenticated(actor): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    authorize_instance_admin(&actor)?;
    let input = input::all(&request);

    let mut query = User::query().order_by(User::name.asc());
    if let Some(search) = input::string(&input, "search").filter(|search| !search.is_empty()) {
        let pattern = format!("%{search}%");
        query = query.filter(like(User::name, &pattern)? | like(User::email, &pattern)?);
    }
    let limit = input::integer_or(&input, "limit", 50).clamp(1, 100);
    let users = query.limit(limit as u64).get().await?;

    Ok(Json(Value::Array(serialize_users(&users).await?)))
}

pub async fn store(Authenticated(actor): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    authorize_instance_admin(&actor)?;
    let mut input = input::all(&request);
    let email = input
        .get("email")
        .and_then(Value::as_str)
        .map_or(Value::Null, |email| Value::String(identity_email::normalize(email)));
    input.insert("email".to_owned(), email);
    input::validate(&input, rules(None).await?).await?;

    let data = user_data(&input, true);
    let password = hash::make(data.password.as_deref().unwrap_or_default()).await?;

    let user = db::transaction_with_attempts(3, async |_| {
        let mut user = identity::create_user(NewUser {
            name: data.name.as_deref().unwrap_or_default(),
            email: data.email.as_deref().unwrap_or_default(),
            password: password.clone(),
            role: data.role.as_deref().unwrap_or("member"),
            timezone: data.timezone.as_deref(),
            can_create_workspace: data.can_create_workspace,
        })
        .await?;
        if let Some(explorer_view_mode) = &data.explorer_view_mode {
            update!(user {
                explorer_view_mode: explorer_view_mode.clone()
            })
            .await?;
        }

        let memberships = match input.get("workspaces") {
            Some(workspaces) => {
                let memberships = workspace_memberships(&user, workspaces).await?;
                membership::replace(&user, &memberships, Some(&actor)).await?;
                Some(memberships)
            }
            None => None,
        };
        if let Some(team_ids) = input.get("team_ids") {
            feature_flags::abort_if_disabled("teams_enabled").await?;
            let team_ids = resolve_team_ids(team_ids).await?;
            if let Some(memberships) = &memberships {
                assert_teams_belong_to_workspaces(&team_ids, memberships).await?;
            }
            teams::replace_user_teams(&user, &team_ids, None, Some(&actor)).await?;
        }

        lock_and_authorize_instance_admin(&actor, &user).await?;

        Ok(user)
    })
    .await?;

    let user = User::find(user.id.clone()).await?.unwrap_or(user);
    let mut body = serialize_user(&user).await?;
    for field in ["role", "can_create_workspace", "explorer_view_mode"] {
        if !input.contains_key(field) {
            body[field] = Value::Null;
        }
    }

    Ok(json_status(StatusCode::CREATED, body))
}

pub async fn show(
    Authenticated(actor): Authenticated<User>,
    Params(params): Params<UserParams>,
) -> laravel::Result<Json<Value>> {
    let user = bound_user(&params.user).await?;
    authorize_instance_admin(&actor)?;

    Ok(Json(serialize_user(&user).await?))
}

pub async fn login_link(
    Authenticated(actor): Authenticated<User>,
    Params(params): Params<UserParams>,
    request: Request,
) -> laravel::Result<Response> {
    let user = bound_user(&params.user).await?;
    authorize_instance_admin(&actor)?;

    if !Setting::magic_link_enabled().await? {
        return Ok(error(409, "Magic link sign-in is disabled on this instance."));
    }

    let input = input::all(&request);
    input::validate(
        &input,
        vec![(
            "workspace_id",
            vec![Rule::Nullable, Rule::String, Rule::exists("workspaces", "id")],
        )],
    )
    .await?;
    let workspace_id = input.get("workspace_id").and_then(Value::as_str).map(str::to_owned);

    if let Some(workspace_id) = &workspace_id {
        let workspace = Workspace::find(workspace_id.clone())
            .await?
            .ok_or_else(|| super::model_not_found("Workspace", workspace_id))?;
        let allowed = identity::is_admin(&user) || identity::belongs_to_workspace(&user, &workspace.id).await?;
        laravel::abort_unless(allowed, 403)?;
    }

    let mut context = Map::new();
    if let Some(workspace_id) = workspace_id.filter(|id| !id.is_empty()) {
        context.insert("workspace_id".to_owned(), Value::String(workspace_id));
    }
    let (challenge, url) = challenges::issue_link(&user.email, context).await?;

    Ok(Json(json!({
        "url": url,
        "expires_at": to_json(Some(&challenge.expires_at)),
    }))
    .into_response())
}

pub async fn update(
    Authenticated(actor): Authenticated<User>,
    Params(params): Params<UserParams>,
    request: Request,
) -> laravel::Result<Response> {
    let user = bound_user(&params.user).await?;
    authorize_instance_admin(&actor)?;
    let mut input = input::all(&request);
    if input.contains_key("email") {
        let email = input
            .get("email")
            .and_then(Value::as_str)
            .map_or(Value::Null, |email| Value::String(identity_email::normalize(email)));
        input.insert("email".to_owned(), email);
    }
    input::validate(&input, rules(Some(&user)).await?).await?;

    if let Some(role) = input.get("role").and_then(Value::as_str)
        && user.id == actor.id
        && role != "admin"
    {
        return Ok(error(400, "Cannot remove your own admin role."));
    }

    let data = user_data(&input, false);
    let password = match data.password.as_deref() {
        Some(password) => Some(hash::make(password).await?),
        None => None,
    };

    db::transaction_with_attempts(3, async |_| {
        let memberships = match input.get("workspaces") {
            Some(workspaces) => {
                let memberships = workspace_memberships(&user, workspaces).await?;
                membership::replace(&user, &memberships, Some(&actor)).await?;
                Some(memberships)
            }
            None => None,
        };
        if let Some(team_ids) = input.get("team_ids") {
            feature_flags::abort_if_disabled("teams_enabled").await?;
            let team_ids = resolve_team_ids(team_ids).await?;
            if let Some(memberships) = &memberships {
                assert_teams_belong_to_workspaces(&team_ids, memberships).await?;
            }
            teams::replace_user_teams(&user, &team_ids, None, Some(&actor)).await?;
        }

        if let Some(email) = &data.email
            && *email != user.email
        {
            user_identity::change_email(&user, email, Some(&actor)).await?;
        }

        let mut locked = lock_and_authorize_instance_admin(&actor, &user).await?;
        if data.changes_attributes() || password.is_some() {
            update!(locked {
                name: data.name.clone().unwrap_or_else(|| locked.name.clone()),
                role: data.role.clone().unwrap_or_else(|| locked.role.clone()),
                can_create_workspace: data.can_create_workspace.unwrap_or(locked.can_create_workspace),
                timezone: data.timezone.clone().unwrap_or_else(|| locked.timezone.clone()),
                explorer_view_mode: data
                    .explorer_view_mode
                    .clone()
                    .unwrap_or_else(|| locked.explorer_view_mode.clone()),
                password: password.clone().unwrap_or_else(|| locked.password.clone()),
            })
            .await?;
        }

        Ok(())
    })
    .await?;

    let user = User::find(user.id.clone()).await?.ok_or_else(|| laravel::abort(404))?;

    Ok(Json(serialize_user(&user).await?).into_response())
}

async fn rules(user: Option<&User>) -> laravel::Result<Vec<(&'static str, Vec<Rule>)>> {
    let presence = |required: Rule| if user.is_some() { Rule::Sometimes } else { required };
    let mut password = vec![if user.is_some() { Rule::Nullable } else { Rule::Required }];
    password.extend([Rule::String, Rule::Min(8)]);

    Ok(vec![
        (
            "name",
            vec![
                if user.is_some() {
                    Rule::Sometimes
                } else {
                    Rule::Nullable
                },
                Rule::String,
                Rule::Max(255),
            ],
        ),
        ("first_name", vec![Rule::Nullable, Rule::String, Rule::Max(120)]),
        ("last_name", vec![Rule::Nullable, Rule::String, Rule::Max(120)]),
        (
            "email",
            vec![
                presence(Rule::Required),
                Rule::Email,
                Rule::unique("users", "email", user.map(|user| user.id.clone()), Vec::new()),
            ],
        ),
        ("password", password),
        ("role", vec![Rule::Sometimes, Rule::one_of(["admin", "member"])]),
        ("can_create_workspace", vec![Rule::Sometimes, Rule::Boolean]),
        ("timezone", vec![Rule::Sometimes, Rule::String, Rule::Max(64)]),
        (
            "explorer_view_mode",
            vec![Rule::Sometimes, Rule::one_of(["grid", "list"])],
        ),
        ("workspaces", vec![Rule::Sometimes, Rule::Array]),
        (
            "workspaces.*.id",
            vec![
                Rule::RequiredWith("workspaces"),
                Rule::String,
                Rule::exists("workspaces", "id"),
            ],
        ),
        (
            "workspaces.*.role",
            vec![Rule::Sometimes, Rule::one_of(allowed_workspace_roles().await?)],
        ),
        ("team_ids", vec![Rule::Sometimes, Rule::Array]),
        (
            "team_ids.*",
            vec![Rule::String, Rule::Distinct, Rule::exists("workspace_teams", "id")],
        ),
    ])
}

struct UserData {
    name: Option<String>,
    email: Option<String>,
    role: Option<String>,
    can_create_workspace: Option<bool>,
    timezone: Option<String>,
    explorer_view_mode: Option<String>,
    password: Option<String>,
}

impl UserData {
    fn changes_attributes(&self) -> bool {
        self.name.is_some()
            || self.role.is_some()
            || self.can_create_workspace.is_some()
            || self.timezone.is_some()
            || self.explorer_view_mode.is_some()
    }
}

fn user_data(input: &Map<String, Value>, require_name: bool) -> UserData {
    let text = |key: &str| input.get(key).and_then(Value::as_str).map(str::to_owned);
    let name = text("name").unwrap_or_else(|| {
        [text("first_name"), text("last_name")]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty() && part != "0")
            .collect::<Vec<_>>()
            .join(" ")
            .trim()
            .to_owned()
    });
    let name = if !name.is_empty() {
        Some(name)
    } else if require_name {
        text("email")
    } else {
        None
    };

    UserData {
        name,
        email: text("email"),
        role: text("role"),
        can_create_workspace: input
            .contains_key("can_create_workspace")
            .then(|| input::accepted_true(input, "can_create_workspace")),
        timezone: text("timezone"),
        explorer_view_mode: text("explorer_view_mode"),
        password: text("password").filter(|password| !password.is_empty()),
    }
}

async fn workspace_memberships(user: &User, workspaces: &Value) -> laravel::Result<Vec<(String, String)>> {
    let entries: Vec<&Map<String, Value>> = match workspaces {
        Value::Array(items) => items.iter().filter_map(Value::as_object).collect(),
        Value::Object(map) => map.values().filter_map(Value::as_object).collect(),
        _ => Vec::new(),
    };
    let existing = current_roles(&user.id).await?;
    let requested_ids: Vec<String> = entries
        .iter()
        .filter_map(|entry| entry.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let known_ids: Vec<String> = if requested_ids.is_empty() {
        Vec::new()
    } else {
        Workspace::query()
            .filter(Workspace::id.is_in(&requested_ids))
            .pluck(Workspace::id)
            .await?
    };

    let mut memberships: Vec<(String, String)> = Vec::new();
    for entry in entries {
        let Some(workspace_id) = entry
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| known_ids.iter().any(|known| known == id))
        else {
            return Err(input::invalid("workspaces", "Workspace not found."));
        };
        let role = entry
            .get("role")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| existing.get(workspace_id).cloned())
            .unwrap_or_else(|| "member".to_owned());
        match memberships.iter_mut().find(|(id, _)| id == workspace_id) {
            Some(membership) => membership.1 = role,
            None => memberships.push((workspace_id.to_owned(), role)),
        }
    }

    Ok(memberships)
}

async fn current_roles(user_id: &str) -> laravel::Result<HashMap<String, String>> {
    #[derive(db::FromRow)]
    struct Membership {
        workspace_id: String,
        role: String,
    }

    let rows: Vec<Membership> = db::table("user_workspace")
        .select(["workspace_id", "role"])
        .filter(col("user_id").eq(user_id))
        .get()
        .await?;

    Ok(rows.into_iter().map(|row| (row.workspace_id, row.role)).collect())
}

async fn resolve_team_ids(team_ids: &Value) -> laravel::Result<Vec<String>> {
    let requested: Vec<String> = match team_ids {
        Value::Array(items) => items.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        Value::Object(map) => map.values().filter_map(Value::as_str).map(str::to_owned).collect(),
        _ => Vec::new(),
    };
    if requested.is_empty() {
        return Ok(Vec::new());
    }

    WorkspaceTeam::query()
        .filter(WorkspaceTeam::id.is_in(&requested))
        .pluck(WorkspaceTeam::id)
        .await
}

async fn assert_teams_belong_to_workspaces(
    team_ids: &[String],
    memberships: &[(String, String)],
) -> laravel::Result<()> {
    if team_ids.is_empty() {
        return Ok(());
    }
    let workspace_ids: Vec<&str> = memberships.iter().map(|(id, _)| id.as_str()).collect();
    let mut query = WorkspaceTeam::query().filter(WorkspaceTeam::id.is_in(team_ids));
    if !workspace_ids.is_empty() {
        query = query.filter(WorkspaceTeam::workspace_id.is_not_in(workspace_ids));
    }
    if query.exists().await? {
        return Err(input::invalid(
            "team_ids",
            "Every selected team must belong to a selected workspace.",
        ));
    }

    Ok(())
}

async fn serialize_users(users: &[User]) -> laravel::Result<Vec<Value>> {
    let mut serialized = Vec::with_capacity(users.len());
    for user in users {
        serialized.push(serialize_user(user).await?);
    }

    Ok(serialized)
}

async fn serialize_user(user: &User) -> laravel::Result<Value> {
    #[derive(db::FromRow)]
    struct WorkspaceMembership {
        id: String,
        name: String,
        role: String,
    }

    #[derive(db::FromRow)]
    struct TeamMembership {
        id: String,
        workspace_id: Option<String>,
        name: String,
    }

    let workspaces: Vec<WorkspaceMembership> = db::table("workspaces")
        .join(
            "user_workspace",
            col("user_workspace.workspace_id").eq(col("workspaces.id")),
        )
        .select(["workspaces.id", "workspaces.name", "user_workspace.role"])
        .filter(col("user_workspace.user_id").eq(user.id.as_str()))
        .get()
        .await?;
    let teams: Vec<TeamMembership> = db::table("workspace_teams")
        .join("team_user", col("team_user.team_id").eq(col("workspace_teams.id")))
        .left_join(
            "workspaces",
            col("workspaces.id").eq(col("workspace_teams.workspace_id")),
        )
        .select([
            "workspace_teams.id",
            "workspaces.id as workspace_id",
            "workspace_teams.name",
        ])
        .filter(col("team_user.user_id").eq(user.id.as_str()))
        .get()
        .await?;
    let (first_name, last_name) = split_name(&user.name);

    Ok(json!({
        "id": user.id,
        "name": user.name,
        "first_name": first_name,
        "last_name": last_name,
        "email": user.email,
        "role": user.role,
        "can_create_workspace": user.can_create_workspace,
        "timezone": user.timezone,
        "explorer_view_mode": user.explorer_view_mode,
        "workspaces": workspaces
            .iter()
            .map(|workspace| json!({ "id": workspace.id, "name": workspace.name, "role": workspace.role }))
            .collect::<Vec<_>>(),
        "teams": teams
            .iter()
            .map(|team| json!({ "id": team.id, "workspace_id": team.workspace_id, "name": team.name }))
            .collect::<Vec<_>>(),
        "created_at": iso8601(user.created_at.as_ref()),
        "updated_at": iso8601(user.updated_at.as_ref()),
    }))
}

fn split_name(name: &str) -> (Option<String>, Option<String>) {
    let trimmed = name.trim();
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let first = parts.next().map(str::to_owned);
    let last = parts.next().map(|rest| rest.trim_start().to_owned());

    (first, last)
}

fn authorize_instance_admin(user: &User) -> laravel::Result<()> {
    laravel::abort_unless(is_instance_admin(user), 403)
}

async fn allowed_workspace_roles() -> laravel::Result<Vec<&'static str>> {
    Ok(if feature_flags::sharing_roles_enabled().await? {
        vec!["admin", "manager", "member"]
    } else {
        vec!["member"]
    })
}

async fn lock_and_authorize_instance_admin(actor: &User, target: &User) -> laravel::Result<User> {
    let locked = rows::users(&[Some(&actor.id), Some(&target.id)]).await?;
    if !rows::find(&locked, Some(&actor.id)).is_some_and(is_instance_admin) {
        laravel::abort!(403);
    }

    rows::find(&locked, Some(&target.id))
        .cloned()
        .ok_or_else(|| input::invalid("user", "The user no longer exists."))
}
