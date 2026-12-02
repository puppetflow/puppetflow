// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::collections::HashMap;

use laravel::auth::Authenticated;
use laravel::db::{self, col};
use laravel::http::StatusCode;
use laravel::model::{create, update};
use laravel::prelude::*;
use serde_json::{Value, json};

use super::input::{self, Rule};
use super::{bound_user, bound_workspace, error, iso8601, json_status, model_not_found};
use crate::models::{Folder, User, Workspace};
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::policies::{WorkspacePolicy, WorkspaceTeamPolicy};
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::workspace::teams;
use crate::support::ids;

#[derive(serde::Deserialize)]
pub struct WorkspaceParams {
    workspace: String,
}

#[derive(serde::Deserialize)]
pub struct TeamParams {
    team: String,
}

#[derive(serde::Deserialize)]
pub struct MemberParams {
    workspace: String,
    member: String,
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<WorkspaceParams>,
) -> laravel::Result<Response> {
    let workspace = bound_workspace(&params.workspace).await?;
    if !user.can(WorkspaceTeamPolicy::view_any, &workspace).await? {
        return Ok(error(404, "Workspace not found."));
    }
    feature_flags::abort_if_disabled("teams_enabled").await?;

    let all = WorkspaceTeam::query()
        .filter(WorkspaceTeam::workspace_id.eq(&workspace.id))
        .order_by(WorkspaceTeam::name.asc())
        .get()
        .await?;
    let counts = member_counts(&all).await?;
    let mut serialized = Vec::new();
    for team in &all {
        if user.can(WorkspaceTeamPolicy::view, team).await? {
            serialized.push(serialize(team, &workspace, counts.get(&team.id).copied().unwrap_or(0)));
        }
    }

    Ok(Json(Value::Array(serialized)).into_response())
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<WorkspaceParams>,
    request: Request,
) -> laravel::Result<Response> {
    let workspace = bound_workspace(&params.workspace).await?;
    if !user.can(WorkspaceTeamPolicy::create, &workspace).await? {
        return Ok(error(403, "Forbidden."));
    }
    feature_flags::abort_if_disabled("teams_enabled").await?;

    let input = input::all(&request);
    input::validate(&input, rules(&workspace, None)).await?;
    let name = input::string(&input, "name").unwrap_or_default();

    let team = db::transaction(async |_| {
        let team = create!(WorkspaceTeam {
            id: ids::generate(WorkspaceTeam::ID_PREFIX),
            workspace_id: &workspace.id,
            name: &name,
            ..
        })
        .await?;
        create!(Folder {
            id: ids::generate(Folder::ID_PREFIX),
            name: &team.name,
            workspace_id: &workspace.id,
            is_shared: true,
            team_id: Some(team.id.clone()),
            owner_id: None::<String>,
            parent_id: None::<String>,
            sort_order: 0,
            ..
        })
        .await?;

        Ok(team)
    })
    .await?;

    Ok(json_status(StatusCode::CREATED, serialize(&team, &workspace, 0)))
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<TeamParams>,
) -> laravel::Result<Response> {
    let team = bound_team(&params.team).await?;
    if !user.can(WorkspaceTeamPolicy::view, &team).await? {
        return Ok(error(404, "Team not found."));
    }
    feature_flags::abort_if_disabled("teams_enabled").await?;
    let workspace = workspace_for_team(&team).await?;

    Ok(Json(serialize_with_members(&team, &workspace).await?).into_response())
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<TeamParams>,
    request: Request,
) -> laravel::Result<Response> {
    let mut team = bound_team(&params.team).await?;
    if !user.can(WorkspaceTeamPolicy::update, &team).await? {
        return Ok(error(403, "Forbidden."));
    }
    feature_flags::abort_if_disabled("teams_enabled").await?;
    let workspace = workspace_for_team(&team).await?;

    let input = input::all(&request);
    input::validate(&input, rules(&workspace, Some(&team))).await?;
    if let Some(name) = input::string(&input, "name") {
        update!(team { name: name.clone() }).await?;
        update!(Folder::query()
            .filter(Folder::team_id.eq(&team.id))
            .filter(Folder::parent_id.is_null()) {
            name: name.clone(),
        })
        .await?;
    }

    let team = WorkspaceTeam::find(team.id.clone()).await?.unwrap_or(team);
    let count = member_counts(std::slice::from_ref(&team)).await?;

    Ok(Json(serialize(&team, &workspace, count.get(&team.id).copied().unwrap_or(0))).into_response())
}

