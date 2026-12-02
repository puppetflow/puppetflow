// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

//! Query conditions that keep the records a user may see, for lists that policies can't filter
//! one record at a time.

use laravel::db::{self, Builder, Condition, col};

use crate::models::User;
use crate::proprietary::authorization::{AuthorizationContext, is_instance_admin, scope};
use crate::proprietary::services::feature_flags;

/// The columns of a resource shared by owner, workspace or team. Unqualified columns belong to
/// the resource's table.
#[derive(Clone, Debug)]
pub struct SharedColumns {
    table: String,
    workspace: String,
    owner: String,
    scope: String,
    team: String,
    include_unowned: bool,
    always_visible: Option<String>,
}

impl SharedColumns {
    pub fn of(table: &str) -> Self {
        Self {
            table: table.to_owned(),
            workspace: "workspace_id".to_owned(),
            owner: "user_id".to_owned(),
            scope: "scope".to_owned(),
            team: "team_id".to_owned(),
            include_unowned: false,
            always_visible: None,
        }
    }

    pub fn workspace(mut self, column: &str) -> Self {
        self.workspace = column.to_owned();
        self
    }

    pub fn owner(mut self, column: &str) -> Self {
        self.owner = column.to_owned();
        self
    }

    pub fn scope(mut self, column: &str) -> Self {
        self.scope = column.to_owned();
        self
    }

    pub fn team(mut self, column: &str) -> Self {
        self.team = column.to_owned();
        self
    }

    /// Only applies to [`shared_view`].
    pub fn include_unowned(mut self) -> Self {
        self.include_unowned = true;
        self
    }

    pub fn always_visible(mut self, column: &str) -> Self {
        self.always_visible = Some(column.to_owned());
        self
    }

    fn qualified(&self, column: &str) -> String {
        if column.contains('.') {
            column.to_owned()
        } else {
            format!("{}.{column}", self.table)
        }
    }
}

pub fn shared_view(context: &AuthorizationContext, columns: &SharedColumns) -> Condition {
    let in_workspace = col(columns.qualified(&columns.workspace)).eq(context.workspace_id.as_str());
    if scope::is_administrator(context) {
        return in_workspace;
    }

    let owner = columns.qualified(&columns.owner);
    let scope = columns.qualified(&columns.scope);
    let mut visible = vec![col(&owner).eq(context.user.id.as_str())];
    visible.extend(shared_scopes(context, &scope, &columns.qualified(&columns.team)));
    if columns.include_unowned {
        visible.push(col(&owner).is_null());
    }
    if let Some(column) = &columns.always_visible {
        visible.push(col(columns.qualified(column)).eq(true));
    }

    in_workspace & db::any(visible)
}

pub fn shared_use(context: &AuthorizationContext, columns: &SharedColumns) -> Condition {
    let in_workspace = col(columns.qualified(&columns.workspace)).eq(context.workspace_id.as_str());
    if context.is_instance_admin() {
        return in_workspace;
    }

    let scope = columns.qualified(&columns.scope);
    let mut usable = vec![
        col(&scope).is_in(["owner", "user"]) & col(columns.qualified(&columns.owner)).eq(context.user.id.as_str()),
    ];
    usable.extend(shared_scopes(context, &scope, &columns.qualified(&columns.team)));
    if let Some(column) = &columns.always_visible {
        usable.push(col(columns.qualified(column)).eq(true));
    }

    in_workspace & db::any(usable)
}

pub fn flows(context: &AuthorizationContext) -> Condition {
    let in_workspace = col("flows.workspace_id").eq(context.workspace_id.as_str());
    if scope::is_administrator(context) {
        return in_workspace;
    }

    let mut visible = vec![col("flows.owner_id").eq(context.user.id.as_str())];
    visible.extend(shared_scopes(context, "flows.visibility", "flows.team_id"));

    in_workspace & db::any(visible)
}

/// The flows `user` may see across every workspace they belong to, or only in `workspace_id`.
pub async fn flows_for_user(user: &User, workspace_id: Option<&str>) -> laravel::Result<Condition> {
    let mut conditions: Vec<Condition> = workspace_id
        .map(|workspace_id| col("flows.workspace_id").eq(workspace_id))
        .into_iter()
        .collect();
    if is_instance_admin(user) {
        return Ok(db::all(conditions));
    }

    conditions.push(col("flows.workspace_id").is_in(active_workspaces()));

    let mut visible =
        vec![col("flows.owner_id").eq(user.id.as_str()) & col("flows.workspace_id").is_in(memberships(user))];
    if feature_flags::workspace_sharing_enabled().await? {
        visible.push(col("flows.workspace_id").is_in(memberships(user).filter(col("user_workspace.role").eq("admin"))));
        visible.push(col("flows.visibility").eq("workspace") & col("flows.workspace_id").is_in(memberships(user)));
    }
    if feature_flags::teams_enabled().await? {
        visible.push(col("flows.visibility").eq("team") & col("flows.team_id").is_in(team_memberships(user)));
    }
    conditions.push(db::any(visible));

    Ok(db::all(conditions))
}

