use std::collections::HashMap;

use indexmap::IndexMap;
use laravel::auth::Authorizable;
use laravel::db::{self, Condition, col};
use serde_json::{Map, Value, json};

use crate::enums::IntegrationCategoryEnum;
use crate::models::{
    AiModel, DataTable, DataTableColumn, Flow, MailboxWatcher, MediaAsset, NotificationChannel, Snippet,
    SnippetVersion, StoredUpload, User, UserVariable, Workspace, WorkspaceProxy,
};
use crate::policies::Ability;
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use, shared_view};
use crate::proprietary::policies::{FlowPolicy, scoped};
use crate::proprietary::services::feature_flags;
use crate::support::like::like;

pub const KINDS: [&str; 8] = [
    "ai_models",
    "notification_channels",
    "mailbox_watchers",
    "data_tables",
    "media_assets",
    "variables",
    "snippets",
    "workspace_proxies",
];

/// What a flow author may reference: the resources of each requested kind the actor may use.
#[derive(Clone, Debug, Default)]
pub struct ResourceQuery<'a> {
    pub flow: Option<&'a Flow>,
    pub kinds: Option<Vec<String>>,
    pub search: Option<String>,
    pub limit: Option<u64>,
    pub ids_by_kind: HashMap<String, Vec<String>>,
}

pub type Resources = IndexMap<&'static str, Vec<Value>>;

pub async fn project(workspace: &Workspace, actor: &User, query: ResourceQuery<'_>) -> laravel::Result<Resources> {
    if let Some(flow) = query.flow {
        if flow.workspace_id != workspace.id {
            return Err(laravel::abort(404));
        }
        actor.authorize(FlowPolicy::view, flow).await?;
    }

    let context = AuthorizationContext::for_workspace(actor, &workspace.id).await?;
    let search = query.search.as_deref().filter(|search| !search.is_empty());
    let mut resources = Resources::new();
    for kind in KINDS {
        if query
            .kinds
            .as_ref()
            .is_some_and(|kinds| !kinds.iter().any(|requested| requested == kind))
        {
            continue;
        }
        let ids = query.ids_by_kind.get(kind).map(Vec::as_slice).unwrap_or_default();
        let filter = Filter {
            context: &context,
            actor,
            search,
            limit: query.limit,
            ids,
        };
        let items = match kind {
            "ai_models" => ai_models(&filter).await?,
            "notification_channels" => notification_channels(&filter).await?,
            "mailbox_watchers" => match query.flow {
                Some(flow) => mailbox_watchers(flow, &filter).await?,
                None => Vec::new(),
            },
            "data_tables" => data_tables(&filter).await?,
            "media_assets" => media_assets(&filter).await?,
            "variables" => variables(&filter).await?,
            "snippets" => snippets(&filter).await?,
            _ => workspace_proxies(&filter).await?,
        };
        resources.insert(kind, items);
    }

    Ok(resources)
}

struct Filter<'a> {
    context: &'a AuthorizationContext,
    actor: &'a User,
    search: Option<&'a str>,
    limit: Option<u64>,
    ids: &'a [String],
}

impl Filter<'_> {
    fn search_in(&self, columns: &[&str]) -> laravel::Result<Option<Condition>> {
        let Some(search) = self.search else {
            return Ok(None);
        };
        let pattern = format!("%{search}%");
        let conditions = columns
            .iter()
            .map(|column| like(col(*column), &pattern))
            .collect::<laravel::Result<Vec<_>>>()?;

        Ok(Some(db::any(conditions)))
    }
}