pub async fn add_members(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<TeamParams>,
    request: Request,
) -> laravel::Result<Response> {
    let team = bound_team(&params.team).await?;
    feature_flags::abort_if_disabled("teams_enabled").await?;
    if !user.can(WorkspaceTeamPolicy::manage_members, &team).await? {
        return Ok(error(403, "Forbidden."));
    }
    let workspace = workspace_for_team(&team).await?;

    let input = input::all(&request);
    let member_of_workspace = || {
        Rule::exists_where(
            "user_workspace",
            "user_id",
            vec![("workspace_id", workspace.id.clone())],
        )
    };
    input::validate(
        &input,
        vec![
            ("member_id", vec![Rule::Sometimes, Rule::String, member_of_workspace()]),
            ("member_ids", vec![Rule::Sometimes, Rule::Array]),
            (
                "member_ids.*",
                vec![Rule::String, Rule::Distinct, member_of_workspace()],
            ),
        ],
    )
    .await?;

    let mut member_ids: Vec<String> = strings(input.get("member_ids"));
    member_ids.extend(input.get("member_id").and_then(Value::as_str).map(str::to_owned));
    let mut unique = Vec::new();
    for id in member_ids.into_iter().filter(|id| !id.is_empty() && id != "0") {
        if !unique.contains(&id) {
            unique.push(id);
        }
    }
    if unique.is_empty() {
        return Ok(error(422, "At least one member_id is required."));
    }

    teams::add_members(&team, &unique, None, Some(&user)).await?;

    Ok(Json(serialize_with_members(&team, &workspace).await?).into_response())
}

pub async fn replace_members(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<TeamParams>,
    request: Request,
) -> laravel::Result<Response> {
    let team = bound_team(&params.team).await?;
    feature_flags::abort_if_disabled("teams_enabled").await?;
    if !user.can(WorkspaceTeamPolicy::manage_members, &team).await? {
        return Ok(error(403, "Forbidden."));
    }
    let workspace = workspace_for_team(&team).await?;

    let input = input::all(&request);
    input::validate(
        &input,
        vec![
            ("member_ids", vec![Rule::Required, Rule::Array]),
            (
                "member_ids.*",
                vec![
                    Rule::String,
                    Rule::Distinct,
                    Rule::exists_where(
                        "user_workspace",
                        "user_id",
                        vec![("workspace_id", workspace.id.clone())],
                    ),
                ],
            ),
        ],
    )
    .await?;

    teams::replace_members(&team, &strings(input.get("member_ids")), None, Some(&user)).await?;

    Ok(Json(serialize_with_members(&team, &workspace).await?).into_response())
}

pub async fn set_member_teams(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<MemberParams>,
    request: Request,
) -> laravel::Result<Response> {
    let workspace = bound_workspace(&params.workspace).await?;
    let member = bound_user(&params.member).await?;
    if !user.can(WorkspacePolicy::manage_members, &workspace).await? {
        return Ok(error(403, "Forbidden."));
    }
    feature_flags::abort_if_disabled("teams_enabled").await?;
    let is_member = db::table("user_workspace")
        .filter(col("workspace_id").eq(workspace.id.as_str()))
        .filter(col("user_id").eq(member.id.as_str()))
        .exists()
        .await?;
    laravel::abort_unless(is_member, 404)?;

    let input = input::all(&request);
    input::validate(
        &input,
        vec![
            ("team_ids", vec![Rule::Required, Rule::Array]),
            (
                "team_ids.*",
                vec![
                    Rule::String,
                    Rule::Distinct,
                    Rule::exists_where("workspace_teams", "id", vec![("workspace_id", workspace.id.clone())]),
                ],
            ),
        ],
    )
    .await?;

    teams::replace_user_teams_for_workspace(&workspace, &member, &strings(input.get("team_ids")), None, Some(&user))
        .await?;

    let team_ids: Vec<String> = db::table("workspace_teams")
        .join("team_user", col("team_user.team_id").eq(col("workspace_teams.id")))
        .filter(col("team_user.user_id").eq(member.id.as_str()))
        .filter(col("workspace_teams.workspace_id").eq(workspace.id.as_str()))
        .pluck("workspace_teams.id")
        .await?;

    Ok(Json(json!({
        "member_id": member.id,
        "workspace_id": workspace.id,
        "team_ids": team_ids,
    }))
    .into_response())
}

