use laravel::db::{self, Values, col};
use laravel::model::create;
use laravel::prelude::*;
use laravel::time::{Timestamp, civil};
use laravel::validation::InvalidInput;
use serde_json::{Map, Value};

use crate::dto::workspace::WorkspaceMutationData;
use crate::models::{User, Workspace, WorkspaceMcpSetting};
use crate::proprietary::services::feature_flags;
use crate::services::auth::identity;
use crate::services::workspace::authorizer::{self, WorkspaceAbility};
use crate::services::workspace::{rows, store};
use crate::support::json_column::JsonText;
use crate::support::{ids, str};

/// Creates a workspace owned by `owner`. `actor` must be allowed to create workspaces, and
/// `enforce_limit` applies the licensed workspace limit.
pub async fn create(
    owner: &User,
    data: &WorkspaceMutationData,
    actor: Option<&User>,
    enforce_limit: bool,
) -> laravel::Result<Workspace> {
    db::transaction_with_attempts(3, async |_| {
        if enforce_limit {
            identity::lock(&["workspace-quota"]).await?;
        }

        let locked = rows::users(&[actor.map(|actor| actor.id.as_str()), Some(&owner.id)]).await?;
        let locked_owner = rows::find(&locked, Some(&owner.id)).or_abort(404)?;
        authorizer::create(rows::find(&locked, actor.map(|actor| actor.id.as_str()))).await?;

        if enforce_limit {
            feature_flags::abort_if_workspace_limit_reached().await?;
        }

        insert(locked_owner, data).await
    })
    .await
}

/// The owner's first workspace, or a new one they own.
pub async fn ensure_owned(
    owner: &User,
    data: &WorkspaceMutationData,
    actor: Option<&User>,
    enforce_limit: bool,
) -> laravel::Result<Workspace> {
    db::transaction_with_attempts(3, async |_| {
        let personal = format!("personal-workspace:{}", owner.id);
        let mut keys = vec![personal.as_str()];
        if enforce_limit {
            keys.push("workspace-quota");
        }
        identity::lock(&keys).await?;

        let locked = rows::users(&[actor.map(|actor| actor.id.as_str()), Some(&owner.id)]).await?;
        let locked_owner = rows::find(&locked, Some(&owner.id)).or_abort(404)?;
        let existing = identity::member_workspaces(locked_owner)
            .order_by(Workspace::id.asc())
            .first()
            .await?;
        if let Some(existing) = existing {
            return Ok(existing);
        }

        authorizer::create(rows::find(&locked, actor.map(|actor| actor.id.as_str()))).await?;
        if enforce_limit {
            feature_flags::abort_if_workspace_limit_reached().await?;
        }

        insert(locked_owner, data).await
    })
    .await
}

/// Updates the workspace with `data.lookup_key`, or creates one when no workspace has it.
pub async fn upsert_by_lookup_key(
    owner: &User,
    data: &WorkspaceMutationData,
    actor: &User,
) -> laravel::Result<Workspace> {
    let Some(lookup_key) = data.lookup_key.as_deref().filter(|key| !key.is_empty()) else {
        return create(owner, data, Some(actor), true).await;
    };

    db::transaction_with_attempts(3, async |_| {
        identity::lock(&[&format!("lookup:{lookup_key}"), "workspace-quota"]).await?;
        let locked = rows::users(&[Some(&actor.id), Some(&owner.id)]).await?;
        let locked_actor = rows::find(&locked, Some(&actor.id)).or_abort(404)?;
        let locked_owner = rows::find(&locked, Some(&owner.id)).or_abort(404)?;
        let existing = Workspace::query()
            .filter(Workspace::lookup_key.eq(lookup_key))
            .first()
            .await?;

        if let Some(existing) = existing {
            let workspace = rows::workspace(&existing.id).await?;
            authorizer::workspace(Some(locked_actor), WorkspaceAbility::Update, &workspace).await?;

            return update(&workspace, data).await;
        }

        authorizer::create(Some(locked_actor)).await?;
        feature_flags::abort_if_workspace_limit_reached().await?;
        if !data.has_name() || data.name.as_deref().unwrap_or_default().trim().is_empty() {
            return Err(InvalidInput::new()
                .with("name", "The name field is required when creating a workspace.")
                .into());
        }

        insert(locked_owner, data).await
    })
    .await
}

pub async fn update(workspace: &Workspace, data: &WorkspaceMutationData) -> laravel::Result<Workspace> {
    apply(&workspace.id, &data.to_array()).await?;

    workspace.fresh().await?.or_abort(404)
}

