use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use laravel::db::{self, col};
use laravel::prelude::*;
use regex::Regex;
use serde_json::Value;

use crate::enums::IntegrationCategoryEnum;
use crate::models::{AiModel, DataTable, Flow, MediaAsset, NotificationChannel, User, UserVariable, Workspace};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use, shared_view};
use crate::proprietary::policies::{FlowPolicy, scoped};
use crate::proprietary::services::feature_flags;

static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\$\{(vars|channels|mailboxWatchers|aiModels|dataTables|mediaAssets)\.([a-zA-Z0-9_.-]+)\}$")
        .expect("valid regex")
});

struct Reference {
    namespace: String,
    kind: &'static str,
    id: String,
}

/// Blueprint defaults carry resource IDs from the publishing workspace: resets the references to
/// resources the user can't use in this workspace to their bare `${namespace}`.
pub async fn clear_unavailable(
    inputs: Option<&Value>,
    flow: &Flow,
    user: &User,
    workspace: &Workspace,
) -> laravel::Result<Option<Value>> {
    let Some(inputs) = inputs else {
        return Ok(None);
    };

    let mut ids_by_kind: HashMap<&'static str, Vec<String>> = HashMap::new();
    collect_references(inputs, &mut ids_by_kind);
    if ids_by_kind.is_empty() {
        return Ok(Some(inputs.clone()));
    }

    let available = available_ids(workspace, user, flow, &ids_by_kind).await?;

    Ok(Some(clear_value(inputs, &available)))
}

fn collect_references(values: &Value, ids_by_kind: &mut HashMap<&'static str, Vec<String>>) {
    let items: Vec<&Value> = match values {
        Value::Object(map) => map.values().collect(),
        Value::Array(items) => items.iter().collect(),
        _ => return,
    };

    for value in items {
        if let Some(reference) = reference(value) {
            ids_by_kind.entry(reference.kind).or_default().push(reference.id);
        } else {
            collect_references(value, ids_by_kind);
        }
    }
}

fn clear_value(value: &Value, available: &HashMap<&'static str, HashSet<String>>) -> Value {
    if let Some(reference) = reference(value) {
        let is_available = available
            .get(reference.kind)
            .is_some_and(|ids| ids.contains(&reference.id));

        return if is_available {
            value.clone()
        } else {
            Value::String(format!("${{{}}}", reference.namespace))
        };
    }

    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), clear_value(item, available)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(|item| clear_value(item, available)).collect()),
        other => other.clone(),
    }
}

fn reference(value: &Value) -> Option<Reference> {
    let captures = REFERENCE.captures(value.as_str()?)?;
    let namespace = captures[1].to_owned();
    // Variable references may target a nested path (${vars.<id>.path}); only the id has to exist.
    let id = if namespace == "vars" {
        captures[2].split('.').next().unwrap_or_default().to_owned()
    } else {
        captures[2].to_owned()
    };
    let kind = match namespace.as_str() {
        "vars" => "variables",
        "channels" => "notification_channels",
        "mailboxWatchers" => "mailbox_watchers",
        "aiModels" => "ai_models",
        "dataTables" => "data_tables",
        _ => "media_assets",
    };

    Some(Reference { namespace, kind, id })
}

async fn available_ids(
    workspace: &Workspace,
    actor: &User,
    flow: &Flow,
    ids_by_kind: &HashMap<&'static str, Vec<String>>,
) -> laravel::Result<HashMap<&'static str, HashSet<String>>> {
    if flow.workspace_id != workspace.id {
        return Err(laravel::abort(404));
    }
    actor.authorize(FlowPolicy::view, flow).await?;
    let context = AuthorizationContext::for_workspace(actor, &workspace.id).await?;

    let mut available = HashMap::new();
    for (kind, ids) in ids_by_kind {
        let mut ids: Vec<String> = ids.clone();
        ids.dedup();
        let found = match *kind {
            "ai_models" => ai_models(&context, actor, &ids).await?,
            "notification_channels" => notification_channels(&context, actor, &ids).await?,
            "data_tables" => data_tables(&context, actor, &ids).await?,
            "media_assets" => media_assets(&context, actor, &ids).await?,
            "variables" => variables(&context, actor, &ids).await?,
            // A flow created by the import has no mailbox watchers yet.
            _ => HashSet::new(),
        };
        available.insert(*kind, found);
    }

    Ok(available)
}

