use laravel::db;
use laravel::hash::PasswordHash;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::InvalidInput;

use crate::models::{User, Workspace, WorkspaceInvitation};
use crate::proprietary::authorization::is_instance_admin;
use crate::proprietary::models::WorkspaceTeam;
use crate::services::auth::identity;
use crate::services::workspace::authorizer::{self, WorkspaceAbility};
use crate::services::workspace::{rows, rules, store};
use crate::support::identity_email;

pub enum Invited {
    Member(User),
    Invitation(WorkspaceInvitation),
}

pub struct ProvisionedUser {
    pub user: User,
    pub created: bool,
    pub workspace: Workspace,
}

/// Adds an existing account with `email` to the workspace (and team), or creates or refreshes the
/// pending invitation for that email.
pub async fn invite_or_attach(
    workspace: &Workspace,
    email: &str,
    role: &str,
    inviter: &User,
    can_create_workspace: Option<bool>,
    actor: Option<&User>,
    team: Option<&WorkspaceTeam>,
) -> laravel::Result<Invited> {
    db::transaction_with_attempts(3, async |_| {
        let email = identity_email::normalize(email);
        let role = rules::role(role)?;
        identity::lock(&[&format!("email:{email}")]).await?;
        let user = find_by_email(&email).await?;
        let actor_id = actor.unwrap_or(inviter).id.as_str();
        let locked = rows::users(&[
            Some(actor_id),
            Some(&inviter.id),
            user.as_ref().map(|user| user.id.as_str()),
        ])
        .await?;
        let locked_workspace = rows::workspace(&workspace.id).await?;
        let locked_actor = rows::find(&locked, Some(actor_id));
        let locked_inviter = rows::find(&locked, Some(&inviter.id)).or_abort(404)?;
        let locked_team = match team {
            Some(team) => Some(lock_team(&team.id, &locked_workspace).await?),
            None => None,
        };
        let current_role = match &user {
            Some(user) => store::role(&locked_workspace.id, &user.id).await?,
            None => None,
        };

        match &locked_team {
            Some(team) => {
                authorizer::team_membership(
                    locked_actor,
                    &locked_workspace,
                    team,
                    Some(role),
                    &[current_role.clone()],
                    true,
                )
                .await?
            }
            None => authorizer::membership(locked_actor, &locked_workspace, Some(role), None).await?,
        }

        if let Some(user) = &user {
            let Some(target) = rows::find(&locked, Some(&user.id)) else {
                return Err(InvalidInput::new()
                    .with("email", "The account no longer exists.")
                    .into());
            };
            if identity_email::normalize(&target.email) != email {
                return Err(InvalidInput::new()
                    .with("email", "The account email changed concurrently. Retry the operation.")
                    .into());
            }
            if current_role.is_some() && locked_team.is_none() {
                return Err(InvalidInput::new()
                    .with("email", "This user is already a member of this workspace.")
                    .into());
            }

            if current_role.is_none() {
                store::insert(&locked_workspace.id, &target.id, role).await?;
            }
            if let Some(team) = &locked_team {
                store::insert_team(&team.id, &locked_workspace.id, &target.id).await?;
            }
            let mut target = target.clone();
            if is_instance_admin(locked_inviter)
                && let Some(can_create_workspace) = can_create_workspace
            {
                update!(target { can_create_workspace }).await?;
            }

            return Ok(Invited::Member(target.fresh().await?.or_abort(404)?));
        }

        let team_id = locked_team.as_ref().map(|team| team.id.clone());
        let can_create = if locked_team.is_some() {
            Some(false)
        } else if is_instance_admin(locked_inviter) {
            can_create_workspace
        } else {
            None
        };
        let expires_at = laravel::now().checked_add(7.days())?.timestamp();
        let existing = WorkspaceInvitation::query()
            .filter(WorkspaceInvitation::workspace_id.eq(&locked_workspace.id))
            .filter(db::raw!("LOWER(email) = LOWER({email})"))
            .lock_for_update()
            .first()
            .await?;

        if let Some(mut existing) = existing {
            if locked_team.is_some() && existing.team_id != team_id {
                return Err(InvalidInput::new()
                    .with(
                        "email",
                        "An invitation already exists for this email outside this team.",
                    )
                    .into());
            }
            update!(existing {
                invited_by: locked_inviter.id.clone(),
                team_id: team_id.clone(),
                role: role.to_owned(),
                expires_at,
            })
            .await?;
            if let Some(can_create_workspace) = can_create {
                update!(existing { can_create_workspace }).await?;
            }

            return Ok(Invited::Invitation(existing.fresh().await?.or_abort(404)?));
        }

        let invitation = create!(WorkspaceInvitation {
            workspace_id: &locked_workspace.id,
            email: &email,
            invited_by: &locked_inviter.id,
            team_id,
            role,
            expires_at,
            can_create_workspace: can_create.unwrap_or(true),
            token: laravel::str::random(64),
            ..
        })
        .await?;

        Ok(Invited::Invitation(invitation))
    })
    .await
}

