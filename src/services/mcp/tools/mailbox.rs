use laravel::auth::Authorizable;
use laravel::db;
use serde_json::{Map, Value, json};

use super::workspace::input::{self, Rule, check};
use super::workspace::resource::{group_filter, is_true, iso8601, object, trimmed, trimmed_or_null};
use super::{McpToolCall, McpToolContext, McpToolOutput, McpTools, arguments, invalid};
use crate::models::{Mailbox, MailboxEmail, MailboxWatcher, MailboxWatcherRule};
use crate::policies::Ability;
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_view};
use crate::proprietary::policies::{MailboxPolicy, MailboxWatcherPolicy};
use crate::proprietary::services::feature_flags;

/// Registers the mailbox tools.
pub async fn register(tools: &mut McpTools) -> laravel::Result<()> {
    let mailbox_id = json!({ "type": "string", "description": "Mailbox ID returned by search_mailboxes." });

    tools.add(
        "search_mailboxes",
        "Search visible mailboxes and return their address, group, domain, usage counts, scope, and capabilities.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "query": { "type": "string", "description": "Search address, slug, description, group, domain, or ID." },
                "group": { "type": ["string", "null"], "description": "Exact group. Null selects ungrouped mailboxes." },
                "scope": { "type": "string", "enum": ["user", "workspace", "team"] },
                "active_only": { "type": "boolean", "default": false },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 },
            },
        }),
        search,
    );
    tools.add(
        "get_mailbox",
        "Get safe mailbox metadata and its configured flow watchers and matching rules.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["mailbox_id"],
            "properties": { "mailbox_id": mailbox_id },
        }),
        get,
    );
    tools.add(
        "update_mailbox",
        "Update mailbox description or group without changing its address, domain, scope, or watcher configuration.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["mailbox_id"],
            "anyOf": [
                { "required": ["description"] },
                { "required": ["group"] },
            ],
            "properties": {
                "mailbox_id": mailbox_id,
                "description": { "type": ["string", "null"], "maxLength": 255 },
                "group": { "type": ["string", "null"], "maxLength": 100 },
            },
        }),
        update,
    );

    Ok(())
}

/// The number of emails a mailbox received, and how many are unread.
#[derive(Clone, Copy, Default)]
struct Counts {
    emails: u64,
    unread: u64,
}

async fn search(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    ensure_enabled().await?;
    let McpToolCall { arguments, context, .. } = call;
    check(&arguments, "query", &[Rule::Sometimes, Rule::String, Rule::Max(255)]).await?;
    check(
        &arguments,
        "group",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(100)],
    )
    .await?;
    check(
        &arguments,
        "scope",
        &[Rule::Sometimes, Rule::String, Rule::In(&["user", "workspace", "team"])],
    )
    .await?;
    check(&arguments, "active_only", &[Rule::Sometimes, Rule::Boolean]).await?;
    check(
        &arguments,
        "limit",
        &[Rule::Sometimes, Rule::Integer, Rule::Min(1), Rule::Max(100)],
    )
    .await?;

    let authorization = AuthorizationContext::for_workspace(&context.user, &context.workspace.id).await?;
    let mut query = Mailbox::query()
        .filter(Mailbox::stale.eq(false))
        .with(Mailbox::domain)
        .with(Mailbox::user)
        .with(Mailbox::team)
        .filter(shared_view(&authorization, &SharedColumns::of("mailboxes")))
        .filter(group_filter(&arguments, "mailboxes.group"));
    let search = trimmed(&arguments, "query");
    if !search.is_empty() {
        let pattern = format!("%{search}%");
        query = query.filter(db::raw!(
            "(mailboxes.id like {pattern} or mailboxes.address like {pattern} or mailboxes.slug like {pattern} or mailboxes.description like {pattern} or mailboxes.\"group\" like {pattern} or exists (select * from mailbox_domains where mailboxes.domain_id = mailbox_domains.id and mailbox_domains.name like {pattern}))"
        ));
    }
    if let Some(scope) = arguments.get("scope").and_then(Value::as_str) {
        query = query.filter(Mailbox::scope.eq(scope));
    }
    if is_true(&arguments, "active_only") {
        query = query.filter(Mailbox::is_active.eq(true));
    }

    let mut mailboxes = Vec::new();
    for mailbox in query
        .order_by(Mailbox::group.asc())
        .order_by(Mailbox::address.asc())
        .limit(input::int(&arguments, "limit", 20).max(0) as u64)
        .get()
        .await?
    {
        if context.user.can(MailboxPolicy::view, &mailbox).await? {
            let counts = counts(&mailbox.id).await?;
            mailboxes.push(Value::Object(serialize(&mailbox, counts, &context).await?));
        }
    }

    Ok(object(json!({ "mailboxes": mailboxes })))
}

