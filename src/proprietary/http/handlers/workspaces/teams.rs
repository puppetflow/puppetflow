// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::db::{self, col};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::{
    DatabaseRules, Field, InvalidInput, Rule, RuleError, Rules, Sometimes, ValidatesRequest, ValidationRule,
};
use serde_json::{Value, json};

use crate::http::handlers::workspaces::shared::send_invitation;
use crate::http::{CurrentContext, CurrentWorkspace, FlashMessage};
use crate::models::{Folder, User, Workspace};
use crate::proprietary::authorization::is_instance_admin;
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::policies::{WorkspacePolicy, WorkspaceTeamPolicy};
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::workspace::teams;
use crate::services::auth::session;
use crate::services::workspace::invitation::{self, Invited};
use crate::support::{identity_email, ids};

#[laravel::input]
pub struct StoreTeam {
    #[validate(required, max_length(50))]
    name: String,
}

impl ValidatesRequest for StoreTeam {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        Ok(request.authenticated().await?)
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field(
            "name",
            [Rule::custom(UniqueTeamName {
                workspace_id: current_workspace_id(request)?,
                ignore: None,
            })],
        ))
    }
}

#[laravel::input]
pub struct UpdateTeam {
    #[validate(max_length(50))]
    name: Sometimes<String>,
}

impl ValidatesRequest for UpdateTeam {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        Ok(request.authenticated().await?)
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field(
            "name",
            [Rule::custom(UniqueTeamName {
                workspace_id: current_workspace_id(request)?,
                ignore: request.route("team_id").map(str::to_owned),
            })],
        ))
    }
}

#[laravel::input]
pub struct DestroyTeams {
    #[validate(required, min_items(1), distinct)]
    team_ids: Vec<String>,
}

impl ValidatesRequest for DestroyTeams {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        Ok(request.authenticated().await?)
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let workspace_id = current_workspace_id(request)?;

        Ok(rules.each_value(
            "team_ids",
            [Rule::exists(WorkspaceTeam::id).filter(WorkspaceTeam::workspace_id.eq(workspace_id))],
        ))
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct AddTeamMember {
    #[validate(required, exists(User::id))]
    user_id: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct InviteTeamMember {
    #[validate(required, email)]
    email: String,
}

/// Team names are unique per workspace, ignoring case.
struct UniqueTeamName {
    workspace_id: String,
    ignore: Option<String>,
}

impl ValidationRule for UniqueTeamName {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(name) = field.value.and_then(|value| value.as_str()) else {
            return Ok(());
        };
        let lowered = name.to_lowercase();
        let mut query = WorkspaceTeam::query()
            .filter(WorkspaceTeam::workspace_id.eq(&self.workspace_id))
            .filter(db::raw!("LOWER(name) = {lowered}"));
        if let Some(ignore) = &self.ignore {
            query = query.filter(WorkspaceTeam::id.ne(ignore));
        }

        if query.exists().await? {
            return Err(field.reject("A team with this name already exists."));
        }

        Ok(())
    }
}

pub async fn search(context: CurrentContext) -> laravel::Result<Json<Vec<Value>>> {
    feature_flags::abort_if_disabled("teams_enabled").await?;
    let CurrentContext {
        user,
        workspace,
        authorization,
    } = context;
    user.authorize(WorkspacePolicy::view, &workspace).await?;

    let mut query = WorkspaceTeam::query()
        .filter(WorkspaceTeam::workspace_id.eq(&workspace.id))
        .order_by(WorkspaceTeam::name.asc());
    if !user.can(WorkspacePolicy::manage_members, &workspace).await? {
        query = query.filter(WorkspaceTeam::id.is_in(&authorization.team_ids));
    }

    Ok(Json(
        query
            .get()
            .await?
            .iter()
            .map(|team| json!({ "id": team.id, "name": team.name }))
            .collect(),
    ))
}

pub async fn store(context: CurrentContext, request: Request) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("teams_enabled").await?;
    let CurrentContext { user, workspace, .. } = context;
    user.authorize(WorkspaceTeamPolicy::create, &workspace).await?;
    let form: StoreTeam = request.validate().await?;

    let team = create!(WorkspaceTeam {
        id: ids::generate(WorkspaceTeam::ID_PREFIX),
        workspace_id: &workspace.id,
        name: &form.name,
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

    Ok(Redirect::back().with_success(format!("Team \"{}\" created.", team.name)))
}

pub async fn update(
    CurrentWorkspace(workspace): CurrentWorkspace,
    Authenticated(user): Authenticated<User>,
    Params(team_id): Params<String>,
    request: Request,
) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("teams_enabled").await?;
    let mut team = current_team(&workspace, &team_id).await?;
    user.authorize(WorkspaceTeamPolicy::update, &team).await?;
    let form: UpdateTeam = request.validate().await?;

    if let Some(name) = form.name.present() {
        update!(team { name: name.clone() }).await?;
        update!(Folder::query()
            .filter(Folder::team_id.eq(&team.id))
            .filter(Folder::parent_id.is_null()) {
            name: name.clone(),
        })
        .await?;
    }

    Ok(Redirect::back().with_success("Team updated."))
}

pub async fn destroy(
    CurrentWorkspace(workspace): CurrentWorkspace,
    Authenticated(user): Authenticated<User>,
    Params(team_id): Params<String>,
) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("teams_enabled").await?;
    let team = current_team(&workspace, &team_id).await?;
    user.authorize(WorkspaceTeamPolicy::delete, &team).await?;