async fn ai_models(filter: &Filter<'_>) -> laravel::Result<Vec<Value>> {
    if !feature_flags::enabled("ai_enabled").await? {
        return Ok(Vec::new());
    }

    let integrations = db::table("integrations")
        .select(["integrations.id"])
        .filter(col("integrations.category").eq(IntegrationCategoryEnum::Ai.value()))
        .filter(col("integrations.is_active").eq(true))
        .filter(col("integrations.stale").eq(false))
        .filter(shared_use(filter.context, &SharedColumns::of("integrations")));
    let mut query = AiModel::query()
        .filter(AiModel::is_active.eq(true))
        .filter(AiModel::stale.eq(false))
        .filter(col("ai_models.ai_integration_id").is_in(integrations))
        .filter(shared_use(filter.context, &SharedColumns::of("ai_models")))
        .filter(filter.search_in(&[
            "ai_models.name",
            "ai_models.ai_model_id",
            "ai_models.group",
            "ai_models.id",
        ])?)
        .order_by("name");
    if !filter.ids.is_empty() {
        query = query.filter(AiModel::id.is_in(filter.ids));
    }
    if let Some(limit) = filter.limit {
        query = query.limit(limit);
    }

    let mut items = Vec::new();
    for model in query.get().await? {
        if !scoped::can_use(filter.actor, &model).await? {
            continue;
        }
        let capabilities: Map<String, Value> = model
            .capabilities
            .as_object()
            .map(|capabilities| {
                capabilities
                    .iter()
                    .filter(|(_, value)| value.is_boolean())
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect()
            })
            .unwrap_or_default();
        items.push(json!({
            "id": model.id,
            "name": model.name,
            "group": model.group,
            "model": model.ai_model_id,
            "capabilities": capabilities,
        }));
    }

    Ok(items)
}

async fn notification_channels(filter: &Filter<'_>) -> laravel::Result<Vec<Value>> {
    if !feature_flags::enabled("messenger_enabled").await? {
        return Ok(Vec::new());
    }

    let integrations = db::table("integrations")
        .select(["integrations.id"])
        .filter(col("integrations.category").eq(IntegrationCategoryEnum::Messenger.value()))
        .filter(col("integrations.is_active").eq(true))
        .filter(col("integrations.stale").eq(false))
        .filter(shared_use(filter.context, &SharedColumns::of("integrations")));
    let mut query = NotificationChannel::query()
        .filter(NotificationChannel::is_active.eq(true))
        .filter(NotificationChannel::stale.eq(false))
        .filter(col("notification_channels.messenger_integration_id").is_in(integrations))
        .filter(shared_use(filter.context, &SharedColumns::of("notification_channels")))
        .filter(filter.search_in(&[
            "notification_channels.name",
            "notification_channels.provider",
            "notification_channels.group",
            "notification_channels.id",
        ])?)
        .order_by("name");
    if !filter.ids.is_empty() {
        query = query.filter(NotificationChannel::id.is_in(filter.ids));
    }
    if let Some(limit) = filter.limit {
        query = query.limit(limit);
    }

    let mut items = Vec::new();
    for channel in query.get().await? {
        if scoped::can_use(filter.actor, &channel).await? {
            items.push(json!({
                "id": channel.id,
                "name": channel.name,
                "group": channel.group,
                "provider": channel.provider,
            }));
        }
    }

    Ok(items)
}

async fn mailbox_watchers(flow: &Flow, filter: &Filter<'_>) -> laravel::Result<Vec<Value>> {
    if !feature_flags::enabled("mailbox_enabled").await? {
        return Ok(Vec::new());
    }

    let usable_mailboxes = db::table("mailboxes")
        .select(["mailboxes.id"])
        .filter(col("mailboxes.is_active").eq(true))
        .filter(col("mailboxes.stale").eq(false))
        .filter(
            col("mailboxes.domain_id").is_in(
                db::table("mailbox_domains")
                    .select(["mailbox_domains.id"])
                    .filter(col("mailbox_domains.stale").eq(false)),
            ),
        )
        .filter(shared_use(filter.context, &SharedColumns::of("mailboxes")));
    let mut query = MailboxWatcher::query()
        .join("flows", col("flows.id").eq(col("mailbox_watchers.flow_id")))
        .filter(col("mailbox_watchers.flow_id").eq(flow.id.as_str()))
        .filter(col("mailbox_watchers.is_active").eq(true))
        .filter(col("mailbox_watchers.stale").eq(false))
        .filter(col("mailbox_watchers.mailbox_id").is_in(usable_mailboxes))
        .filter(shared_use(
            filter.context,
            &SharedColumns::of("mailbox_watchers")
                .workspace("flows.workspace_id")
                .owner("mailbox_watchers.user_id")
                .scope("mailbox_watchers.scope")
                .team("mailbox_watchers.team_id"),
        ))
        .filter(filter.search_in(&["mailbox_watchers.name", "mailbox_watchers.group", "mailbox_watchers.id"])?)
        .order_by("mailbox_watchers.name");
    if !filter.ids.is_empty() {
        query = query.filter(col("mailbox_watchers.id").is_in(filter.ids));
    }
    if let Some(limit) = filter.limit {
        query = query.limit(limit);
    }

    let mut items = Vec::new();
    for watcher in query.get().await? {
        if scoped::can_use(filter.actor, &watcher).await? {
            items.push(json!({
                "id": watcher.id,
                "name": watcher.name,
                "group": watcher.group,
            }));
        }
    }

    Ok(items)
}