pub fn folders(context: &AuthorizationContext) -> Condition {
    let in_workspace = col("folders.workspace_id").eq(context.workspace_id.as_str());
    if scope::is_administrator(context) {
        return in_workspace;
    }

    let mut visible = vec![col("folders.is_shared").eq(false) & col("folders.owner_id").eq(context.user.id.as_str())];
    if context.workspace_sharing_enabled && context.is_workspace_member {
        visible.push(col("folders.is_shared").eq(true) & col("folders.team_id").is_null());
    }
    if context.teams_enabled && !context.team_ids.is_empty() {
        visible.push(col("folders.is_shared").eq(true) & col("folders.team_id").is_in(&context.team_ids));
    }

    in_workspace & db::any(visible)
}

/// The folders `user` may see across every workspace they belong to, or only in `workspace_id`.
pub async fn folders_for_user(user: &User, workspace_id: Option<&str>) -> laravel::Result<Condition> {
    let mut conditions: Vec<Condition> = workspace_id
        .map(|workspace_id| col("folders.workspace_id").eq(workspace_id))
        .into_iter()
        .collect();
    if is_instance_admin(user) {
        return Ok(db::all(conditions));
    }

    conditions.push(col("folders.workspace_id").is_in(active_workspaces()));

    let mut visible = vec![col("folders.is_shared").eq(false) & col("folders.owner_id").eq(user.id.as_str())];
    if feature_flags::workspace_sharing_enabled().await? {
        visible.push(
            col("folders.is_shared").eq(true)
                & col("folders.team_id").is_null()
                & col("folders.workspace_id").is_in(memberships(user)),
        );
    }
    if feature_flags::teams_enabled().await? {
        visible.push(col("folders.is_shared").eq(true) & col("folders.team_id").is_in(team_memberships(user)));
    }
    conditions.push(db::any(visible));

    Ok(db::all(conditions))
}

pub async fn flow_runs(context: &AuthorizationContext) -> laravel::Result<Condition> {
    let of_visible_flow = run_flow_matches(flows(context));
    if scope::is_administrator(context) {
        return Ok(of_visible_flow);
    }

    let access_follows_visibility: Option<bool> = db::table("workspaces")
        .filter(col("workspaces.id").eq(context.workspace_id.as_str()))
        .value("flow_run_access_follows_visibility")
        .await?;
    if access_follows_visibility.unwrap_or(false) {
        return Ok(of_visible_flow);
    }

    Ok(of_visible_flow
        & (col("flow_runs.triggered_by").eq(context.user.id.as_str())
            | run_flow_matches(
                col("flows.workspace_id").eq(context.workspace_id.as_str())
                    & col("flows.owner_id").eq(context.user.id.as_str()),
            )))
}

/// The runs `user` may see across every workspace they belong to, or only in `workspace_id`.
pub async fn flow_runs_for_user(user: &User, workspace_id: Option<&str>) -> laravel::Result<Condition> {
    let of_visible_flow = run_flow_matches(flows_for_user(user, workspace_id).await?);
    if is_instance_admin(user) {
        return Ok(of_visible_flow);
    }

    let mut own_flow = col("flows.owner_id").eq(user.id.as_str());
    if feature_flags::workspace_sharing_enabled().await? {
        own_flow |= col("flows.workspace_id").is_in(memberships(user).filter(col("user_workspace.role").eq("admin")));
    }

    let access_follows_visibility = db::table("workspaces")
        .select(["workspaces.id"])
        .filter(col("workspaces.flow_run_access_follows_visibility").eq(true));

    Ok(of_visible_flow
        & (run_flow_matches(col("flows.workspace_id").is_in(access_follows_visibility))
            | col("flow_runs.triggered_by").eq(user.id.as_str())
            | run_flow_matches(own_flow)))
}

fn shared_scopes(context: &AuthorizationContext, scope: &str, team: &str) -> Vec<Condition> {
    let mut conditions = Vec::new();
    if context.workspace_sharing_enabled && context.is_workspace_member {
        conditions.push(col(scope).eq("workspace"));
    }
    if context.teams_enabled && !context.team_ids.is_empty() {
        conditions.push(col(scope).eq("team") & col(team).is_in(&context.team_ids));
    }

    conditions
}

fn run_flow_matches(condition: Condition) -> Condition {
    db::exists(
        db::table("flows")
            .filter(col("flows.id").eq(col("flow_runs.flow_id")))
            .filter(condition),
    )
}

fn active_workspaces() -> Builder {
    db::table("workspaces")
        .select(["workspaces.id"])
        .filter(col("workspaces.expires_at").is_null() | col("workspaces.expires_at").is_future())
}

fn memberships(user: &User) -> Builder {
    db::table("user_workspace")
        .select(["user_workspace.workspace_id"])
        .filter(col("user_workspace.user_id").eq(user.id.as_str()))
}

fn team_memberships(user: &User) -> Builder {
    db::table("team_user")
        .select(["team_user.team_id"])
        .filter(col("team_user.user_id").eq(user.id.as_str()))
}
