use laravel::db::{self, Driver, col, values};
use laravel::hash::PasswordHash;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::InvalidInput;

use crate::models::{User, Workspace, WorkspaceInvitation, WorkspaceMcpSetting};
use crate::proprietary::authorization::is_instance_admin;
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::policies::WorkspacePolicy;
use crate::proprietary::services::feature_flags;
use crate::support::{identity_email, ids, str};

const ROLES: [&str; 3] = ["admin", "manager", "member"];

/// Serializes identity changes that touch the same keys, such as two first registrations racing
/// for the admin role. Must run inside a transaction.
pub async fn lock(keys: &[&str]) -> laravel::Result<()> {
    let mut keys = keys.to_vec();
    keys.sort_unstable();
    keys.dedup();

    if db::default_connection()?.driver() != Driver::Postgres {
        return Ok(());
    }

    for key in keys {
        db::query!("SELECT pg_advisory_xact_lock(hashtext('puppetflow:identity'), hashtext({key}))")
            .select()
            .await?;
    }

    Ok(())
}

/// The role of a user who signs up on their own: the first one becomes the instance admin.
pub async fn role_for_self_registration(email: Option<&str>) -> laravel::Result<&'static str> {
    if let Some(email) = email {
        lock(&[&format!("email:{}", identity_email::normalize(email))]).await?;
    }

    if User::query().exists().await? {
        return Ok("member");
    }

    lock(&["first-admin"]).await?;

    Ok(if User::query().exists().await? {
        "member"
    } else {
        "admin"
    })
}

pub struct NewUser<'a> {
    pub name: &'a str,
    pub email: &'a str,
    pub password: PasswordHash,
    pub role: &'a str,
    pub timezone: Option<&'a str>,
    pub can_create_workspace: Option<bool>,
}

pub async fn create_user(user: NewUser<'_>) -> laravel::Result<User> {
    let timezone = match user.timezone {
        Some(timezone) => timezone.to_owned(),
        None => laravel::config()
            .section::<crate::config::app::AppSettings>()
            .default_timezone
            .clone(),
    };
    let mut create = User::create()
        .id(ids::generate(User::ID_PREFIX))
        .name(user.name)
        .email(identity_email::normalize(user.email))
        .password(user.password)
        .role(user.role)
        .timezone(timezone);
    if let Some(can_create_workspace) = user.can_create_workspace {
        create = create.can_create_workspace(can_create_workspace);
    }

    create.await
}

pub async fn random_password() -> laravel::Result<PasswordHash> {
    laravel::hash::make(laravel::str::random(64)).await
}

pub async fn find_user_by_email(email: &str) -> laravel::Result<Option<User>> {
    User::first_where(User::email.eq(identity_email::normalize(email))).await
}

pub fn is_admin(user: &User) -> bool {
    is_instance_admin(user)
}

pub fn has_two_factor_enabled(user: &User) -> bool {
    user.two_factor_confirmed_at.is_some()
}

pub async fn belongs_to_workspace(user: &User, workspace_id: &str) -> laravel::Result<bool> {
    db::table("user_workspace")
        .filter(col("user_id").eq(user.id.as_str()))
        .filter(col("workspace_id").eq(workspace_id))
        .exists()
        .await
}

/// The workspace with this id, if the user may enter it: admins enter every workspace.
pub async fn accessible_workspace(user: &User, workspace_id: &str) -> laravel::Result<Option<Workspace>> {
    if !is_admin(user) && !belongs_to_workspace(user, workspace_id).await? {
        return Ok(None);
    }

    Workspace::find(workspace_id.to_owned()).await
}

pub fn member_workspaces(user: &User) -> db::Builder<Workspace> {
    let user_id = user.id.as_str();

    Workspace::query().filter(db::raw!(
        "workspaces.id IN (SELECT workspace_id FROM user_workspace WHERE user_id = {user_id})"
    ))
}

/// The workspace to open after signing in: the last one the user worked in, or else their first.
pub async fn preferred_workspace(user: &User) -> laravel::Result<Option<Workspace>> {
    if let Some(last) = user.last_workspace_id.as_deref()
        && let Some(workspace) = accessible_workspace(user, last).await?
    {
        return Ok(Some(workspace));
    }

    if is_admin(user) {
        Workspace::query().first().await
    } else {
        member_workspaces(user).first().await
    }
}

pub async fn remember_workspace(user: &User, workspace: Option<&Workspace>) -> laravel::Result<()> {
    let Some(workspace) = workspace else {
        return Ok(());
    };
    if user.last_workspace_id.as_deref() == Some(workspace.id.as_str()) {
        return Ok(());
    }

    update!(User::query().filter(User::id.eq(&user.id)) {
        last_workspace_id: Some(workspace.id.clone()),
    })
    .await?;

    Ok(())
}

