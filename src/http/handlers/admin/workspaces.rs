use std::collections::HashMap;

use laravel::auth::Authenticated;
use laravel::db::{self, col};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::Sometimes;
use serde_json::{Map, Value, json};

use crate::dto::workspace::WorkspaceMutationData;
use crate::http::FlashMessage;
use crate::models::{Flow, User, Workspace};
use crate::proprietary::services::feature_flags;
use crate::services::workspace::{authorizer, cascade, provisioner};
use crate::support::json::format as php_date;

use super::users::icon_url;

#[laravel::query]
pub struct WorkspaceFilters {
    edit: Option<String>,
    #[serde(rename = "edit-workspace-owner")]
    edit_workspace_owner: Option<String>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct StoreWorkspace {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(date)]
    expires_at: Sometimes<Option<String>>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateWorkspace {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(date)]
    expires_at: Sometimes<Option<String>>,
    #[validate(
        max_length(255),
        regex(r"^[a-z][a-z0-9_-]*$"),
        unique(Workspace::lookup_key, ignore = route("workspace"))
    )]
    lookup_key: Sometimes<Option<String>>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct TransferOwnership {
    #[validate(required, exists(User::id))]
    owner_id: String,
}

pub async fn index(Query(filters): Query<WorkspaceFilters>) -> laravel::Result<Page> {
    let workspaces = Workspace::query().order_by(Workspace::name.asc()).paginate(20).await?;
    let workspace_count = workspaces.total();
    let mut serialized = serialize_workspaces(workspaces.items()).await?;
    let workspaces = workspaces.map(|workspace| serialized.remove(&workspace.id).unwrap_or(Value::Null));

    let editing_id = [filters.edit, filters.edit_workspace_owner]
        .into_iter()
        .flatten()
        .find(|id| !id.is_empty());
    let editing_workspace = match editing_id {
        Some(id) => match Workspace::find(id).await? {
            Some(workspace) => serialize_workspaces(std::slice::from_ref(&workspace))
                .await?
                .remove(&workspace.id)
                .unwrap_or(Value::Null),
            None => Value::Null,
        },
        None => Value::Null,
    };

    Ok(inertia::render(
        "Admin/Workspaces/Workspaces",
        props! {
            adminWorkspaces => workspaces,
            editingWorkspace => editing_workspace,
            workspaceLimit => feature_flags::limit("workspace_limit").await?,
            workspaceCount => workspace_count,
        },
    ))
}

pub async fn store(Authenticated(owner): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    authorizer::create(Some(&owner)).await?;
    let form: StoreWorkspace = request.validate().await?;
    feature_flags::abort_if_workspace_limit_reached().await?;

    let mut validated = Map::new();
    validated.insert("name".to_owned(), form.name.into());
    if let Some(expires_at) = form.expires_at.present() {
        validated.insert("expires_at".to_owned(), json!(expires_at));
    }
    provisioner::create(&owner, &mutation_data(&validated)?, Some(&owner), true).await?;

    Ok(Redirect::back().with_success("Workspace created."))
}

pub async fn update(workspace: Workspace, Valid(form): Valid<UpdateWorkspace>) -> laravel::Result<Redirect> {
    let mut validated = Map::new();
    validated.insert("name".to_owned(), form.name.into());
    if let Some(expires_at) = form.expires_at.present() {
        validated.insert("expires_at".to_owned(), json!(expires_at));
    }
    if let Some(lookup_key) = form.lookup_key.present() {
        validated.insert("lookup_key".to_owned(), json!(lookup_key));
    }
    provisioner::update(&workspace, &mutation_data(&validated)?).await?;

    Ok(Redirect::back().with_success("Workspace updated."))
}

pub async fn transfer_ownership(
    Authenticated(actor): Authenticated<User>,
    workspace: Workspace,
    Valid(form): Valid<TransferOwnership>,
) -> laravel::Result<Redirect> {
    let new_owner = User::find(form.owner_id).await?.or_abort(404)?;
    provisioner::transfer_ownership(&workspace, &new_owner, Some(&actor)).await?;

    Ok(Redirect::back().with_success(format!("Ownership transferred to {}.", new_owner.name)))
}