pub async fn transfer_ownership(
    workspace: &Workspace,
    new_owner: &User,
    actor: Option<&User>,
) -> laravel::Result<Workspace> {
    db::transaction_with_attempts(3, async |_| {
        let locked = rows::users(&[actor.map(|actor| actor.id.as_str()), Some(&new_owner.id)]).await?;
        let locked_workspace = rows::workspace(&workspace.id).await?;
        authorizer::workspace(
            rows::find(&locked, actor.map(|actor| actor.id.as_str())),
            WorkspaceAbility::TransferOwnership,
            &locked_workspace,
        )
        .await?;
        store::upsert(&locked_workspace.id, &new_owner.id, "admin").await?;
        db::table("workspaces")
            .filter(col("id").eq(locked_workspace.id.as_str()))
            .update(
                Values::new()
                    .set("owner_id", new_owner.id.as_str())
                    .set("updated_at", laravel::now().timestamp()),
            )
            .await?;

        locked_workspace.fresh().await?.or_abort(404)
    })
    .await
}

async fn insert(owner: &User, data: &WorkspaceMutationData) -> laravel::Result<Workspace> {
    let mut attributes = data.to_array();
    let slug = match attributes
        .get("slug")
        .and_then(Value::as_str)
        .filter(|slug| !slug.is_empty())
    {
        Some(slug) => slug.to_owned(),
        None => {
            let name = attributes.get("name").and_then(Value::as_str).unwrap_or("workspace");
            let base = str::slug(name);
            let base = if base.is_empty() { "workspace".to_owned() } else { base };
            let base: String = base.chars().take(220).collect();

            format!("{base}-{}", laravel::str::random(12).to_lowercase())
        }
    };
    attributes.remove("slug");
    let name = attributes
        .remove("name")
        .and_then(|name| name.as_str().map(str::to_owned))
        .unwrap_or_default();

    let workspace = create!(Workspace {
        id: ids::generate(Workspace::ID_PREFIX),
        name,
        slug,
        owner_id: &owner.id,
    })
    .await?;
    apply(&workspace.id, &attributes).await?;
    WorkspaceMcpSetting::first_or_create(
        WorkspaceMcpSetting::workspace_id.eq(&workspace.id),
        create!(WorkspaceMcpSetting {
            workspace_id: &workspace.id,
            enabled: true,
            ..
        }),
    )
    .await?;
    store::upsert(&workspace.id, &owner.id, "admin").await?;

    workspace.fresh().await?.or_abort(404)
}

/// Writes the mutation's attributes to the workspace row, typed as their columns.
async fn apply(workspace_id: &str, attributes: &Map<String, Value>) -> laravel::Result<()> {
    if attributes.is_empty() {
        return Ok(());
    }

    let mut values = Values::new();
    for (column, value) in attributes {
        values = match column.as_str() {
            "name" | "slug" | "icon_type" | "default_flow_type" => {
                values.set(column, value.as_str().unwrap_or_default().to_owned())
            }
            "lookup_key" | "icon_value" | "icon_color" | "icon_upload_path" | "default_user_agent"
            | "default_language" | "default_flow_code" => values.set(column, value.as_str().map(str::to_owned)),
            "expires_at" => values.set(column, value.as_str().map(parse_date).transpose()?),
            "runs_retention_default"
            | "runs_retention_max"
            | "default_flow_timeout_seconds"
            | "max_flow_timeout_seconds" => values.set(column, value.as_i64().map(|value| value as i32)),
            "max_retries_default"
            | "max_retries_max"
            | "viewport_width"
            | "viewport_height"
            | "debug_log_object_depth"
            | "debug_log_array_limit"
            | "keyboard_speed" => values.set(column, value.as_i64().map(|value| value as i16)),
            "click_markers_enabled"
            | "allow_trigger_advertising"
            | "flow_run_access_follows_visibility"
            | "require_two_factor" => values.set(column, value.as_bool()),
            "default_flow_nodal_graph" => values.set(column, JsonText((!value.is_null()).then(|| value.clone()))),
            _ => values,
        };
    }

    db::table("workspaces")
        .filter(col("id").eq(workspace_id))
        .update(values.set("updated_at", laravel::now().timestamp()))
        .await?;

    Ok(())
}

/// Reads a date the way the `date` rule accepts one: a full timestamp, a date and time, or a date.
fn parse_date(value: &str) -> laravel::Result<Timestamp> {
    let value = value.trim();
    if let Ok(timestamp) = value.parse::<Timestamp>() {
        return Ok(timestamp);
    }

    let datetime = match value.parse::<civil::DateTime>() {
        Ok(datetime) => datetime,
        Err(_) => value.parse::<civil::Date>()?.at(0, 0, 0, 0),
    };

    Ok(datetime.in_tz("UTC")?.timestamp())
}
