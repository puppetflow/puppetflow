// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::auth::Authenticated;
use laravel::db::{self, Builder, col};
use laravel::http::StatusCode;
use laravel::mail;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use super::input::{self, Rule};
use super::{bound_user, bound_workspace, error, iso8601, json_status};
use crate::support::like::like;
use crate::mail::WorkspaceInvitationMail;
use crate::models::{User, Workspace, WorkspaceInvitation};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::policies::WorkspacePolicy;
use crate::proprietary::services::feature_flags;
use crate::services::workspace::invitation::{self, Invited};
use crate::services::workspace::membership;
use crate::support::identity_email;

#[derive(serde::Deserialize)]
pub struct WorkspaceParams {
    workspace: String,
}

#[derive(serde::Deserialize)]
pub struct MemberParams {
    workspace: String,
    member: String,
}

#[derive(db::FromRow)]
struct Member {
    id: String,
    name: String,
    email: String,
    role: Option<String>,
    created_at: Option<Timestamp>,
    updated_at: Option<Timestamp>,
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<WorkspaceParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let workspace = bound_workspace(&params.workspace).await?;
    user.authorize(WorkspacePolicy::view, &workspace).await?;
    let input = input::all(&request);

    let mut query = visible_members_query(&user, &workspace).await?;
    if let Some(search) = input::string(&input, "search").filter(|search| !search.is_empty()) {
        let pattern = format!("%{search}%");
        query = query.filter(like(col("users.name"), &pattern)? | like(col("users.email"), &pattern)?);
    }
    let limit = input::integer_or(&input, "limit", 50).clamp(1, 100);
    let members: Vec<Member> = query
        .order_by(col("users.name").asc())
        .limit(limit as u64)
        .get()
        .await?;

    let mut serialized = Vec::with_capacity(members.len());
    for member in &members {
        serialized.push(serialize_member(member, &workspace).await?);
    }

    Ok(Json(Value::Array(serialized)))
}

pub async fn store(
    Authenticated(actor): Authenticated<User>,
    Params(params): Params<WorkspaceParams>,
    request: Request,
) -> laravel::Result<Response> {
    let workspace = bound_workspace(&params.workspace).await?;
    actor.authorize(WorkspacePolicy::manage_members, &workspace).await?;
    let mut input = input::all(&request);
    let email = input
        .get("email")
        .and_then(Value::as_str)
        .map_or(Value::Null, |email| Value::String(identity_email::normalize(email)));
    input.insert("email".to_owned(), email);
    input::validate(
        &input,
        vec![
            ("email", vec![Rule::Required, Rule::Email]),
            ("role", vec![Rule::Required, Rule::one_of(allowed_roles().await?)]),
        ],
    )
    .await?;
    let email = input::string(&input, "email").unwrap_or_default();
    let role = input::string(&input, "role").unwrap_or_default();
    if role == "admin" {
        actor.authorize(WorkspacePolicy::update, &workspace).await?;
    }

    match invitation::invite_or_attach(&workspace, &email, &role, &actor, None, Some(&actor), None).await? {
        Invited::Member(member) => {
            let member = find_member(&workspace, &member.id)
                .await?
                .ok_or_else(|| laravel::abort(404))?;

            Ok(json_status(
                StatusCode::CREATED,
                serialize_member(&member, &workspace).await?,
            ))
        }
        Invited::Invitation(invitation) => {
            send_invitation(&invitation, &workspace).await?;

            Ok(json_status(StatusCode::ACCEPTED, serialize_invitation(&invitation)))
        }
    }
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<MemberParams>,
) -> laravel::Result<Response> {
    let workspace = bound_workspace(&params.workspace).await?;
    let member = bound_user(&params.member).await?;
    user.authorize(WorkspacePolicy::view, &workspace).await?;
    let resolved: Option<Member> = visible_members_query(&user, &workspace)
        .await?
        .filter(col("users.id").eq(member.id.as_str()))
        .first()
        .await?;
    let Some(resolved) = resolved else {
        return Ok(error(404, "Workspace member not found."));
    };

    Ok(Json(serialize_member(&resolved, &workspace).await?).into_response())
}