    db::transaction_with_attempts(3, async |_| teams::delete_team(team.clone()).await).await?;

    Ok(Redirect::back().with_success("Team deleted."))
}

pub async fn destroy_batch(
    CurrentWorkspace(_workspace): CurrentWorkspace,
    Authenticated(user): Authenticated<User>,
    request: Request,
) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("teams_enabled").await?;
    let form: DestroyTeams = request.validate().await?;

    let selected = WorkspaceTeam::query()
        .filter(WorkspaceTeam::id.is_in(&form.team_ids))
        .order_by(WorkspaceTeam::id.asc())
        .get()
        .await?;
    for team in &selected {
        user.authorize(WorkspaceTeamPolicy::delete, team).await?;
    }

    db::transaction_with_attempts(3, async |_| {
        for team in &selected {
            teams::delete_team(team.clone()).await?;
        }

        Ok(())
    })
    .await?;

    let count = selected.len();

    Ok(Redirect::back().with_success(if count == 1 {
        "Team deleted.".to_owned()
    } else {
        format!("{count} teams deleted.")
    }))
}

pub async fn add_member(
    CurrentWorkspace(workspace): CurrentWorkspace,
    Authenticated(actor): Authenticated<User>,
    Params(team_id): Params<String>,
    request: Request,
) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("teams_enabled").await?;
    let team = current_team(&workspace, &team_id).await?;
    actor.authorize(WorkspaceTeamPolicy::manage_members, &team).await?;
    let form: AddTeamMember = request.validate().await?;

    let user = User::query()
        .filter(User::id.eq(&form.user_id))
        .filter(db::exists(
            db::table("user_workspace")
                .filter(col("user_workspace.user_id").eq(col("users.id")))
                .filter(col("user_workspace.workspace_id").eq(team.workspace_id.as_str())),
        ))
        .first()
        .await?
        .or_abort(404)?;
    assert_can_manage_teams_of(&actor, &user.id).await?;

    teams::add_members(&team, std::slice::from_ref(&user.id), None, Some(&actor)).await?;

    Ok(Redirect::back().with_success("Member added to team."))
}

pub async fn invite_member(
    CurrentWorkspace(workspace): CurrentWorkspace,
    Authenticated(actor): Authenticated<User>,
    Params(team_id): Params<String>,
    request: Request,
) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("teams_enabled").await?;
    let team = current_team(&workspace, &team_id).await?;
    actor.authorize(WorkspaceTeamPolicy::manage_members, &team).await?;
    let form: InviteTeamMember = request.validate().await?;
    let email = identity_email::normalize(&form.email);

    let invited = invitation::invite_or_attach(
        &workspace,
        &email,
        "member",
        &actor,
        Some(false),
        Some(&actor),
        Some(&team),
    )
    .await?;
    let Invited::Invitation(invitation) = invited else {
        return Ok(Redirect::back().with_success("Member added to team."));
    };

    if let Err(error) = send_invitation(&invitation).await {
        return Ok(Redirect::back().with_errors(InvalidInput::new().with("invite_error", error.to_string())));
    }

    Ok(Redirect::back().with_success(format!("Invitation sent to {email}.")))
}

pub async fn remove_member(
    CurrentWorkspace(workspace): CurrentWorkspace,
    Authenticated(actor): Authenticated<User>,
    Params((team_id, user_id)): Params<(String, String)>,
) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("teams_enabled").await?;
    let team = current_team(&workspace, &team_id).await?;
    actor.authorize(WorkspaceTeamPolicy::manage_members, &team).await?;
    let user = User::query()
        .filter(User::id.eq(&user_id))
        .first()
        .await?
        .or_abort(404)?;
    let is_member = db::table("team_user")
        .filter(col("team_id").eq(team.id.as_str()))
        .filter(col("user_id").eq(user.id.as_str()))
        .exists()
        .await?;
    if !is_member {
        return Err(laravel::abort(404));
    }
    assert_can_manage_teams_of(&actor, &user.id).await?;

    let remaining: Vec<String> = db::table("team_user")
        .filter(col("team_id").eq(team.id.as_str()))
        .filter(col("user_id").ne(user.id.as_str()))
        .pluck::<String>("user_id")
        .await?;
    teams::replace_members(&team, &remaining, None, Some(&actor)).await?;

    Ok(Redirect::back().with_success("Member removed from team."))
}

/// Only instance administrators may change the teams of another instance administrator.
async fn assert_can_manage_teams_of(actor: &User, user_id: &str) -> laravel::Result<()> {
    if is_instance_admin(actor) {
        return Ok(());
    }

    let target = User::query()
        .filter(User::id.eq(user_id))
        .first()
        .await?
        .or_abort(404)?;
    if is_instance_admin(&target) {
        laravel::abort!(403, "Only an instance administrator can manage this member.");
    }

    Ok(())
}

async fn current_team(workspace: &Workspace, team_id: &str) -> laravel::Result<WorkspaceTeam> {
    WorkspaceTeam::query()
        .filter(WorkspaceTeam::workspace_id.eq(&workspace.id))
        .filter(WorkspaceTeam::id.eq(team_id))
        .first()
        .await?
        .or_abort(404)
}

fn current_workspace_id(request: &Request) -> laravel::Result<String> {
    Ok(request
        .session()?
        .get::<String>(session::CURRENT_WORKSPACE)
        .unwrap_or_default())
}
