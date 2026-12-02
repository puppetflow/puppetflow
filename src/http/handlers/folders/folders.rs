use laravel::db;
use laravel::prelude::*;
use laravel::validation::{DatabaseRules, Rule, Rules, Sometimes, ValidatesRequest};
use serde_json::{Map, Value, json};

use crate::http::{CurrentContext, back_with_error, back_with_success};
use crate::models::{Folder, User, Workspace};
use crate::proprietary::authorization::on_behalf::resolve_owner_or_fail;
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::policies::FolderPolicy;
use crate::services::auth::session;
use crate::services::workspace::cascade;
use crate::support::ids;
use crate::support::json::php_datetime_option;

const SELF_OR_DESCENDANT: &str = "Cannot move a folder into itself or one of its descendants.";

#[laravel::input]
pub struct StoreFolder {
    #[validate(required, max_length(255))]
    name: String,
    parent_id: Option<String>,
    is_shared: Sometimes<bool>,
    #[validate(exists(User::id))]
    owner_id: Option<String>,
    team_id: Option<String>,
}

impl ValidatesRequest for StoreFolder {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let Some(workspace) = Workspace::find(current_workspace_id(request)?).await? else {
            return Ok(false);
        };

        user.can(FolderPolicy::create, &workspace).await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let workspace_id = current_workspace_id(request)?;

        Ok(rules
            .field(
                "parent_id",
                [Rule::exists(Folder::id).filter(Folder::workspace_id.eq(workspace_id.clone()))],
            )
            .field(
                "team_id",
                [Rule::exists(WorkspaceTeam::id).filter(WorkspaceTeam::workspace_id.eq(workspace_id))],
            ))
    }
}

#[laravel::input]
pub struct UpdateFolder {
    #[validate(max_length(255))]
    name: Sometimes<String>,
    parent_id: Sometimes<Option<String>>,
    sort_order: Sometimes<i32>,
    is_shared: Sometimes<bool>,
}

impl ValidatesRequest for UpdateFolder {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let folder: Folder = request.model("folder").await?;

        user.can(FolderPolicy::update, &folder).await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let folder: Folder = request.model("folder").await?;

        Ok(rules.field(
            "parent_id",
            [Rule::exists(Folder::id).filter(Folder::workspace_id.eq(folder.workspace_id))],
        ))
    }
}

#[laravel::input]
pub struct MoveFolder {
    parent_id: Option<String>,
}

impl ValidatesRequest for MoveFolder {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }
}

pub async fn store(CurrentContext { user, .. }: CurrentContext, request: Request) -> laravel::Result<Response> {
    let wants_json = request.wants_json();
    let workspace_id = current_workspace_id(&request)?;
    let input: StoreFolder = request.validate().await?;

    let mut owner_id = user.id.clone();
    let mut is_shared = input.is_shared.present().copied();
    let mut parent_id = None;
    let mut team_id = None;

    if let Some(requested_parent) = input.parent_id.filter(|id| !id.is_empty()) {
        let parent = workspace_folder(&workspace_id, &requested_parent).await?;
        user.authorize(FolderPolicy::view, &parent).await?;
        parent_id = Some(parent.id.clone());
        team_id = Some(parent.team_id.clone());
        is_shared = Some(parent.is_shared);
        if !parent.is_shared
            && let Some(parent_owner) = parent.owner_id
        {
            // A personal subfolder must belong to the parent's owner, otherwise it is unreachable in every sidebar tree.
            owner_id = parent_owner;
        }
    } else if let Some(requested_team) = input.team_id.filter(|id| !id.is_empty()) {
        let team = WorkspaceTeam::query()
            .filter(WorkspaceTeam::workspace_id.eq(&workspace_id))
            .filter(WorkspaceTeam::id.eq(&requested_team))
            .first_or_fail()
            .await?;
        let destination = Folder::query()
            .filter(Folder::team_id.eq(&team.id))
            .filter(Folder::parent_id.is_null())
            .first_or_fail()
            .await?;
        user.authorize(FolderPolicy::view, &destination).await?;
        team_id = Some(Some(team.id));
        is_shared = Some(true);
    } else if !is_shared.unwrap_or(false)
        && let Some(requested_owner) = input.owner_id.filter(|id| !id.trim().is_empty())
    {
        // Instance admins browsing another user's personal space create root folders on behalf of that user.
        let member_id = workspace_member_id(&requested_owner, &workspace_id)
            .await?
            .or_abort(404)?;
        owner_id = resolve_owner_or_fail(&user, &workspace_id, &member_id).await?.id;
    }

    let mut folder = Folder::create()
        .id(ids::generate(Folder::ID_PREFIX))
        .name(&input.name)
        .workspace_id(&workspace_id)
        .owner_id(Some(owner_id.clone()))
        .parent_id(parent_id.clone())
        .team_id(team_id.clone().flatten());
    if let Some(is_shared) = is_shared {
        folder = folder.is_shared(is_shared);
    }
    let folder = folder.await?;

    if wants_json {
        let mut attributes = Map::new();
        attributes.insert("name".to_owned(), json!(folder.name));
        if let Some(is_shared) = is_shared {
            attributes.insert("is_shared".to_owned(), json!(is_shared));
        }
        attributes.insert("workspace_id".to_owned(), json!(folder.workspace_id));
        attributes.insert("owner_id".to_owned(), json!(owner_id));
        if parent_id.is_some() {
            attributes.insert("parent_id".to_owned(), json!(folder.parent_id));
        }
        if team_id.is_some() {
            attributes.insert("team_id".to_owned(), json!(folder.team_id));
        }
        attributes.insert("id".to_owned(), json!(folder.id));
        attributes.insert("updated_at".to_owned(), timestamp(&folder.updated_at)?);
        attributes.insert("created_at".to_owned(), timestamp(&folder.created_at)?);

        return Ok((StatusCode::CREATED, Json(Value::Object(attributes))).into_response());
    }

    Ok(back_with_success("Folder created.").into_response())
}