async fn get(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    ensure_enabled().await?;
    let McpToolCall { arguments, context, .. } = call;
    let identifier = arguments::string(&arguments, "mailbox_id", "");
    let mailbox = mailbox(&identifier, &context, Ability::View).await?;

    let mut watchers = Vec::new();
    for watcher in MailboxWatcher::query()
        .filter(MailboxWatcher::mailbox_id.eq(&mailbox.id))
        .filter(MailboxWatcher::stale.eq(false))
        .with(MailboxWatcher::flow)
        .order_by(MailboxWatcher::name.asc())
        .get()
        .await?
    {
        if !context.user.can(MailboxWatcherPolicy::view, &watcher).await? {
            continue;
        }
        let rules: Vec<Value> = MailboxWatcherRule::query()
            .filter(MailboxWatcherRule::mailbox_watcher_id.eq(&watcher.id))
            .order_by(MailboxWatcherRule::id.asc())
            .get()
            .await?
            .iter()
            .map(|rule| {
                json!({
                    "group": rule.rule_group,
                    "field": rule.field.value(),
                    "operator": rule.operator.value(),
                    "value": rule.value,
                })
            })
            .collect();
        watchers.push(json!({
            "id": watcher.id,
            "name": watcher.name,
            "group": watcher.group,
            "flow_id": watcher.flow_id,
            "flow_name": watcher.flow.try_loaded().map(|flow| &flow.name),
            "is_active": watcher.is_active,
            "extract_enabled": watcher.extract_enabled,
            "extract_mode": watcher.extract_mode,
            "extract_expression": watcher.extract_expression,
            "timeout": watcher.timeout,
            "scope": watcher.scope,
            "team_id": watcher.team_id,
            "rules": rules,
        }));
    }

    let counts = counts(&mailbox.id).await?;
    let mut serialized = serialize(&mailbox, counts, &context).await?;
    serialized.insert("watchers".to_owned(), Value::Array(watchers));

    Ok(object(json!({ "mailbox": serialized })))
}

async fn update(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    ensure_enabled().await?;
    let McpToolCall { arguments, context, .. } = call;
    check(&arguments, "mailbox_id", &[Rule::Required, Rule::String]).await?;
    check(
        &arguments,
        "description",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(255)],
    )
    .await?;
    check(
        &arguments,
        "group",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(100)],
    )
    .await?;

    let identifier = arguments::string(&arguments, "mailbox_id", "");
    let mut mailbox = mailbox(&identifier, &context, Ability::Update).await?;
    let (description, group) = (arguments.get("description"), arguments.get("group"));
    if description.is_none() && group.is_none() {
        return Err(invalid("mailbox", "Provide at least one mailbox change."));
    }

    let mut changes = mailbox.update();
    if let Some(description) = description {
        changes = changes.description(trimmed_or_null(description));
    }
    if let Some(group) = group {
        changes = changes.group(trimmed_or_null(group));
    }
    changes.await?;
    let mailbox = Mailbox::query()
        .filter(Mailbox::id.eq(&mailbox.id))
        .with(Mailbox::domain)
        .with(Mailbox::user)
        .with(Mailbox::team)
        .first()
        .await?
        .unwrap_or(mailbox);

    // A refreshed mailbox no longer carries its email counts.
    let serialized = serialize(&mailbox, Counts::default(), &context).await?;

    Ok(object(json!({ "mailbox": serialized })))
}

/// The mailbox of the workspace when the user holds `ability` on it.
async fn mailbox(identifier: &str, context: &McpToolContext, ability: Ability) -> laravel::Result<Mailbox> {
    let mailbox = Mailbox::query()
        .filter(Mailbox::workspace_id.eq(&context.workspace.id))
        .filter(Mailbox::stale.eq(false))
        .filter(Mailbox::id.eq(identifier))
        .with(Mailbox::domain)
        .with(Mailbox::user)
        .with(Mailbox::team)
        .first()
        .await?;
    let allowed = match &mailbox {
        Some(mailbox) if ability == Ability::Update => context.user.can(MailboxPolicy::update, mailbox).await?,
        Some(mailbox) => context.user.can(MailboxPolicy::view, mailbox).await?,
        None => false,
    };
    match mailbox {
        Some(mailbox) if allowed => Ok(mailbox),
        _ => Err(invalid("mailbox_id", "Mailbox not found or not accessible.")),
    }
}

async fn counts(mailbox_id: &str) -> laravel::Result<Counts> {
    let emails = MailboxEmail::query().filter(MailboxEmail::mailbox_id.eq(mailbox_id));

    Ok(Counts {
        emails: emails.clone().count().await?,
        unread: emails.filter(MailboxEmail::is_read.eq(false)).count().await?,
    })
}

async fn serialize(mailbox: &Mailbox, counts: Counts, context: &McpToolContext) -> laravel::Result<Map<String, Value>> {
    let user = &context.user;
    let domain_name = mailbox
        .domain
        .try_loaded()
        .map(|domain| domain.name.clone())
        .ok_or_else(|| laravel::Error::msg(format!("Mailbox {} has no domain.", mailbox.id)))?;

    Ok(object(json!({
        "id": mailbox.id,
        "address": mailbox.address,
        "slug": mailbox.slug,
        "description": mailbox.description,
        "group": mailbox.group,
        "domain_id": mailbox.domain_id,
        "domain_name": domain_name,
        "is_active": mailbox.is_active,
        "emails_count": counts.emails,
        "unread_count": counts.unread,
        "scope": mailbox.scope,
        "owner_id": mailbox.user_id,
        "owner_name": mailbox.user.try_loaded().and_then(Option::as_ref).map(|owner| &owner.name),
        "team_id": mailbox.team_id,
        "team_name": mailbox.team.try_loaded().and_then(Option::as_ref).map(|team| &team.name),
        "created_at": iso8601(mailbox.created_at.as_ref()),
        "updated_at": iso8601(mailbox.updated_at.as_ref()),
        "capabilities": {
            "view": user.can(MailboxPolicy::view, mailbox).await?,
            "update_metadata": user.can(MailboxPolicy::update, mailbox).await?,
        },
    })))
}

async fn ensure_enabled() -> laravel::Result<()> {
    if !feature_flags::enabled("mailbox_enabled").await? {
        return Err(invalid("mailboxes", "Mailboxes are disabled for this workspace."));
    }

    Ok(())
}
