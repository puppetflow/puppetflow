use std::sync::Arc;

use laravel::db::{self, col};
use serde_json::{Map, Value, json};

use crate::models::{Flow, MailboxWatcher, NotificationChannel, Snippet, SnippetVersion, User};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use};
use crate::proprietary::services::feature_flags;

/// The notification channels the runtime may send to, as JSON. Their tokens are added to
/// `secret_values` so they're redacted from the run.
pub async fn channels(
    flow: &Flow,
    user_id: Option<&str>,
    secret_values: &mut Vec<String>,
    all_access: bool,
) -> laravel::Result<String> {
    if !all_access && !feature_flags::enabled("messenger_enabled").await? {
        return Ok("[]".to_owned());
    }
    let context = if all_access {
        None
    } else {
        runtime_context(flow, user_id).await?
    };
    if !all_access && context.is_none() {
        return Ok("[]".to_owned());
    }

    let mut query = NotificationChannel::query()
        .filter(NotificationChannel::is_active.eq(true))
        .filter(NotificationChannel::stale.eq(false));
    query = match &context {
        Some(context) => query.filter(shared_use(context, &SharedColumns::of("notification_channels"))),
        None => query.filter(NotificationChannel::workspace_id.eq(&flow.workspace_id)),
    };
    let actor = context.as_ref().map(|context| &context.user);

    let mut channels = Vec::new();
    for channel in query
        .order_by(db::raw!("CASE WHEN scope = 'user' THEN 0 ELSE 1 END"))
        .get()
        .await?
    {
        let token = if all_access {
            channel.token().await
        } else if let Some(actor) = actor {
            channel.runtime_token(actor, &flow.workspace_id).await
        } else {
            continue;
        };
        let (Ok(token), Ok(chat_id)) = (token, channel.chat_id()) else {
            continue;
        };
        if let Some(token) = token.as_deref().filter(|token| !token.is_empty()) {
            secret_values.push(token.to_owned());
        }
        channels.push(json!({
            "id": channel.id,
            "name": channel.name,
            "provider": channel.provider,
            "token": token,
            "chat_id": chat_id,
        }));
    }
    *secret_values = crate::services::runs::secrets::unique(std::mem::take(secret_values));

    Ok(serde_json::to_string_pretty(&channels)?)
}

/// The mailbox watchers of the flow the runtime may wait on, as a JSON object keyed by watcher id.
pub async fn watchers(flow: &Flow, user_id: Option<&str>, all_access: bool) -> laravel::Result<String> {
    if !all_access && !feature_flags::enabled("mailbox_enabled").await? {
        return Ok("[]".to_owned());
    }
    let context = if all_access {
        None
    } else {
        runtime_context(flow, user_id).await?
    };
    if !all_access && context.is_none() {
        return Ok("[]".to_owned());
    }

    let teams = db::table("workspace_teams")
        .select(["workspace_teams.id"])
        .filter(col("workspace_teams.workspace_id").eq(flow.workspace_id.as_str()));
    let domains = db::table("mailbox_domains")
        .select(["mailbox_domains.id"])
        .filter(col("mailbox_domains.stale").eq(false));
    let mut mailboxes = db::table("mailboxes")
        .select(["mailboxes.id"])
        .filter(col("mailboxes.stale").eq(false))
        .filter(col("mailboxes.domain_id").is_in(domains));
    if let Some(context) = &context {
        mailboxes = mailboxes.filter(shared_use(context, &SharedColumns::of("mailboxes")));
    }

    let mut query = MailboxWatcher::query()
        .filter(col("mailbox_watchers.flow_id").eq(flow.id.as_str()))
        .filter(col("mailbox_watchers.is_active").eq(true))
        .filter(col("mailbox_watchers.stale").eq(false))
        .filter(col("mailbox_watchers.scope").ne("team") | col("mailbox_watchers.team_id").is_in(teams))
        .filter(col("mailbox_watchers.mailbox_id").is_in(mailboxes));
    if let Some(context) = &context {
        let usable = shared_use(
            context,
            &SharedColumns::of("mailbox_watchers")
                .workspace("flows.workspace_id")
                .owner("mailbox_watchers.user_id")
                .scope("mailbox_watchers.scope")
                .team("mailbox_watchers.team_id"),
        );
        query = query.filter(db::exists(
            db::table("flows")
                .filter(col("flows.id").eq(col("mailbox_watchers.flow_id")))
                .filter(usable),
        ));
    }

    let watchers = query.get().await?;
    if watchers.is_empty() {
        return Ok("[]".to_owned());
    }
    let watchers: Map<String, Value> = watchers
        .into_iter()
        .map(|watcher| (watcher.id, json!({ "name": watcher.name, "timeout": watcher.timeout })))
        .collect();

    Ok(serde_json::to_string_pretty(&watchers)?)
}

/// The published snippets the runtime may call, as JavaScript function declarations.
pub async fn snippets(flow: &Flow, user_id: Option<&str>, all_access: bool) -> laravel::Result<String> {
    if !all_access && !feature_flags::enabled("snippets_enabled").await? {
        return Ok(String::new());
    }
    let context = if all_access {
        None
    } else {
        runtime_context(flow, user_id).await?
    };
    if !all_access && context.is_none() {
        return Ok(String::new());
    }

    let mut query = Snippet::query()
        .filter(Snippet::is_active.eq(true))
        .filter(Snippet::stale.eq(false))
        .filter(Snippet::published_version_id.is_not_null());
    query = match &context {
        Some(context) => query.filter(shared_use(context, &SharedColumns::of("snippets"))),
        None => query.filter(Snippet::workspace_id.eq(&flow.workspace_id)),
    };

    let mut lines = Vec::new();
    for snippet in query.get().await? {
        let Some(version_id) = snippet.published_version_id else {
            continue;
        };
        let Some(version) = SnippetVersion::find(version_id).await? else {
            continue;
        };
        let reference: String = snippet
            .id
            .chars()
            .filter(|character| character.is_ascii_alphanumeric() || *character == '_')
            .collect();
        let params = version.args.unwrap_or_default();
        let body = version.code.unwrap_or_default();
        lines.push(format!(
            "const $${reference} = async function({params}) {{\n{body}\n}};"
        ));
    }

    Ok(lines.join("\n\n"))
}

async fn runtime_context(flow: &Flow, user_id: Option<&str>) -> laravel::Result<Option<Arc<AuthorizationContext>>> {
    let Some(user_id) = user_id else {
        return Ok(None);
    };
    let Some(user) = User::find(user_id).await? else {
        return Ok(None);
    };

    Ok(Some(
        AuthorizationContext::for_workspace(&user, &flow.workspace_id).await?,
    ))
}
