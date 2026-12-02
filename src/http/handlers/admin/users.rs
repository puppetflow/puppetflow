use std::collections::HashMap;

use laravel::auth::{Auth, Authenticated};
use laravel::db::{self, col};
use laravel::hash::{self, Password};
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::Sometimes;
use serde_json::{Map, Value, json};

use crate::http::FlashMessage;
use crate::models::{ApiKey, Flow, RegistrationRequest, User, Workspace};
use crate::proprietary::authorization::is_instance_admin;
use crate::services::admin::user_deletion;
use crate::services::auth::identity::{self, NewUser};
use crate::services::auth::session::{self, CURRENT_WORKSPACE};
use crate::services::flow::persistence;
use crate::services::flow::serialization::insert_flow_attribute;
use crate::services::storage::uploads;
use crate::services::workspace::{membership, registration_approval, rows, user_identity};
use crate::support::identity_email;
use crate::support::json::format as php_date;

const IMPERSONATOR: &str = "impersonate.admin_id";
const IMPERSONATOR_WORKSPACE: &str = "impersonate.admin_workspace_id";

#[laravel::query]
pub struct UserFilters {
    edit: Option<String>,
}

#[laravel::query]
pub struct UserSearch {
    id: Option<String>,
    q: Option<String>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct StoreUser {
    #[validate(required, max_length(255))]
    name: String,
    #[transform(lowercase)]
    #[validate(required, email, unique(User::email))]
    email: String,
    #[validate(required, password)]
    password: Password,
    #[validate(one_of("admin", "member"))]
    role: Sometimes<String>,
    can_create_workspace: Sometimes<bool>,
    #[validate(distinct, each(exists(Workspace::id)))]
    workspace_ids: Option<Vec<String>>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateUser {
    #[validate(max_length(255))]
    name: Sometimes<String>,
    #[transform(lowercase)]
    #[validate(email, unique(User::email, ignore = route("user")))]
    email: Sometimes<String>,
    password: Option<Password>,
    #[validate(one_of("admin", "member"))]
    role: Sometimes<String>,
    can_create_workspace: Sometimes<bool>,
    #[validate(distinct, each(exists(Workspace::id)))]
    workspace_ids: Sometimes<Vec<String>>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct DestroyUsers {
    #[validate(required, min_items(1), distinct, each(exists(User::id)))]
    user_ids: Vec<String>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct ApproveRegistration {
    #[validate(required, min_items(1), distinct, each(exists(Workspace::id)))]
    workspace_ids: Vec<String>,
}

pub async fn index(Query(filters): Query<UserFilters>) -> laravel::Result<Page> {
    let users = User::query().latest(User::created_at).paginate(20).await?;
    let mut serialized = serialize_users(users.items()).await?;
    let users = users.map(|user| serialized.remove(&user.id).unwrap_or(Value::Null));

    let editing_user = match filters.edit.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => match User::find(id.to_owned()).await? {
            Some(user) => serialize_users(std::slice::from_ref(&user))
                .await?
                .remove(&user.id)
                .unwrap_or(Value::Null),
            None => Value::Null,
        },
        None => Value::Null,
    };

    let all_workspaces: Vec<Value> = Workspace::query()
        .order_by(Workspace::name.asc())
        .get()
        .await?
        .iter()
        .map(|workspace| json!({ "id": workspace.id, "name": workspace.name, "icon_url": null }))
        .collect();

    let registration_requests: Vec<Value> = RegistrationRequest::query()
        .latest(RegistrationRequest::created_at)
        .get()
        .await?
        .iter()
        .map(|registration| {
            json!({
                "id": registration.id,
                "name": registration.name,
                "email": registration.email,
                "email_verified_at": registration.email_verified_at.as_ref().map(php_date),
                "origin": registration.origin,
                "created_at": registration.created_at.as_ref().map(php_date),
            })
        })
        .collect();

    Ok(inertia::render(
        "Admin/Users/Users",
        props! {
            users,
            editingUser => editing_user,
            allWorkspaces => all_workspaces,
            registrationRequests => registration_requests,
        },
    ))
}

pub async fn store(
    Authenticated(actor): Authenticated<User>,
    Valid(form): Valid<StoreUser>,
) -> laravel::Result<Redirect> {
    let password = hash::make(form.password.as_str()).await?;
    let email = identity_email::normalize(&form.email);

    db::transaction_with_attempts(3, async |_| {
        let user = identity::create_user(NewUser {
            name: &form.name,
            email: &email,
            password: password.clone(),
            role: form.role.present().map_or("member", String::as_str),
            timezone: None,
            can_create_workspace: Some(form.can_create_workspace.present().copied().unwrap_or(true)),
        })
        .await?;

        if let Some(workspace_ids) = form.workspace_ids.as_ref().filter(|ids| !ids.is_empty()) {
            let memberships = as_memberships(workspace_ids, |_| "member".to_owned());
            membership::replace(&user, &memberships, Some(&actor)).await?;
        }

        lock_and_authorize_instance_admin(&actor, &user).await?;

        Ok(())
    })
    .await?;

    Ok(Redirect::back().with_success("User created."))
}

pub async fn update(
    Authenticated(actor): Authenticated<User>,
    user: User,
    Valid(form): Valid<UpdateUser>,
) -> laravel::Result<Redirect> {
    if let Some(role) = form.role.present()
        && user.id == actor.id
        && role != "admin"
    {
        return Err(laravel::abort_with(400, "Cannot remove your own admin role."));
    }

    let password = match form.password.as_ref().filter(|password| !password.as_str().is_empty()) {
        Some(password) => Some(hash::make(password.as_str()).await?),
        None => None,
    };

    db::transaction_with_attempts(3, async |_| {
        if let Some(workspace_ids) = form.workspace_ids.present() {
            let existing = current_roles(&user.id).await?;
            let memberships = as_memberships(workspace_ids, |id| {
                existing.get(id).cloned().unwrap_or_else(|| "member".to_owned())
            });
            membership::replace(&user, &memberships, Some(&actor)).await?;
        }

        if let Some(email) = form.email.present() {
            let email = identity_email::normalize(email);
            if email != user.email {
                user_identity::change_email(&user, &email, Some(&actor)).await?;
            }
        }

        let mut locked = lock_and_authorize_instance_admin(&actor, &user).await?;
        update!(locked {
            name: form.name.present().cloned().unwrap_or_else(|| locked.name.clone()),
            password: password.clone().unwrap_or_else(|| locked.password.clone()),
            role: form.role.present().cloned().unwrap_or_else(|| locked.role.clone()),
            can_create_workspace: form
                .can_create_workspace
                .present()
                .copied()
                .unwrap_or(locked.can_create_workspace),
        })
        .await?;

        Ok(())
    })
    .await?;

    Ok(Redirect::back().with_success("User updated."))
}

pub async fn search(Query(search): Query<UserSearch>) -> laravel::Result<Json<Vec<Value>>> {
    let mut query = User::query();
    if let Some(id) = search.id.as_deref().filter(|id| !id.is_empty()) {
        query = query.filter(User::id.eq(id));
    } else if let Some(term) = search.q.as_deref().filter(|term| !term.is_empty() && *term != "0") {
        let pattern = format!("%{term}%");
        query = query.filter(db::raw!("(name like {pattern} or email like {pattern})"));
    }

    let users = query.order_by(User::name.asc()).limit(50).get().await?;

    Ok(Json(
        users
            .iter()
            .map(|user| json!({ "id": user.id, "name": user.name, "email": user.email, "icon_url": null }))
            .collect(),
    ))
}

pub async fn destroy(Authenticated(actor): Authenticated<User>, user: User) -> laravel::Result<Redirect> {
    if user.id == actor.id {
        return Err(laravel::abort_with(400, "Cannot delete yourself."));
    }

    let deleted = db::transaction_with_attempts(3, async |_| {
        let Some(locked) = User::query()
            .filter(User::id.eq(&user.id))
            .lock_for_update()
            .first()
            .await?
        else {
            return Ok(false);
        };
        if owned_flows_have_active_runs(&[locked.id.clone()]).await? {
            return Ok(false);
        }

        membership::prepare_user_deletion(&locked, Some(&actor)).await?;
        user_deletion::delete(locked).await?;

        Ok(true)
    })
    .await?;

    if !deleted {
        return Ok(Redirect::back()
            .with_error("Cannot delete a user who owns a flow with an active or cancellation-requested run."));
    }

    Ok(Redirect::back().with_success("User deleted."))
}

pub async fn destroy_batch(
    Authenticated(actor): Authenticated<User>,
    Valid(form): Valid<DestroyUsers>,
) -> laravel::Result<Redirect> {
    let ids: Vec<String> = User::query()
        .filter(User::id.is_in(&form.user_ids))
        .pluck(User::id)
        .await?;
    if ids.contains(&actor.id) {
        return Err(laravel::abort_with(400, "Cannot delete yourself."));
    }

    let deleted = db::transaction_with_attempts(3, async |_| {
        let users = User::query()
            .filter(User::id.is_in(&ids))
            .order_by(User::id.asc())
            .lock_for_update()
            .get()
            .await?;
        if users.len() != ids.len() {
            return Ok(false);
        }
        if owned_flows_have_active_runs(&ids).await? {
            return Ok(false);
        }

        for user in users {
            membership::prepare_user_deletion(&user, Some(&actor)).await?;
            user_deletion::delete(user).await?;
        }

        Ok(true)
    })
    .await?;

    if !deleted {
        return Ok(Redirect::back()
            .with_error("Cannot delete users who own a flow with an active or cancellation-requested run."));
    }

    let count = ids.len();
    Ok(Redirect::back().with_success(if count == 1 {
        "User deleted.".to_owned()
    } else {
        format!("{count} users deleted.")
    }))
}

pub async fn approve_registration_request(
    Authenticated(actor): Authenticated<User>,
    registration_request: RegistrationRequest,
    Valid(form): Valid<ApproveRegistration>,
) -> laravel::Result<Redirect> {
    let memberships = as_memberships(&form.workspace_ids, |_| "member".to_owned());
    registration_approval::approve(&registration_request, &memberships, &actor, true).await?;

    Ok(Redirect::back().with_success("Invitation request approved."))
}

pub async fn reject_registration_request(registration_request: RegistrationRequest) -> laravel::Result<Redirect> {
    registration_approval::reject(&registration_request).await?;

    Ok(Redirect::back().with_success("Invitation request rejected."))
}

pub async fn impersonate(
    auth: Auth<User>,
    Authenticated(actor): Authenticated<User>,
    current: Session,
    user: User,
) -> laravel::Result<Redirect> {
    if current.has(IMPERSONATOR) {
        return Err(laravel::abort_with(403, "Already impersonating."));
    }
    if user.id == actor.id {
        return Err(laravel::abort_with(400, "Cannot impersonate yourself."));
    }

    current.put(IMPERSONATOR, &actor.id);
    current.put(IMPERSONATOR_WORKSPACE, current.get::<String>(CURRENT_WORKSPACE));

    auth.login(&user).await?;

    let workspace = identity::member_workspaces(&user).first().await?;
    current.put(CURRENT_WORKSPACE, workspace.map(|workspace| workspace.id));

    Ok(Redirect::to(session::dashboard_url()))
}

pub async fn leave_impersonate(auth: Auth<User>, current: Session) -> laravel::Result<Redirect> {
    let admin_id = current.pull::<String>(IMPERSONATOR);
    let admin_workspace_id = current.pull::<String>(IMPERSONATOR_WORKSPACE);
    let Some(admin_id) = admin_id else {
        laravel::abort!(403);
    };

    if let Some(admin) = User::find(admin_id).await? {
        auth.login(&admin).await?;
    }
    current.put(CURRENT_WORKSPACE, admin_workspace_id);

    Ok(Redirect::to(laravel::url::to("/admin/users")))
}

async fn lock_and_authorize_instance_admin(actor: &User, target: &User) -> laravel::Result<User> {
    let locked = rows::users(&[Some(&actor.id), Some(&target.id)]).await?;
    if !rows::find(&locked, Some(&actor.id)).is_some_and(is_instance_admin) {
        laravel::abort!(403);
    }

    rows::find(&locked, Some(&target.id)).cloned().or_abort(404)
}

async fn owned_flows_have_active_runs(owner_ids: &[String]) -> laravel::Result<bool> {
    let flow_ids: Vec<String> = Flow::query()
        .filter(Flow::owner_id.is_in(owner_ids))
        .order_by(Flow::id.asc())
        .lock_for_update()
        .pluck(Flow::id)
        .await?;

    persistence::has_active_runs(&flow_ids).await
}

fn as_memberships(workspace_ids: &[String], role: impl Fn(&str) -> String) -> Vec<(String, String)> {
    workspace_ids.iter().map(|id| (id.clone(), role(id))).collect()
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

#[derive(db::FromRow)]
struct WorkspacePivot {
    user_id: String,
    workspace_id: String,
    role: String,
    created_at: Option<Timestamp>,
    updated_at: Option<Timestamp>,
}

/// Each user as a full record with its workspaces, owned flows and relation counts, by user id.
async fn serialize_users(users: &[User]) -> laravel::Result<HashMap<String, Value>> {
    if users.is_empty() {
        return Ok(HashMap::new());
    }
    let user_ids: Vec<&str> = users.iter().map(|user| user.id.as_str()).collect();

    let pivots: Vec<WorkspacePivot> = db::table("user_workspace")
        .select(["user_id", "workspace_id", "role", "created_at", "updated_at"])
        .filter(col("user_id").is_in(user_ids.clone()))
        .get()
        .await?;
    let workspace_ids: Vec<&str> = pivots.iter().map(|pivot| pivot.workspace_id.as_str()).collect();
    let workspaces: Vec<Workspace> = if workspace_ids.is_empty() {
        Vec::new()
    } else {
        Workspace::query()
            .filter(Workspace::id.is_in(workspace_ids))
            .get()
            .await?
    };

    let flows = Flow::query()
        .filter(Flow::owner_id.is_in(user_ids.clone()))
        .get()
        .await?;
    let api_key_owners: Vec<String> = ApiKey::query()
        .filter(ApiKey::user_id.is_in(user_ids))
        .pluck(ApiKey::user_id)
        .await?;

    let mut serialized = HashMap::new();
    for user in users {
        let mut attributes = user_array(user)?;

        let mut user_workspaces = Vec::new();
        for workspace in &workspaces {
            let Some(pivot) = pivots
                .iter()
                .find(|pivot| pivot.user_id == user.id && pivot.workspace_id == workspace.id)
            else {
                continue;
            };
            user_workspaces.push(json!({
                "id": workspace.id,
                "name": workspace.name,
                "icon_type": workspace.icon_type,
                "icon_value": workspace.icon_value,
                "icon_color": workspace.icon_color,
                "icon_upload_path": workspace.icon_upload_path,
                "icon_url": icon_url(&workspace.icon_type, workspace.icon_upload_path.as_deref())?,
                "pivot": {
                    "user_id": pivot.user_id,
                    "workspace_id": pivot.workspace_id,
                    "role": pivot.role,
                    "created_at": pivot.created_at.as_ref().map(php_date),
                    "updated_at": pivot.updated_at.as_ref().map(php_date),
                },
            }));
        }

        let mut owned_flows = Vec::new();
        for flow in flows.iter().filter(|flow| flow.owner_id == user.id) {
            owned_flows.push(json!({
                "id": flow.id,
                "name": flow.name,
                "owner_id": flow.owner_id,
                "icon_type": flow.icon_type,
                "icon_value": flow.icon_value,
                "icon_color": flow.icon_color,
                "icon_upload_path": flow.icon_upload_path,
                "icon_url": icon_url(&flow.icon_type, flow.icon_upload_path.as_deref())?,
                "library_locked": false,
            }));
        }

        let api_keys_count = api_key_owners.iter().filter(|owner| **owner == user.id).count();
        insert_flow_attribute(&mut attributes, "workspaces_count", json!(user_workspaces.len()));
        insert_flow_attribute(&mut attributes, "owned_flows_count", json!(owned_flows.len()));
        insert_flow_attribute(&mut attributes, "api_keys_count", json!(api_keys_count));
        attributes.insert("workspaces".to_owned(), Value::Array(user_workspaces));
        attributes.insert("owned_flows".to_owned(), Value::Array(owned_flows));

        serialized.insert(user.id.clone(), Value::Object(attributes));
    }

    Ok(serialized)
}

pub(super) fn user_array(user: &User) -> laravel::Result<Map<String, Value>> {
    let Value::Object(mut attributes) = serde_json::to_value(user)? else {
        return Ok(Map::new());
    };
    for (key, value) in [
        ("email_verified_at", &user.email_verified_at),
        ("created_at", &user.created_at),
        ("updated_at", &user.updated_at),
        ("two_factor_confirmed_at", &user.two_factor_confirmed_at),
    ] {
        attributes.insert(key.to_owned(), value.as_ref().map(php_date).into());
    }
    attributes.insert("icon_url".to_owned(), user.icon_url()?.into());

    Ok(attributes)
}

/// The icon URL of a record loaded without its `updated_at`, so the URL carries version 0.
pub(super) fn icon_url(icon_type: &str, path: Option<&str>) -> laravel::Result<Option<String>> {
    match path {
        Some(path) if icon_type == "upload" && !path.is_empty() => uploads::url(path, Some(0)).map(Some),
        _ => Ok(None),
    }
}