/// Adds `user` to the invitation's workspace with the invited (or overridden) role, then deletes
/// the invitation.
pub async fn consume(
    invitation: &WorkspaceInvitation,
    user: &User,
    actor: Option<&User>,
    role_override: Option<&str>,
) -> laravel::Result<Workspace> {
    db::transaction_with_attempts(3, async |_| {
        consume_locked(invitation, user, actor, role_override).await
    })
    .await
}

pub async fn submit_registration(
    invitation: &WorkspaceInvitation,
    name: &str,
    password: Option<&str>,
    email_verified: bool,
) -> laravel::Result<WorkspaceInvitation> {
    identity::submit_invitation_registration(invitation, name, password, email_verified).await
}

/// Creates the account of an invited person who submitted their registration, or adds the
/// existing account with the invitation's email to the workspace.
pub async fn provision_user(
    invitation: &WorkspaceInvitation,
    actor: Option<&User>,
    role_override: Option<&str>,
) -> laravel::Result<ProvisionedUser> {
    let provisioned = db::transaction_with_attempts(3, async |_| {
        let email = identity_email::normalize(&invitation.email);
        identity::lock(&[&format!("email:{email}")]).await?;

        if let Some(existing) = find_by_email(&email).await? {
            let workspace = consume_locked(invitation, &existing, actor, role_override).await?;
            return Ok(ProvisionedUser {
                user: existing,
                created: false,
                workspace,
            });
        }

        let locked = rows::users(&[actor_id(actor)]).await?;
        let locked_workspace = rows::workspace(&invitation.workspace_id).await?;
        let locked_invitation = WorkspaceInvitation::query()
            .filter(WorkspaceInvitation::id.eq(invitation.id))
            .filter(WorkspaceInvitation::workspace_id.eq(&locked_workspace.id))
            .filter(WorkspaceInvitation::expires_at.is_future())
            .filter(WorkspaceInvitation::registration_submitted_at.is_not_null())
            .lock_for_update()
            .first()
            .await?
            .or_abort(404)?;
        let locked_actor = rows::find(&locked, actor_id(actor));
        let role = rules::role(role_override.unwrap_or(&locked_invitation.role))?;
        let locked_team = invitation_team(&locked_invitation, &locked_workspace).await?;
        match &locked_team {
            Some(team) => {
                authorizer::team_membership(locked_actor, &locked_workspace, team, Some(role), &[None], true).await?
            }
            None => authorizer::membership(locked_actor, &locked_workspace, Some(role), None).await?,
        }

        if identity_email::normalize(&locked_invitation.email) != email {
            return Err(InvalidInput::new()
                .with(
                    "email",
                    "The invitation email changed concurrently. Retry the operation.",
                )
                .into());
        }

        let password = match &locked_invitation.registration_password {
            Some(hash) => PasswordHash::from(hash.as_str()),
            None => identity::random_password().await?,
        };
        let mut user = identity::create_user(identity::NewUser {
            name: locked_invitation.registration_name.as_deref().unwrap_or_default(),
            email: &email,
            password,
            role: "member",
            timezone: None,
            can_create_workspace: Some(locked_invitation.can_create_workspace),
        })
        .await?;
        if let Some(verified_at) = locked_invitation.registration_email_verified_at {
            update!(user {
                email_verified_at: Some(verified_at)
            })
            .await?;
        }
        store::insert(&locked_workspace.id, &user.id, role).await?;
        if let Some(team) = &locked_team {
            store::insert_team(&team.id, &locked_workspace.id, &user.id).await?;
        }
        locked_invitation.delete().await?;

        Ok(ProvisionedUser {
            user,
            created: true,
            workspace: locked_workspace,
        })
    })
    .await;

    match provisioned {
        Err(error) if db::is_unique_violation(&error) && error.to_string().contains("users_email") => {
            let user = find_by_email(&invitation.email).await?.or_abort(404)?;
            let workspace = consume(invitation, &user, actor, role_override).await?;

            Ok(ProvisionedUser {
                user,
                created: false,
                workspace,
            })
        }
        provisioned => provisioned,
    }
}

/// Extends the invitation by seven days from now.
pub async fn renew(invitation: &WorkspaceInvitation, actor: Option<&User>) -> laravel::Result<WorkspaceInvitation> {
    db::transaction_with_attempts(3, async |_| {
        let mut locked_invitation = lock_for_management(invitation, actor).await?;
        let expires_at = laravel::now().checked_add(7.days())?.timestamp();
        update!(locked_invitation { expires_at }).await?;

        locked_invitation.fresh().await?.or_abort(404)
    })
    .await
}