/// The user's first workspace, or a new one they own. `actor` must be allowed to create
/// workspaces, and `enforce_limit` applies the licensed workspace limit.
pub async fn ensure_owned_workspace(
    owner: &User,
    name: &str,
    slug: Option<&str>,
    actor: Option<&User>,
    enforce_limit: bool,
) -> laravel::Result<Workspace> {
    db::transaction_with_attempts(3, async |_| {
        let personal = format!("personal-workspace:{}", owner.id);
        let mut keys = vec![personal.as_str()];
        if enforce_limit {
            keys.push("workspace-quota");
        }
        lock(&keys).await?;

        let owner = User::query()
            .filter(User::id.eq(&owner.id))
            .lock_for_update()
            .first()
            .await?
            .or_abort(404)?;
        let existing = member_workspaces(&owner).order_by(Workspace::id.asc()).first().await?;
        if let Some(existing) = existing {
            return Ok(existing);
        }

        if let Some(actor) = actor {
            crate::proprietary::authorization::AuthorizationContext::forget_all().await;
            actor.authorize(WorkspacePolicy::create, ()).await?;
        }
        if enforce_limit {
            feature_flags::abort_if_workspace_limit_reached().await?;
        }

        insert_workspace(&owner, name, slug).await
    })
    .await
}

async fn insert_workspace(owner: &User, name: &str, slug: Option<&str>) -> laravel::Result<Workspace> {
    let slug = match slug.filter(|slug| !slug.is_empty()) {
        Some(slug) => slug.to_owned(),
        None => {
            let base = str::slug(name);
            let base = if base.is_empty() { "workspace".to_owned() } else { base };
            let base: String = base.chars().take(220).collect();

            format!("{base}-{}", laravel::str::random(12).to_lowercase())
        }
    };

    let workspace = create!(Workspace {
        id: ids::generate(Workspace::ID_PREFIX),
        name,
        slug,
        owner_id: &owner.id,
    })
    .await?;
    WorkspaceMcpSetting::first_or_create(
        WorkspaceMcpSetting::workspace_id.eq(&workspace.id),
        create!(WorkspaceMcpSetting {
            workspace_id: &workspace.id,
            enabled: true,
            ..
        }),
    )
    .await?;
    upsert_membership(&workspace.id, &owner.id, "admin").await?;

    workspace.fresh().await?.or_abort(404)
}

pub async fn membership_role(workspace_id: &str, user_id: &str) -> laravel::Result<Option<String>> {
    db::table("user_workspace")
        .filter(col("workspace_id").eq(workspace_id))
        .filter(col("user_id").eq(user_id))
        .value("role")
        .await
}

pub async fn insert_membership(workspace_id: &str, user_id: &str, role: &str) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    db::table("user_workspace")
        .insert(values! {
            workspace_id: workspace_id,
            user_id: user_id,
            role: role,
            created_at: now,
            updated_at: now,
        })
        .await?;

    delete_member_invitation(workspace_id, user_id).await
}

pub async fn upsert_membership(workspace_id: &str, user_id: &str, role: &str) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    db::table("user_workspace")
        .upsert(
            [values! {
                workspace_id: workspace_id,
                user_id: user_id,
                role: role,
                created_at: now,
                updated_at: now,
            }],
            ["workspace_id", "user_id"],
            ["role", "updated_at"],
        )
        .await?;

    delete_member_invitation(workspace_id, user_id).await
}

pub async fn insert_team_membership(team_id: &str, workspace_id: &str, user_id: &str) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    db::table("team_user")
        .insert_or_ignore([values! {
            team_id: team_id,
            workspace_id: workspace_id,
            user_id: user_id,
            created_at: now,
            updated_at: now,
        }])
        .await?;

    Ok(())
}

async fn delete_member_invitation(workspace_id: &str, user_id: &str) -> laravel::Result<()> {
    let email: Option<String> = User::query().filter(User::id.eq(user_id)).value(User::email).await?;
    let Some(email) = email.filter(|email| !email.is_empty()) else {
        return Ok(());
    };

    WorkspaceInvitation::query()
        .filter(
            WorkspaceInvitation::workspace_id.eq(workspace_id)
                & WorkspaceInvitation::email.eq(identity_email::normalize(&email)),
        )
        .delete()
        .await?;

    Ok(())
}