async fn data_tables(filter: &Filter<'_>) -> laravel::Result<Vec<Value>> {
    let mut query = DataTable::query()
        .filter(shared_view(
            filter.context,
            &SharedColumns::of("data_tables").scope("visibility"),
        ))
        .filter(filter.search_in(&[
            "data_tables.name",
            "data_tables.description",
            "data_tables.group",
            "data_tables.id",
        ])?)
        .order_by("name");
    if !filter.ids.is_empty() {
        query = query.filter(DataTable::id.is_in(filter.ids));
    }
    if let Some(limit) = filter.limit {
        query = query.limit(limit);
    }
    let tables = query.get().await?;

    let table_ids: Vec<String> = tables.iter().map(|table| table.id.clone()).collect();
    let mut columns_by_table: HashMap<String, Vec<Value>> = HashMap::new();
    if !table_ids.is_empty() {
        for column in DataTableColumn::query()
            .filter(DataTableColumn::data_table_id.is_in(&table_ids))
            .order_by("position")
            .get()
            .await?
        {
            columns_by_table
                .entry(column.data_table_id.clone())
                .or_default()
                .push(json!({
                    "id": column.id,
                    "name": column.name,
                    "type": column.kind.value(),
                }));
        }
    }

    let mut items = Vec::new();
    for table in tables {
        if !scoped::allows(filter.actor, Ability::View, &table).await? {
            continue;
        }
        let can_update = scoped::allows(filter.actor, Ability::Update, &table).await?;
        let can_delete = scoped::allows(filter.actor, Ability::Delete, &table).await?;
        items.push(json!({
            "id": table.id,
            "name": table.name,
            "description": table.description,
            "group": table.group,
            "schema": columns_by_table.remove(&table.id).unwrap_or_default(),
            "capabilities": {
                "read_rows": true,
                "write_rows": can_update,
                "alter_schema": can_update,
                "delete_table": can_delete,
            },
        }));
    }

    Ok(items)
}

async fn media_assets(filter: &Filter<'_>) -> laravel::Result<Vec<Value>> {
    let mut query = MediaAsset::query()
        .filter(shared_use(
            filter.context,
            &SharedColumns::of("media_assets").scope("visibility"),
        ))
        .filter(filter.search_in(&["media_assets.name", "media_assets.original_filename", "media_assets.id"])?)
        .order_by("name");
    if !filter.ids.is_empty() {
        query = query.filter(MediaAsset::id.is_in(filter.ids));
    }
    if let Some(limit) = filter.limit {
        query = query.limit(limit);
    }
    let assets = query.get().await?;

    let upload_ids: Vec<i64> = assets.iter().map(|asset| asset.stored_upload_id).collect();
    let uploads: HashMap<i64, StoredUpload> = if upload_ids.is_empty() {
        HashMap::new()
    } else {
        StoredUpload::query()
            .filter(StoredUpload::id.is_in(&upload_ids))
            .get()
            .await?
            .into_iter()
            .map(|upload| (upload.id, upload))
            .collect()
    };

    let mut items = Vec::new();
    for asset in assets {
        if !scoped::can_use(filter.actor, &asset).await? {
            continue;
        }
        let upload = uploads.get(&asset.stored_upload_id);
        items.push(json!({
            "id": asset.id,
            "name": asset.name,
            "original_filename": asset.original_filename,
            "mime_type": upload.and_then(|upload| upload.mime_type.clone()),
            "size_bytes": upload.map(|upload| upload.size_bytes),
            "visibility": asset.visibility,
        }));
    }

    Ok(items)
}

