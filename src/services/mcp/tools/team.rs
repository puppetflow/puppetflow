use laravel::auth::Authorizable;
use laravel::db::{self, col};
use laravel::model::{create, update};
use laravel::prelude::*;
use serde_json::{Value, json};

use super::workspace::input::{Rule, check, check_each};
use super::workspace::resource::{iso8601, object, trimmed};
use super::{McpToolCall, McpToolContext, McpToolOutput, McpTools, arguments, invalid};
use crate::models::{Folder, User};
use crate::policies::Ability;
use crate::proprietary::authorization::is_instance_admin;
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::policies::{WorkspacePolicy, WorkspaceTeamPolicy};
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::workspace::teams;
use crate::support::{coerce, ids};

const SHARING_ROLES: [&str; 3] = ["admin", "manager", "member"];
const MEMBER_ROLE: [&str; 1] = ["member"];

/// Registers the team and membership tools.
pub async fn register(tools: &mut McpTools) -> laravel::Result<()> {
    let team_id = json!({ "type": "string", "pattern": "^team_[A-Za-z0-9]{12}$" });
    let user_ids = json!({ "type": "array", "items": { "type": "string", "pattern": "^user_[A-Za-z0-9]{12}$" } });
    let role = json!({ "type": "string", "enum": ["admin", "manager", "member"] });

    tools.add(
        "list_workspace_members",
        "List members of the connected workspace.",
        json!({ "type": "object", "properties": { "search": { "type": "string" } } }),
        list_members,
    );
    tools.add(
        "list_teams",
        "List teams in the connected workspace.",
        json!({ "type": "object", "properties": {} }),
        list_teams,
    );
    tools.add(
        "get_team",
        "Get a team and its members.",
        json!({ "type": "object", "required": ["team_id"], "properties": { "team_id": team_id } }),
        get,
    );
    tools.add(
        "create_team",
        "Create a team in the connected workspace.",
        json!({
            "type": "object",
            "required": ["name"],
            "properties": { "name": { "type": "string", "maxLength": 50 } },
        }),
        create_team,
    );
    tools.add(
        "update_team",
        "Rename a team in the connected workspace.",
        json!({
            "type": "object",
            "required": ["team_id", "name"],
            "properties": { "team_id": team_id, "name": { "type": "string", "maxLength": 50 } },
        }),
        update_team,
    );
    tools.add(
        "add_team_members",
        "Add workspace users to a team.",
        json!({
            "type": "object",
            "required": ["team_id", "user_ids"],
            "properties": { "team_id": team_id, "user_ids": user_ids, "workspace_role": role },
        }),
        |call| change_members(call, false),
    );
    tools.add(
        "replace_team_members",
        "Replace the complete member list of a team.",
        json!({
            "type": "object",
            "required": ["team_id", "user_ids"],
            "properties": { "team_id": team_id, "user_ids": user_ids, "workspace_role": role },
        }),
        |call| change_members(call, true),
    );
    tools.add(
        "set_member_teams",
        "Replace the team assignments of one workspace member.",
        json!({
            "type": "object",
            "required": ["user_id", "team_ids"],
            "properties": {
                "user_id": { "type": "string", "pattern": "^user_[A-Za-z0-9]{12}$" },
                "team_ids": { "type": "array", "items": team_id },
                "workspace_role": role,
            },
        }),
        set_member_teams,
    );

    Ok(())
}

#[derive(db::FromRow)]
struct Member {
    id: String,
    name: String,
    email: String,
}

#[derive(db::FromRow)]
struct Membership {
    user_id: String,
    role: String,
}

async fn list_members(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    let user = &context.user;
    let workspace = &context.workspace;
    user.authorize(WorkspacePolicy::view, workspace).await?;

    let mut query = db::table("users")
        .join("user_workspace", col("users.id").eq(col("user_workspace.user_id")))
        .select(["users.id", "users.name", "users.email"])
        .filter(col("user_workspace.workspace_id").eq(workspace.id.as_str()));
    let workspace_role: Option<String> = db::table("user_workspace")
        .filter(col("workspace_id").eq(workspace.id.as_str()))
        .filter(col("user_id").eq(user.id.as_str()))
        .value("role")
        .await?;
    if workspace_role.as_deref() == Some("manager")
        && !is_instance_admin(user)
        && feature_flags::sharing_roles_enabled().await?
        && feature_flags::teams_enabled().await?
    {
        let manager_team_ids: Vec<String> = db::table("team_user")
            .filter(col("workspace_id").eq(workspace.id.as_str()))
            .filter(col("user_id").eq(user.id.as_str()))
            .pluck("team_id")
            .await?;
        let visible_user_ids: Vec<String> = db::table("team_user")
            .filter(col("workspace_id").eq(workspace.id.as_str()))
            .filter(col("team_id").is_in(&manager_team_ids))
            .pluck("user_id")
            .await?;
        query = query.filter(col("users.id").is_in(&visible_user_ids));
    }
    let search = trimmed(&arguments, "search");
    if !search.is_empty() {
        let pattern = format!("%{search}%");
        query = query.filter(db::raw!("(users.name like {pattern} or users.email like {pattern})"));
    }

    let users: Vec<Member> = query.order_by("users.name").get().await?;
    let roles = workspace_roles(&workspace.id, &users).await?;

    Ok(object(json!({ "members": members(&users, &roles) })))
}