pub async fn destroy(workspace: Workspace) -> laravel::Result<Redirect> {
    db::transaction_with_attempts(3, async |_| cascade::delete_workspace(workspace.clone()).await).await?;

    Ok(Redirect::back().with_success("Workspace deleted."))
}

fn mutation_data(validated: &Map<String, Value>) -> laravel::Result<WorkspaceMutationData> {
    WorkspaceMutationData::from_validated(validated).map_err(|error| laravel::abort_with(422, error.to_string()))
}

#[derive(db::FromRow)]
struct UserPivot {
    workspace_id: String,
    user_id: String,
    role: String,
    created_at: Option<Timestamp>,
    updated_at: Option<Timestamp>,
}

/// Each workspace as a full record with its owner, members, flows and relation counts, by id.
async fn serialize_workspaces(workspaces: &[Workspace]) -> laravel::Result<HashMap<String, Value>> {
    if workspaces.is_empty() {
        return Ok(HashMap::new());
    }
    let workspace_ids: Vec<&str> = workspaces.iter().map(|workspace| workspace.id.as_str()).collect();

    let pivots: Vec<UserPivot> = db::table("user_workspace")
        .select(["workspace_id", "user_id", "role", "created_at", "updated_at"])
        .filter(col("workspace_id").is_in(workspace_ids.clone()))
        .get()
        .await?;
    let user_ids: Vec<&str> = pivots
        .iter()
        .map(|pivot| pivot.user_id.as_str())
        .chain(workspaces.iter().map(|workspace| workspace.owner_id.as_str()))
        .collect();
    let users: HashMap<String, User> = User::query()
        .filter(User::id.is_in(user_ids))
        .get()
        .await?
        .into_iter()
        .map(|user| (user.id.clone(), user))
        .collect();
    let flows = Flow::query()
        .filter(Flow::workspace_id.is_in(workspace_ids))
        .get()
        .await?;

    let mut serialized = HashMap::new();
    for workspace in workspaces {
        let mut attributes = workspace.to_array()?;

        let mut members = Vec::new();
        for pivot in pivots.iter().filter(|pivot| pivot.workspace_id == workspace.id) {
            let Some(user) = users.get(&pivot.user_id) else {
                continue;
            };
            members.push(json!({
                "id": user.id,
                "name": user.name,
                "avatar_path": user.avatar_path,
                "icon_type": user.icon_type,
                "icon_value": user.icon_value,
                "icon_color": user.icon_color,
                "updated_at": user.updated_at.as_ref().map(php_date),
                "icon_url": user.icon_url()?,
                "pivot": {
                    "workspace_id": pivot.workspace_id,
                    "user_id": pivot.user_id,
                    "role": pivot.role,
                    "created_at": pivot.created_at.as_ref().map(php_date),
                    "updated_at": pivot.updated_at.as_ref().map(php_date),
                },
            }));
        }

        let mut workspace_flows = Vec::new();
        for flow in flows.iter().filter(|flow| flow.workspace_id == workspace.id) {
            workspace_flows.push(json!({
                "id": flow.id,
                "name": flow.name,
                "workspace_id": flow.workspace_id,
                "icon_type": flow.icon_type,
                "icon_value": flow.icon_value,
                "icon_color": flow.icon_color,
                "icon_upload_path": flow.icon_upload_path,
                "icon_url": icon_url(&flow.icon_type, flow.icon_upload_path.as_deref())?,
                "library_locked": false,
            }));
        }

        let owner = match users.get(&workspace.owner_id) {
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

        attributes.insert("users_count".to_owned(), json!(members.len()));
        attributes.insert("flows_count".to_owned(), json!(workspace_flows.len()));
        attributes.insert("owner".to_owned(), owner);
        attributes.insert("users".to_owned(), Value::Array(members));
        attributes.insert("flows".to_owned(), Value::Array(workspace_flows));

        serialized.insert(workspace.id.clone(), Value::Object(attributes));
    }

    Ok(serialized)
}