async fn ai_models(context: &AuthorizationContext, actor: &User, ids: &[String]) -> laravel::Result<HashSet<String>> {
    if !feature_flags::enabled("ai_enabled").await? {
        return Ok(HashSet::new());
    }

    let integrations = db::table("integrations")
        .select(["integrations.id"])
        .filter(col("integrations.category").eq(IntegrationCategoryEnum::Ai.value()))
        .filter(col("integrations.is_active").eq(true))
        .filter(col("integrations.stale").eq(false))
        .filter(shared_use(context, &SharedColumns::of("integrations")));
    let models = AiModel::query()
        .filter(AiModel::is_active.eq(true))
        .filter(AiModel::stale.eq(false))
        .filter(col("ai_models.ai_integration_id").is_in(integrations))
        .filter(AiModel::id.is_in(ids))
        .filter(shared_use(context, &SharedColumns::of("ai_models")))
        .get()
        .await?;

    let mut available = HashSet::new();
    for model in models {
        if scoped::can_use(actor, &model).await? {
            available.insert(model.id);
        }
    }

    Ok(available)
}

async fn notification_channels(
    context: &AuthorizationContext,
    actor: &User,
    ids: &[String],
) -> laravel::Result<HashSet<String>> {
    if !feature_flags::enabled("messenger_enabled").await? {
        return Ok(HashSet::new());
    }

    let integrations = db::table("integrations")
        .select(["integrations.id"])
        .filter(col("integrations.category").eq(IntegrationCategoryEnum::Messenger.value()))
        .filter(col("integrations.is_active").eq(true))
        .filter(col("integrations.stale").eq(false))
        .filter(shared_use(context, &SharedColumns::of("integrations")));
    let channels = NotificationChannel::query()
        .filter(NotificationChannel::is_active.eq(true))
        .filter(NotificationChannel::stale.eq(false))
        .filter(col("notification_channels.messenger_integration_id").is_in(integrations))
        .filter(NotificationChannel::id.is_in(ids))
        .filter(shared_use(context, &SharedColumns::of("notification_channels")))
        .get()
        .await?;

    let mut available = HashSet::new();
    for channel in channels {
        if scoped::can_use(actor, &channel).await? {
            available.insert(channel.id);
        }
    }

    Ok(available)
}

async fn data_tables(context: &AuthorizationContext, actor: &User, ids: &[String]) -> laravel::Result<HashSet<String>> {
    let tables = DataTable::query()
        .filter(DataTable::id.is_in(ids))
        .filter(shared_view(
            context,
            &SharedColumns::of("data_tables").scope("visibility"),
        ))
        .get()
        .await?;

    let mut available = HashSet::new();
    for table in tables {
        if scoped::can_view(actor, &table).await? {
            available.insert(table.id);
        }
    }

    Ok(available)
}

async fn media_assets(
    context: &AuthorizationContext,
    actor: &User,
    ids: &[String],
) -> laravel::Result<HashSet<String>> {
    let assets = MediaAsset::query()
        .filter(MediaAsset::id.is_in(ids))
        .filter(shared_use(
            context,
            &SharedColumns::of("media_assets").scope("visibility"),
        ))
        .get()
        .await?;

    let mut available = HashSet::new();
    for asset in assets {
        if scoped::can_use(actor, &asset).await? {
            available.insert(asset.id);
        }
    }

    Ok(available)
}

async fn variables(context: &AuthorizationContext, actor: &User, ids: &[String]) -> laravel::Result<HashSet<String>> {
    if !feature_flags::enabled("variables_enabled").await? {
        return Ok(HashSet::new());
    }

    let variables = UserVariable::query()
        .filter(UserVariable::stale.eq(false))
        .filter(UserVariable::id.is_in(ids))
        .filter(shared_use(context, &SharedColumns::of("user_variables")))
        .get()
        .await?;

    let mut available = HashSet::new();
    for variable in variables {
        if scoped::can_use(actor, &variable).await? {
            available.insert(variable.id);
        }
    }

    Ok(available)
}