async fn list_teams(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    feature_flags::abort_if_disabled("teams_enabled").await?;
    let context = &call.context;
    context
        .user
        .authorize(WorkspaceTeamPolicy::view_any, &context.workspace)
        .await?;

    let mut teams = Vec::new();
    for team in WorkspaceTeam::query()
        .filter(WorkspaceTeam::workspace_id.eq(&context.workspace.id))
        .order_by(WorkspaceTeam::name.asc())
        .get()
        .await?
    {
        if context.user.can(WorkspaceTeamPolicy::view, &team).await? {
            teams.push(serialize(&team, &context.workspace.id, false).await?);
        }
    }

    Ok(object(json!({ "teams": teams })))
}

async fn get(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let team = team(&call, Ability::View).await?;

    Ok(object(
        json!({ "team": serialize(&team, &call.context.workspace.id, true).await? }),
    ))
}

async fn create_team(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    feature_flags::abort_if_disabled("teams_enabled").await?;
    let McpToolCall { arguments, context, .. } = call;
    let workspace = &context.workspace;
    context.user.authorize(WorkspaceTeamPolicy::create, workspace).await?;
    check(&arguments, "name", &name_rules(&workspace.id, None)).await?;
    let name = arguments::string(&arguments, "name", "");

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
            parent_id: None::<String>,
            sort_order: 0,
            ..
        })
        .await?;

        Ok(team)
    })
    .await?;

    Ok(object(json!({ "team": serialize(&team, &workspace.id, false).await? })))
}

async fn update_team(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let mut team = team(&call, Ability::Update).await?;
    let arguments = &call.arguments;
    check(
        arguments,
        "name",
        &name_rules(&call.context.workspace.id, Some(&team.id)),
    )
    .await?;
    let name = arguments::string(arguments, "name", "");

    update!(team { name: name.clone() }).await?;
    update!(Folder::query()
        .filter(Folder::team_id.eq(&team.id))
        .filter(Folder::parent_id.is_null()) {
        name: name,
    })
    .await?;
    let team = team.fresh().await?.or_abort(404)?;

    Ok(object(
        json!({ "team": serialize(&team, &call.context.workspace.id, false).await? }),
    ))
}

async fn change_members(call: McpToolCall, replace: bool) -> laravel::Result<McpToolOutput> {
    let team = team(&call, Ability::ManageMembers).await?;
    let McpToolCall { arguments, context, .. } = call;
    let roles = roles().await?;
    check(&arguments, "user_ids", &[Rule::Required, Rule::Array]).await?;
    check_each(
        &arguments,
        "user_ids",
        &[
            Rule::String,
            Rule::Distinct,
            Rule::Exists {
                table: "users",
                column: "id",
                workspace_id: None,
            },
        ],
    )
    .await?;
    check(&arguments, "workspace_role", &[Rule::Sometimes, Rule::In(roles)]).await?;

    let user_ids = strings(arguments.get("user_ids"));
    let workspace_role = arguments.get("workspace_role").and_then(Value::as_str);
    if replace {
        teams::replace_members(&team, &user_ids, workspace_role, Some(&context.user)).await?;
    } else {
        teams::add_members(&team, &user_ids, workspace_role, Some(&context.user)).await?;
    }

    Ok(object(
        json!({ "team": serialize(&team, &context.workspace.id, true).await? }),
    ))
}