/// Saves the name and password that an invited person registers with, for an administrator or
/// [`provision_invited_user`] to turn into an account.
pub async fn submit_invitation_registration(
    invitation: &WorkspaceInvitation,
    name: &str,
    password: Option<&str>,
    email_verified: bool,
) -> laravel::Result<WorkspaceInvitation> {
    let password = match password {
        Some(password) => Some(laravel::hash::make(password).await?),
        None => None,
    };

    db::transaction_with_attempts(3, async |_| {
        let mut locked = WorkspaceInvitation::query()
            .filter(WorkspaceInvitation::id.eq(invitation.id) & WorkspaceInvitation::expires_at.is_future())
            .lock_for_update()
            .first()
            .await?
            .or_abort(404)?;
        let now = laravel::now().timestamp();

        update!(locked {
            registration_name: Some(name.trim().to_owned()),
            registration_submitted_at: Some(now),
        })
        .await?;
        if let Some(password) = &password {
            update!(locked {
                registration_password: Some(password.as_str().to_owned())
            })
            .await?;
        }
        if email_verified {
            update!(locked {
                registration_email_verified_at: Some(now)
            })
            .await?;
        }

        locked.fresh().await?.or_abort(404)
    })
    .await
}

pub struct ProvisionedUser {
    pub user: User,
    pub created: bool,
    pub workspace: Workspace,
}

/// Creates the account of an invited person who submitted their registration, or adds an
/// existing account with the invitation's email to the workspace.
pub async fn provision_invited_user(invitation: &WorkspaceInvitation) -> laravel::Result<ProvisionedUser> {
    let email = identity_email::normalize(&invitation.email);

    db::transaction_with_attempts(3, async |_| {
        lock(&[&format!("email:{email}")]).await?;

        if let Some(existing) = find_user_by_email(&email).await? {
            let workspace = consume_invitation_locked(invitation, &existing).await?;
            return Ok(ProvisionedUser {
                user: existing,
                created: false,
                workspace,
            });
        }

        let workspace = lock_workspace(&invitation.workspace_id).await?;
        let locked = WorkspaceInvitation::query()
            .filter(
                WorkspaceInvitation::id.eq(invitation.id)
                    & WorkspaceInvitation::workspace_id.eq(&workspace.id)
                    & WorkspaceInvitation::expires_at.is_future()
                    & WorkspaceInvitation::registration_submitted_at.is_not_null(),
            )
            .lock_for_update()
            .first()
            .await?
            .or_abort(404)?;
        let role = valid_role(&locked.role)?;
        let team = locked_invitation_team(&locked, &workspace).await?;

        if identity_email::normalize(&locked.email) != email {
            return Err(InvalidInput::new()
                .with(
                    "email",
                    "The invitation email changed concurrently. Retry the operation.",
                )
                .into());
        }

        let password = match &locked.registration_password {
            Some(hash) => PasswordHash::from(hash.as_str()),
            None => random_password().await?,
        };
        let mut user = create_user(NewUser {
            name: locked.registration_name.as_deref().unwrap_or_default(),
            email: &email,
            password,
            role: "member",
            timezone: None,
            can_create_workspace: Some(locked.can_create_workspace),
        })
        .await?;
        if let Some(verified_at) = locked.registration_email_verified_at {
            update!(user {
                email_verified_at: Some(verified_at)
            })
            .await?;
        }
        insert_membership(&workspace.id, &user.id, role).await?;
        if let Some(team) = &team {
            insert_team_membership(&team.id, &workspace.id, &user.id).await?;
        }
        locked.delete().await?;

        Ok(ProvisionedUser {
            user,
            created: true,
            workspace,
        })
    })
    .await
}

/// Adds the user to the invitation's workspace with the invited role, then deletes the invitation.
pub async fn consume_invitation(invitation: &WorkspaceInvitation, user: &User) -> laravel::Result<Workspace> {
    db::transaction_with_attempts(3, async |_| consume_invitation_locked(invitation, user).await).await
}

