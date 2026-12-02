use std::collections::HashMap;

use laravel::db::{self, col};
use laravel::mail;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::mail::WorkspaceInvitationMail;
use crate::models::{User, Workspace, WorkspaceInvitation, WorkspaceProxy};

/// Dates as `toIso8601String` renders them in the app's UTC timezone.
pub(crate) fn iso8601(value: &Timestamp) -> String {
    value.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}

/// The names of the users or teams with these IDs, keyed by ID.
pub(crate) async fn names(
    table: &str,
    ids: impl IntoIterator<Item = Option<String>>,
) -> laravel::Result<HashMap<String, String>> {
    let mut ids: Vec<String> = ids.into_iter().flatten().collect();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }

    let rows: Vec<(String, String)> = db::table(table)
        .filter(col("id").is_in(ids))
        .select(["id", "name"])
        .get::<(String, String)>()
        .await?;

    Ok(rows.into_iter().collect())
}

/// `{ id, name }` of the related record, or `null` when there is none.
pub(crate) fn summary(names: &HashMap<String, String>, id: Option<&str>) -> Value {
    id.and_then(|id| names.get_key_value(id))
        .map_or(Value::Null, |(id, name)| json!({ "id": id, "name": name }))
}

pub(crate) fn summary_id(names: &HashMap<String, String>, id: Option<&str>) -> Option<String> {
    id.filter(|id| names.contains_key(*id)).map(str::to_owned)
}

pub(crate) async fn serialize_proxies(proxies: &[WorkspaceProxy]) -> laravel::Result<Vec<Value>> {
    let owners = names("users", proxies.iter().map(|proxy| proxy.user_id.clone())).await?;
    let teams = names("workspace_teams", proxies.iter().map(|proxy| proxy.team_id.clone())).await?;

    Ok(proxies
        .iter()
        .map(|proxy| {
            json!({
                "id": proxy.id,
                "label": proxy.label,
                "scheme": proxy.scheme,
                "host": proxy.host,
                "port": proxy.port,
                "country_code": proxy.country_code,
                "has_authentication": proxy.username.is_some(),
                "is_readonly": proxy.managed_by_env,
                "visibility": proxy.visibility,
                "user_id": summary_id(&owners, proxy.user_id.as_deref()),
                "team_id": summary_id(&teams, proxy.team_id.as_deref()),
                "group": proxy.group,
                "owner": summary(&owners, proxy.user_id.as_deref()),
                "team": summary(&teams, proxy.team_id.as_deref()),
                "created_at": proxy.created_at.as_ref().map(iso8601),
                "updated_at": proxy.updated_at.as_ref().map(iso8601),
            })
        })
        .collect())
}

pub(crate) async fn send_invitation(invitation: &WorkspaceInvitation) -> laravel::Result<()> {
    let workspace = Workspace::query()
        .filter(Workspace::id.eq(&invitation.workspace_id))
        .first()
        .await?
        .or_abort(404)?;
    let inviter = User::query()
        .filter(User::id.eq(&invitation.invited_by))
        .first()
        .await?
        .or_abort(404)?;
    let message = WorkspaceInvitationMail::new(invitation, &workspace, &inviter).await?;
    mail::to(invitation.email.as_str()).send(message).await?;

    Ok(())
}

pub(crate) async fn serialize_proxy(proxy: &WorkspaceProxy) -> laravel::Result<Value> {
    Ok(serialize_proxies(std::slice::from_ref(proxy))
        .await?
        .pop()
        .unwrap_or(Value::Null))
}