pub async fn update(
    CurrentContext { user, .. }: CurrentContext,
    mut folder: Folder,
    request: Request,
) -> laravel::Result<Redirect> {
    let input: UpdateFolder = request.validate().await?;

    let parent = match input.parent_id.present() {
        Some(Some(parent_id)) => {
            let parent = workspace_folder(&folder.workspace_id, parent_id).await?;
            user.authorize(FolderPolicy::view, &parent).await?;
            if is_self_or_descendant(&folder, &parent).await? {
                return Err(laravel::abort_with(422, SELF_OR_DESCENDANT));
            }
            Sometimes::Present(Some(parent))
        }
        Some(None) => Sometimes::Present(None),
        None => Sometimes::Missing,
    };

    let mut update = folder.update();
    if let Some(name) = input.name.present() {
        update = update.name(name.clone());
    }
    if let Some(sort_order) = input.sort_order.present() {
        update = update.sort_order(*sort_order);
    }
    if let Some(is_shared) = input.is_shared.present() {
        update = update.is_shared(*is_shared);
    }
    match parent {
        Sometimes::Present(Some(parent)) => {
            update = update
                .parent_id(Some(parent.id))
                .team_id(parent.team_id)
                .is_shared(parent.is_shared);
        }
        Sometimes::Present(None) => update = update.parent_id(None::<String>),
        Sometimes::Missing => {}
    }
    update.await?;

    Ok(back_with_success("Folder updated."))
}

pub async fn move_folder(
    CurrentContext { user, .. }: CurrentContext,
    mut folder: Folder,
    request: Request,
) -> laravel::Result<Redirect> {
    user.authorize(FolderPolicy::update, &folder).await?;
    let input: MoveFolder = request.validate().await?;

    let parent = match input.parent_id.filter(|id| !id.is_empty()) {
        Some(parent_id) => Some(workspace_folder(&folder.workspace_id, &parent_id).await?),
        None => None,
    };

    let Some(parent) = parent else {
        folder.update().parent_id(None::<String>).await?;

        return Ok(back_with_success("Folder moved."));
    };

    user.authorize(FolderPolicy::view, &parent).await?;
    if is_self_or_descendant(&folder, &parent).await? {
        return Ok(back_with_error(SELF_OR_DESCENDANT));
    }

    folder
        .update()
        .parent_id(Some(parent.id.clone()))
        .team_id(parent.team_id.clone())
        .is_shared(parent.is_shared)
        .await?;

    Ok(back_with_success("Folder moved."))
}

pub async fn destroy(CurrentContext { user, .. }: CurrentContext, folder: Folder) -> laravel::Result<Redirect> {
    user.authorize(FolderPolicy::delete, &folder).await?;

    if folder.team_id.is_some() && folder.parent_id.is_none() {
        return Ok(back_with_error("Team root folders cannot be deleted directly."));
    }

    db::transaction_with_attempts(3, async |_| cascade::delete_folder(folder.clone()).await).await?;

    Ok(back_with_success("Folder deleted."))
}

async fn workspace_folder(workspace_id: &str, id: &str) -> laravel::Result<Folder> {
    Folder::query()
        .filter(Folder::workspace_id.eq(workspace_id))
        .filter(Folder::id.eq(id))
        .first_or_fail()
        .await
}

async fn is_self_or_descendant(folder: &Folder, destination: &Folder) -> laravel::Result<bool> {
    let mut current = Some(destination.clone());
    while let Some(candidate) = current {
        if candidate.id == folder.id {
            return Ok(true);
        }
        current = match candidate.parent_id {
            Some(parent_id) => Folder::find(parent_id).await?,
            None => None,
        };
    }

    Ok(false)
}

async fn workspace_member_id(user_id: &str, workspace_id: &str) -> laravel::Result<Option<String>> {
    let is_member = db::table("user_workspace")
        .filter(db::col("user_id").eq(user_id))
        .filter(db::col("workspace_id").eq(workspace_id))
        .exists()
        .await?;

    Ok(is_member.then(|| user_id.to_owned()))
}

fn current_workspace_id(request: &Request) -> laravel::Result<String> {
    Ok(request
        .session()?
        .get::<String>(session::CURRENT_WORKSPACE)
        .unwrap_or_default())
}

fn timestamp(value: &Option<laravel::time::Timestamp>) -> laravel::Result<Value> {
    Ok(php_datetime_option(value, serde_json::value::Serializer)?)
}