async fn set_member_teams(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    let workspace = &context.workspace;
    context
        .user
        .authorize(WorkspacePolicy::manage_members, workspace)
        .await?;
    let roles = roles().await?;
    check(
        &arguments,
        "user_id",
        &[
            Rule::Required,
            Rule::String,
            Rule::Exists {
                table: "users",
                column: "id",
                workspace_id: None,
            },
        ],
    )
    .await?;
    check(&arguments, "team_ids", &[Rule::Required, Rule::Array]).await?;
    check_each(
        &arguments,
        "team_ids",
        &[
            Rule::String,
            Rule::Distinct,
            Rule::Exists {
                table: "workspace_teams",
                column: "id",
                workspace_id: Some(&workspace.id),
            },
        ],
    )
    .await?;
    check(&arguments, "workspace_role", &[Rule::Sometimes, Rule::In(roles)]).await?;

    let user_id = arguments::string(&arguments, "user_id", "");
    let is_member = db::table("user_workspace")
        .filter(col("workspace_id").eq(workspace.id.as_str()))
        .filter(col("user_id").eq(user_id.as_str()))
        .exists()
        .await?;
    let user = match is_member {
        true => User::find(&user_id).await?,
        false => None,
    }
    .or_abort(404)?;
    let team_ids = strings(arguments.get("team_ids"));
    let workspace_role = arguments.get("workspace_role").and_then(Value::as_str);
    teams::replace_user_teams_for_workspace(workspace, &user, &team_ids, workspace_role, Some(&context.user)).await?;

    Ok(object(json!({
        "user_id": user.id,
        "workspace_id": workspace.id,
        "team_ids": team_ids,
    })))
}

/// The team named by `team_id` when the user holds `ability` on it.
async fn team(call: &McpToolCall, ability: Ability) -> laravel::Result<WorkspaceTeam> {
    feature_flags::abort_if_disabled("teams_enabled").await?;
    let context: &McpToolContext = &call.context;
    let team = WorkspaceTeam::query()
        .filter(WorkspaceTeam::workspace_id.eq(&context.workspace.id))
        .filter(WorkspaceTeam::id.eq(arguments::string(&call.arguments, "team_id", "")))
        .first()
        .await?;
    let Some(team) = team else {
        return Err(invalid("team_id", "Team not found or forbidden."));
    };
    let user = &context.user;
    let allowed = match ability {
        Ability::View => user.can(WorkspaceTeamPolicy::view, &team).await?,
        Ability::Update => user.can(WorkspaceTeamPolicy::update, &team).await?,
        Ability::ManageMembers => user.can(WorkspaceTeamPolicy::manage_members, &team).await?,
        _ => false,
    };
    if !allowed {
        return Err(invalid("team_id", "Team not found or forbidden."));
    }

    Ok(team)
}

fn name_rules<'a>(workspace_id: &'a str, ignore_id: Option<&'a str>) -> [Rule<'a>; 4] {
    [
        Rule::Required,
        Rule::String,
        Rule::Max(50),
        Rule::Unique {
            table: "workspace_teams",
            column: "name",
            workspace_id: Some(workspace_id),
            ignore_id,
        },
    ]
}

async fn roles() -> laravel::Result<&'static [&'static str]> {
    Ok(if feature_flags::sharing_roles_enabled().await? {
        &SHARING_ROLES
    } else {
        &MEMBER_ROLE
    })
}

fn strings(list: Option<&Value>) -> Vec<String> {
    list.and_then(coerce::array_values)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
}

async fn serialize(team: &WorkspaceTeam, workspace_id: &str, include_users: bool) -> laravel::Result<Value> {
    let users_count = db::table("users")
        .join("team_user", col("users.id").eq(col("team_user.user_id")))
        .filter(col("team_user.team_id").eq(team.id.as_str()))
        .count()
        .await?;
    let mut data = object(json!({
        "id": team.id,
        "workspace_id": workspace_id,
        "name": team.name,
        "users_count": users_count,
        "created_at": iso8601(team.created_at.as_ref()),
        "updated_at": iso8601(team.updated_at.as_ref()),
    }));
    if include_users {
        let users: Vec<Member> = db::table("users")
            .join("team_user", col("users.id").eq(col("team_user.user_id")))
            .select(["users.id", "users.name", "users.email"])
            .filter(col("team_user.team_id").eq(team.id.as_str()))
            .get()
            .await?;
        let roles = workspace_roles(&team.workspace_id, &users).await?;
        data.insert("users".to_owned(), json!(members(&users, &roles)));
    }

    Ok(Value::Object(data))
}

async fn workspace_roles(workspace_id: &str, users: &[Member]) -> laravel::Result<Vec<Membership>> {
    let user_ids: Vec<&str> = users.iter().map(|user| user.id.as_str()).collect();

    db::table("user_workspace")
        .select(["user_id", "role"])
        .filter(col("workspace_id").eq(workspace_id))
        .filter(col("user_id").is_in(&user_ids))
        .get()
        .await
}

fn members(users: &[Member], roles: &[Membership]) -> Vec<Value> {
    users
        .iter()
        .map(|user| {
            let role = roles
                .iter()
                .rev()
                .find(|membership| membership.user_id == user.id)
                .map_or("member", |membership| membership.role.as_str());

            json!({ "id": user.id, "name": user.name, "email": user.email, "workspace_role": role })
        })
        .collect()
}