pub async fn update(
    Authenticated(actor): Authenticated<User>,
    Params(params): Params<MemberParams>,
    request: Request,
) -> laravel::Result<Response> {
    let workspace = bound_workspace(&params.workspace).await?;
    let member = bound_user(&params.member).await?;
    actor.authorize(WorkspacePolicy::manage_members, &workspace).await?;
    if find_member(&workspace, &member.id).await?.is_none() {
        return Ok(error(404, "Workspace member not found."));
    }
    let input = input::all(&request);
    input::validate(
        &input,
        vec![("role", vec![Rule::Required, Rule::one_of(allowed_roles().await?)])],
    )
    .await?;
    let role = input::string(&input, "role").unwrap_or_default();
    if role == "admin" {
        actor.authorize(WorkspacePolicy::update, &workspace).await?;
    }

    membership::change_role(&workspace, &member, &role, Some(&actor), None).await?;
    let resolved = find_member(&workspace, &member.id)
        .await?
        .ok_or_else(|| laravel::abort(404))?;

    Ok(Json(serialize_member(&resolved, &workspace).await?).into_response())
}

pub async fn destroy(
    Authenticated(actor): Authenticated<User>,
    Params(params): Params<MemberParams>,
) -> laravel::Result<Response> {
    let workspace = bound_workspace(&params.workspace).await?;
    let member = bound_user(&params.member).await?;
    actor.authorize(WorkspacePolicy::manage_members, &workspace).await?;
    if find_member(&workspace, &member.id).await?.is_none() {
        return Ok(error(404, "Workspace member not found."));
    }

    membership::remove(&workspace, &member, Some(&actor)).await?;

    Ok(Json(json!({ "message": "Workspace member removed." })).into_response())
}

fn members_query(workspace: &Workspace) -> Builder {
    db::table("users")
        .join("user_workspace", col("user_workspace.user_id").eq(col("users.id")))
        .select([
            "users.id",
            "users.name",
            "users.email",
            "user_workspace.role",
            "user_workspace.created_at",
            "user_workspace.updated_at",
        ])
        .filter(col("user_workspace.workspace_id").eq(workspace.id.as_str()))
}

async fn find_member(workspace: &Workspace, user_id: &str) -> laravel::Result<Option<Member>> {
    members_query(workspace)
        .filter(col("users.id").eq(user_id))
        .first()
        .await
}

/// Managers only see the members of their teams.
async fn visible_members_query(user: &User, workspace: &Workspace) -> laravel::Result<Builder> {
    let query = members_query(workspace);
    let context = AuthorizationContext::for_workspace(user, &workspace.id).await?;
    if !context.is_instance_admin()
        && feature_flags::sharing_roles_enabled().await?
        && context.workspace_role.as_deref() == Some("manager")
    {
        let team_members = db::table("team_user")
            .select(["user_id"])
            .filter(col("workspace_id").eq(workspace.id.as_str()))
            .filter(col("team_id").is_in(&context.team_ids));
        return Ok(query.filter(col("users.id").is_in(team_members)));
    }

    Ok(query)
}

async fn allowed_roles() -> laravel::Result<Vec<&'static str>> {
    Ok(if feature_flags::sharing_roles_enabled().await? {
        vec!["admin", "manager", "member"]
    } else {
        vec!["member"]
    })
}

async fn send_invitation(invitation: &WorkspaceInvitation, workspace: &Workspace) -> laravel::Result<()> {
    let inviter = User::find(invitation.invited_by.clone()).await?.or_abort(404)?;
    let message = WorkspaceInvitationMail::new(invitation, workspace, &inviter).await?;
    mail::to(invitation.email.as_str()).send(message).await?;

    Ok(())
}

async fn serialize_member(member: &Member, workspace: &Workspace) -> laravel::Result<Value> {
    #[derive(db::FromRow)]
    struct Team {
        id: String,
        name: String,
    }

    let teams: Vec<Team> = db::table("workspace_teams")
        .join("team_user", col("team_user.team_id").eq(col("workspace_teams.id")))
        .select(["workspace_teams.id", "workspace_teams.name"])
        .filter(col("team_user.user_id").eq(member.id.as_str()))
        .filter(col("workspace_teams.workspace_id").eq(workspace.id.as_str()))
        .get()
        .await?;

    Ok(json!({
        "id": member.id,
        "workspace_id": workspace.id,
        "name": member.name,
        "email": member.email,
        "role": member.role.as_deref().unwrap_or("member"),
        "teams": teams
            .iter()
            .map(|team| json!({ "id": team.id, "name": team.name }))
            .collect::<Vec<_>>(),
        "created_at": iso8601(member.created_at.as_ref()),
        "updated_at": iso8601(member.updated_at.as_ref()),
    }))
}

fn serialize_invitation(invitation: &WorkspaceInvitation) -> Value {
    json!({
        "id": invitation.id,
        "workspace_id": invitation.workspace_id,
        "email": invitation.email,
        "role": invitation.role,
        "status": "pending",
        "expires_at": iso8601(Some(&invitation.expires_at)),
    })
}