async fn variables(filter: &Filter<'_>) -> laravel::Result<Vec<Value>> {
    if !feature_flags::enabled("variables_enabled").await? {
        return Ok(Vec::new());
    }

    let mut query = UserVariable::query()
        .filter(UserVariable::stale.eq(false))
        .filter(shared_use(filter.context, &SharedColumns::of("user_variables")))
        .filter(filter.search_in(&["user_variables.key", "user_variables.group", "user_variables.id"])?)
        .order_by("key");
    if !filter.ids.is_empty() {
        query = query.filter(UserVariable::id.is_in(filter.ids));
    }
    if let Some(limit) = filter.limit {
        query = query.limit(limit);
    }

    let mut items = Vec::new();
    for variable in query.get().await? {
        if scoped::can_use(filter.actor, &variable).await? {
            items.push(json!({
                "id": variable.id,
                "key": variable.key,
                "group": variable.group,
                "type": variable.kind,
                "is_totp": is_totp(&variable),
            }));
        }
    }

    Ok(items)
}

pub fn is_totp(variable: &UserVariable) -> bool {
    variable.kind == "otp" || (variable.kind == "vault" && variable.vault_field_type.as_deref() == Some("OTP"))
}

async fn snippets(filter: &Filter<'_>) -> laravel::Result<Vec<Value>> {
    if !feature_flags::enabled("snippets_enabled").await? {
        return Ok(Vec::new());
    }

    let mut query = Snippet::query()
        .filter(Snippet::is_active.eq(true))
        .filter(Snippet::stale.eq(false))
        .filter(Snippet::published_version_id.is_not_null())
        .filter(shared_use(filter.context, &SharedColumns::of("snippets")))
        .filter(filter.search_in(&[
            "snippets.label",
            "snippets.description",
            "snippets.group",
            "snippets.id",
        ])?)
        .order_by("label");
    if !filter.ids.is_empty() {
        query = query.filter(Snippet::id.is_in(filter.ids));
    }
    if let Some(limit) = filter.limit {
        query = query.limit(limit);
    }
    let snippets = query.get().await?;

    let version_ids: Vec<i64> = snippets
        .iter()
        .filter_map(|snippet| snippet.published_version_id)
        .collect();
    let versions: HashMap<i64, SnippetVersion> = if version_ids.is_empty() {
        HashMap::new()
    } else {
        SnippetVersion::query()
            .filter(SnippetVersion::id.is_in(&version_ids))
            .get()
            .await?
            .into_iter()
            .map(|version| (version.id, version))
            .collect()
    };

    let mut items = Vec::new();
    for snippet in snippets {
        if !scoped::can_use(filter.actor, &snippet).await? {
            continue;
        }
        let Some(version) = snippet.published_version_id.and_then(|id| versions.get(&id)) else {
            continue;
        };
        items.push(json!({
            "id": snippet.id,
            "label": snippet.label,
            "description": snippet.description,
            "group": snippet.group,
            "args": version.args.clone().unwrap_or_default(),
            "type": version.snippet_type,
            "version": version.version,
        }));
    }

    Ok(items)
}

async fn workspace_proxies(filter: &Filter<'_>) -> laravel::Result<Vec<Value>> {
    let mut query = WorkspaceProxy::query()
        .filter(shared_use(
            filter.context,
            &SharedColumns::of("workspace_proxies")
                .scope("visibility")
                .always_visible("managed_by_env"),
        ))
        .filter(filter.search_in(&[
            "workspace_proxies.label",
            "workspace_proxies.group",
            "workspace_proxies.country_code",
            "workspace_proxies.id",
        ])?)
        .order_by("label");
    if !filter.ids.is_empty() {
        let ids: Vec<i64> = filter.ids.iter().filter_map(|id| id.parse().ok()).collect();
        query = query.filter(WorkspaceProxy::id.is_in(&ids));
    }
    if let Some(limit) = filter.limit {
        query = query.limit(limit);
    }

    Ok(query
        .get()
        .await?
        .into_iter()
        .map(|proxy| {
            json!({
                "id": proxy.id,
                "label": proxy.label,
                "group": proxy.group,
                "country_code": proxy.country_code,
                "visibility": proxy.visibility,
                "managed_by_env": proxy.managed_by_env,
            })
        })
        .collect())
}
