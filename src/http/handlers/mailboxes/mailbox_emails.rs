use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::http::CurrentContext;
use crate::http::handlers::ai_models::summary;
use crate::models::{Mailbox, MailboxEmail, User, Workspace};
use crate::proprietary::policies::MailboxPolicy;
use crate::proprietary::services::feature_flags;

#[laravel::query]
pub struct EmailFilters {
    search: Option<String>,
    per_page: Option<i64>,
}

pub async fn index(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mailbox: Mailbox,
    Query(filters): Query<EmailFilters>,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;
    feature_flags::abort_if_stale(mailbox.stale)?;
    authorize_mailbox(&user, &workspace, &mailbox, false).await?;

    let per_page = filters.per_page.unwrap_or(30).clamp(1, 100);
    let mut query = MailboxEmail::query()
        .filter(MailboxEmail::mailbox_id.eq(&mailbox.id))
        .order_by(MailboxEmail::received_at.desc());
    if let Some(search) = filters.search.as_deref().filter(|search| !search.is_empty()) {
        let pattern = format!("%{search}%");
        query = query.filter(db::raw!(
            "(LOWER(from_address) LIKE LOWER({pattern}) or LOWER(subject) LIKE LOWER({pattern}) or LOWER(to_address) LIKE LOWER({pattern}))"
        ));
    }

    let emails = query
        .paginate(u64::try_from(per_page).unwrap_or(30))
        .await?
        .map(|email| {
            json!({
                "id": email.id,
                "mailbox_id": email.mailbox_id,
                "from_address": email.from_address,
                "sender_authentication": email.sender_authentication,
                "to_address": email.to_address,
                "subject": email.decoded_subject(),
                "date": summary::date(email.date.as_ref()),
                "raw_size": email.raw_size,
                "received_at": summary::date(Some(&email.received_at)),
                "is_read": email.is_read,
                "delivery_status": email.delivery_status,
            })
        });

    Ok(Json(serde_json::to_value(emails)?))
}

pub async fn show(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;
    let (email, mailbox) = bound_email(&request).await?;
    feature_flags::abort_if_stale(mailbox.stale)?;
    authorize_mailbox(&user, &workspace, &mailbox, false).await?;

    let mut map = summary::attributes(
        &email,
        &["mailbox"],
        &[
            ("date", email.date.as_ref()),
            ("received_at", Some(&email.received_at)),
            ("created_at", email.created_at.as_ref()),
            ("updated_at", email.updated_at.as_ref()),
            ("delivery_attempted_at", email.delivery_attempted_at.as_ref()),
            ("delivered_at", email.delivered_at.as_ref()),
            ("delivery_deadline_at", email.delivery_deadline_at.as_ref()),
            ("payload_scrubbed_at", email.payload_scrubbed_at.as_ref()),
        ],
    );
    map.insert("subject".to_owned(), json!(email.decoded_subject()));
    map.insert("mailbox".to_owned(), Value::Object(mailbox_json(&mailbox)));

    Ok(Json(Value::Object(map)))
}

pub async fn mark_read(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Json<Value>> {
    set_read(&user, &workspace, &request, true).await
}

pub async fn mark_unread(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Json<Value>> {
    set_read(&user, &workspace, &request, false).await
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let (email, mailbox) = bound_email(&request).await?;
    authorize_mailbox(&user, &workspace, &mailbox, true).await?;

    email.delete().await?;

    Ok(Json(json!({ "success": true })))
}

async fn set_read(
    user: &User,
    workspace: &Workspace,
    request: &Request,
    is_read: bool,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;
    let (mut email, mailbox) = bound_email(request).await?;
    feature_flags::abort_if_stale(mailbox.stale)?;
    authorize_mailbox(user, workspace, &mailbox, false).await?;

    email.update().is_read(is_read).await?;

    Ok(Json(json!({ "success": true })))
}

async fn bound_email(request: &Request) -> laravel::Result<(MailboxEmail, Mailbox)> {
    let email = request.model::<MailboxEmail>("email").await?;
    let mailbox = Mailbox::find(&email.mailbox_id).await?.or_abort(404)?;

    Ok((email, mailbox))
}

async fn authorize_mailbox(user: &User, workspace: &Workspace, mailbox: &Mailbox, update: bool) -> laravel::Result<()> {
    laravel::abort_unless(mailbox.workspace_id == workspace.id, 404)?;

    if update {
        user.authorize(MailboxPolicy::update, mailbox).await
    } else {
        user.authorize(MailboxPolicy::r#use, mailbox).await
    }
}

fn mailbox_json(mailbox: &Mailbox) -> serde_json::Map<String, Value> {
    summary::attributes(
        mailbox,
        &["user", "workspace", "team", "domain"],
        &[
            ("created_at", mailbox.created_at.as_ref()),
            ("updated_at", mailbox.updated_at.as_ref()),
        ],
    )
}