fn rules(workspace: &Workspace, team: Option<&WorkspaceTeam>) -> Vec<(&'static str, Vec<Rule>)> {
    vec![(
        "name",
        vec![
            if team.is_some() {
                Rule::Sometimes
            } else {
                Rule::Required
            },
            Rule::String,
            Rule::Max(50),
            Rule::unique(
                "workspace_teams",
                "name",
                team.map(|team| team.id.clone()),
                vec![("workspace_id", workspace.id.clone())],
            ),
        ],
    )]
}

fn strings(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        Some(Value::Object(map)) => map.values().filter_map(Value::as_str).map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

async fn bound_team(id: &str) -> laravel::Result<WorkspaceTeam> {
    WorkspaceTeam::find(id.to_owned())
        .await?
        .ok_or_else(|| model_not_found("WorkspaceTeam", id))
}

async fn workspace_for_team(team: &WorkspaceTeam) -> laravel::Result<Workspace> {
    Workspace::find(team.workspace_id.clone())
        .await?
        .ok_or_else(|| model_not_found("Workspace", &team.workspace_id))
}

async fn member_counts(teams: &[WorkspaceTeam]) -> laravel::Result<HashMap<String, i64>> {
    if teams.is_empty() {
        return Ok(HashMap::new());
    }
    let team_ids: Vec<&str> = teams.iter().map(|team| team.id.as_str()).collect();
    let owners: Vec<String> = db::table("team_user")
        .filter(col("team_id").is_in(team_ids))
        .pluck("team_id")
        .await?;
    let mut counts = HashMap::new();
    for owner in owners {
        *counts.entry(owner).or_insert(0) += 1;
    }

    Ok(counts)
}

fn serialize(team: &WorkspaceTeam, workspace: &Workspace, members_count: i64) -> Value {
    json!({
        "id": team.id,
        "workspace_id": workspace.id,
        "name": team.name,
        "members_count": members_count,
        "created_at": iso8601(team.created_at.as_ref()),
        "updated_at": iso8601(team.updated_at.as_ref()),
    })
}

async fn serialize_with_members(team: &WorkspaceTeam, workspace: &Workspace) -> laravel::Result<Value> {
    #[derive(db::FromRow)]
    struct Member {
        id: String,
        name: String,
        email: String,
    }

    #[derive(db::FromRow)]
    struct Role {
        user_id: String,
        role: String,
    }

    let members: Vec<Member> = db::table("users")
        .join("team_user", col("team_user.user_id").eq(col("users.id")))
        .select(["users.id", "users.name", "users.email"])
        .filter(col("team_user.team_id").eq(team.id.as_str()))
        .get()
        .await?;
    let member_ids: Vec<&str> = members.iter().map(|member| member.id.as_str()).collect();
    let roles: Vec<Role> = if member_ids.is_empty() {
        Vec::new()
    } else {
        db::table("user_workspace")
            .select(["user_id", "role"])
            .filter(col("workspace_id").eq(team.workspace_id.as_str()))
            .filter(col("user_id").is_in(member_ids))
            .get()
            .await?
    };

    let mut serialized = serialize(team, workspace, members.len() as i64);
    serialized["members"] = members
        .iter()
        .map(|member| {
            let role = roles
                .iter()
                .find(|role| role.user_id == member.id)
                .map_or("member", |role| role.role.as_str());
            json!({ "id": member.id, "name": member.name, "email": member.email, "role": role })
        })
        .collect();

    Ok(serialized)
}