async fn consume_invitation_locked(invitation: &WorkspaceInvitation, user: &User) -> laravel::Result<Workspace> {
    let email = identity_email::normalize(&invitation.email);
    lock(&[&format!("email:{email}")]).await?;

    let mut user = User::query()
        .filter(User::id.eq(&user.id))
        .lock_for_update()
        .first()
        .await?
        .or_abort(404)?;
    let workspace = lock_workspace(&invitation.workspace_id).await?;
    let locked = WorkspaceInvitation::query()
        .filter(
            WorkspaceInvitation::id.eq(invitation.id)
                & WorkspaceInvitation::workspace_id.eq(&workspace.id)
                & WorkspaceInvitation::expires_at.is_future(),
        )
        .lock_for_update()
        .first()
        .await?
        .or_abort(404)?;
    let role = valid_role(&locked.role)?;
    let current_role = membership_role(&workspace.id, &user.id).await?;
    let team = locked_invitation_team(&locked, &workspace).await?;

    if user.email != identity_email::normalize(&locked.email) {
        return Err(InvalidInput::new()
            .with("email", "This invitation was issued for a different email address.")
            .into());
    }

    if workspace.owner_id == user.id && role != "admin" {
        return Err(InvalidInput::new()
            .with("role", "A workspace owner must remain an administrator.")
            .into());
    }
    if current_role.as_deref() == Some("admin") && role != "admin" {
        let other_admin_exists = db::table("user_workspace")
            .filter(col("workspace_id").eq(workspace.id.as_str()))
            .filter(col("user_id").ne(user.id.as_str()))
            .filter(col("role").eq("admin"))
            .exists()
            .await?;
        if !other_admin_exists {
            return Err(InvalidInput::new()
                .with("role", "Cannot remove or demote the last workspace administrator.")
                .into());
        }
    }

    upsert_membership(&workspace.id, &user.id, role).await?;
    if let Some(team) = &team {
        insert_team_membership(&team.id, &workspace.id, &user.id).await?;
    }
    if !locked.can_create_workspace {
        update!(user {
            can_create_workspace: false
        })
        .await?;
    }
    locked.delete().await?;

    Ok(workspace)
}

async fn lock_workspace(workspace_id: &str) -> laravel::Result<Workspace> {
    Workspace::query()
        .filter(Workspace::id.eq(workspace_id))
        .lock_for_update()
        .first()
        .await?
        .or_abort(404)
}

async fn locked_invitation_team(
    invitation: &WorkspaceInvitation,
    workspace: &Workspace,
) -> laravel::Result<Option<WorkspaceTeam>> {
    let Some(team_id) = &invitation.team_id else {
        return Ok(None);
    };

    WorkspaceTeam::query()
        .filter(WorkspaceTeam::id.eq(team_id) & WorkspaceTeam::workspace_id.eq(&workspace.id))
        .lock_for_update()
        .first()
        .await?
        .or_abort(404)
        .map(Some)
}

fn valid_role(role: &str) -> laravel::Result<&'static str> {
    ROLES.into_iter().find(|candidate| *candidate == role).ok_or_else(|| {
        InvalidInput::new()
            .with("role", "The role must be admin, manager, or member.")
            .into()
    })
}

pub struct SafeModeIdentity {
    pub user: User,
    pub workspace: Workspace,
}

/// The safe-mode admin and the workspace it opens: the first admin, or a new one.
pub async fn provision_safe_mode(email: &str, name: &str, workspace_name: &str) -> laravel::Result<SafeModeIdentity> {
    let password = random_password().await?;
    let email = identity_email::normalize(email);

    db::transaction_with_attempts(3, async |_| {
        lock(&[&format!("email:{email}"), "first-admin", "safe-mode"]).await?;

        let admin = User::query()
            .filter(User::role.eq("admin"))
            .order_by(User::id.asc())
            .first()
            .await?;
        let user = match &admin {
            Some(admin) => admin.clone(),
            None => match find_user_by_email(&email).await? {
                Some(user) => user,
                None => {
                    create_user(NewUser {
                        name,
                        email: &email,
                        password: password.clone(),
                        role: "admin",
                        timezone: None,
                        can_create_workspace: Some(true),
                    })
                    .await?
                }
            },
        };

        lock(&[&format!("personal-workspace:{}", user.id)]).await?;
        let mut user = User::query()
            .filter(User::id.eq(&user.id))
            .lock_for_update()
            .first()
            .await?
            .or_abort(404)?;
        if admin.is_none() {
            update!(user {
                role: "admin",
                can_create_workspace: true
            })
            .await?;
        }

        let workspace = match Workspace::query().order_by(Workspace::id.asc()).first().await? {
            None => ensure_owned_workspace(&user, workspace_name, None, None, false).await?,
            Some(workspace) => {
                let mut workspace = lock_workspace(&workspace.id).await?;
                upsert_membership(&workspace.id, &user.id, "admin").await?;
                if workspace.owner_id.is_empty() {
                    update!(workspace {
                        owner_id: user.id.clone()
                    })
                    .await?;
                }
                workspace
            }
        };

        Ok(SafeModeIdentity {
            user: user.fresh().await?.or_abort(404)?,
            workspace: workspace.fresh().await?.or_abort(404)?,
        })
    })
    .await
}