pub async fn cancel(invitation: &WorkspaceInvitation, actor: Option<&User>) -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        lock_for_management(invitation, actor).await?.delete().await?;

        Ok(())
    })
    .await
}

async fn lock_for_management(
    invitation: &WorkspaceInvitation,
    actor: Option<&User>,
) -> laravel::Result<WorkspaceInvitation> {
    let locked = rows::users(&[actor_id(actor)]).await?;
    let locked_workspace = rows::workspace(&invitation.workspace_id).await?;
    let locked_actor = rows::find(&locked, actor_id(actor));
    let locked_invitation = WorkspaceInvitation::query()
        .filter(WorkspaceInvitation::id.eq(invitation.id))
        .filter(WorkspaceInvitation::workspace_id.eq(&locked_workspace.id))
        .lock_for_update()
        .first()
        .await?
        .or_abort(404)?;

    match invitation_team(&locked_invitation, &locked_workspace).await? {
        Some(team) => authorizer::team_membership(locked_actor, &locked_workspace, &team, None, &[], false).await?,
        None => authorizer::workspace(locked_actor, WorkspaceAbility::ManageMembers, &locked_workspace).await?,
    }

    Ok(locked_invitation)
}

async fn consume_locked(
    invitation: &WorkspaceInvitation,
    user: &User,
    actor: Option<&User>,
    role_override: Option<&str>,
) -> laravel::Result<Workspace> {
    let email = identity_email::normalize(&invitation.email);
    identity::lock(&[&format!("email:{email}")]).await?;
    let locked = rows::users(&[actor_id(actor), Some(&user.id)]).await?;
    let locked_workspace = rows::workspace(&invitation.workspace_id).await?;
    let locked_invitation = WorkspaceInvitation::query()
        .filter(WorkspaceInvitation::id.eq(invitation.id))
        .filter(WorkspaceInvitation::workspace_id.eq(&locked_workspace.id))
        .filter(WorkspaceInvitation::expires_at.is_future())
        .lock_for_update()
        .first()
        .await?
        .or_abort(404)?;
    let role = rules::role(role_override.unwrap_or(&locked_invitation.role))?;
    let mut locked_user = rows::find(&locked, Some(&user.id)).cloned().or_abort(404)?;
    let locked_actor = rows::find(&locked, actor_id(actor));
    let current_role = store::role(&locked_workspace.id, &locked_user.id).await?;
    let locked_team = invitation_team(&locked_invitation, &locked_workspace).await?;
    match &locked_team {
        Some(team) => {
            authorizer::team_membership(
                locked_actor,
                &locked_workspace,
                team,
                Some(role),
                &[current_role.clone()],
                true,
            )
            .await?
        }
        None => authorizer::membership(locked_actor, &locked_workspace, Some(role), current_role.as_deref()).await?,
    }

    let invited_email = locked_invitation.email.as_str();
    let email_matches = User::query()
        .filter(User::id.eq(&locked_user.id))
        .filter(db::raw!("LOWER(email) = LOWER({invited_email})"))
        .exists()
        .await?;
    if !email_matches {
        return Err(InvalidInput::new()
            .with("email", "This invitation was issued for a different email address.")
            .into());
    }

    rules::owner_remains_admin(&locked_workspace, &locked_user.id, Some(role))?;
    rules::admin_change_is_safe(
        &locked_workspace.id,
        &locked_user.id,
        current_role.as_deref(),
        Some(role),
    )
    .await?;
    store::upsert(&locked_workspace.id, &locked_user.id, role).await?;
    if let Some(team) = &locked_team {
        store::insert_team(&team.id, &locked_workspace.id, &locked_user.id).await?;
    }

    if !locked_invitation.can_create_workspace {
        update!(locked_user {
            can_create_workspace: false
        })
        .await?;
    }
    locked_invitation.delete().await?;

    Ok(locked_workspace)
}

async fn invitation_team(
    invitation: &WorkspaceInvitation,
    workspace: &Workspace,
) -> laravel::Result<Option<WorkspaceTeam>> {
    match &invitation.team_id {
        Some(team_id) => lock_team(team_id, workspace).await.map(Some),
        None => Ok(None),
    }
}

async fn lock_team(team_id: &str, workspace: &Workspace) -> laravel::Result<WorkspaceTeam> {
    WorkspaceTeam::query()
        .filter(WorkspaceTeam::id.eq(team_id))
        .filter(WorkspaceTeam::workspace_id.eq(&workspace.id))
        .lock_for_update()
        .first()
        .await?
        .or_abort(404)
}

async fn find_by_email(email: &str) -> laravel::Result<Option<User>> {
    User::query()
        .filter(db::raw!("LOWER(email) = LOWER({email})"))
        .first()
        .await
}

fn actor_id(actor: Option<&User>) -> Option<&str> {
    actor.map(|actor| actor.id.as_str())
}
