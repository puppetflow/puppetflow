use std::collections::{HashMap, HashSet};

use laravel::auth::{Auth, Authenticated};
use laravel::db;
use laravel::hash::Password;
use laravel::http::{StatusCode, UploadedFile};
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::Sometimes;
use serde_json::{Map, Value, json};

use crate::http::{CurrentContext, FlashMessage};
use crate::models::{ApiKey, Flow, FlowTrigger, User, WorkspaceProxy};
use crate::proprietary::models::{IdentityProvider, UserExternalIdentity, WorkspaceTeam};
use crate::proprietary::policies::WorkspacePolicy;
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::sso::provider;
use crate::services::auth::identity;
use crate::services::storage::uploads;
use crate::services::workspace::{managed_proxies, proxy_access, user_identity};
use crate::support::json::format as php_date;
use crate::support::storage_path;

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateProfile {
    #[validate(required, max_length(255))]
    name: String,
    #[transform(lowercase)]
    #[validate(required, email, max_length(255), unique(User::email, ignore = user))]
    email: String,
    #[validate(required, timezone)]
    timezone: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdatePreference {
    #[validate(required, one_of("explorer_view_mode"))]
    #[allow(dead_code)]
    key: String,
    #[validate(required, one_of("grid", "list"))]
    value: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateOnboarding {
    #[validate(
        required,
        one_of(
            "onboarding.disabled",
            "dashboard",
            "flows",
            "runs",
            "variables",
            "channels",
            "mailboxes",
            "snippets",
            "data-tables",
            "integrations",
            "ai-models",
            "workspace.settings",
            "workspace.members",
            "profile",
            "admin.users",
            "admin.workspaces",
            "admin.server",
            "api.docs",
        )
    )]
    key: String,
    #[validate(required, min_value(1), max_value(100))]
    version: i64,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdatePassword {
    #[validate(required, current_password)]
    #[allow(dead_code)]
    current_password: Password,
    #[validate(required, confirmed, password(min = 8))]
    password: Password,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateIcon {
    #[validate(one_of("emoji", "color", "upload"))]
    icon_type: Sometimes<String>,
    #[validate(max_length(100))]
    icon_value: Sometimes<Option<String>>,
    #[validate(max_length(7))]
    icon_color: Sometimes<Option<String>>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateAvatar {
    #[validate(required, mimes("jpg", "jpeg", "png", "gif", "webp"), max_kilobytes(2048))]
    avatar: UploadedFile,
}

pub async fn show(context: CurrentContext, current: Session) -> laravel::Result<Page> {
    let CurrentContext {
        user,
        workspace,
        authorization,
    } = context;
    let sso_enabled = feature_flags::enabled("sso_enabled").await?;
    managed_proxies::sync_for_workspace(&workspace).await?;

    let api_keys: Vec<Value> = ApiKey::query()
        .filter(ApiKey::user_id.eq(&user.id))
        .latest(ApiKey::created_at)
        .get()
        .await?
        .iter()
        .map(|key| {
            json!({
                "id": key.id,
                "name": key.name,
                "key_preview": key.key_preview,
                "last_used_at": key.last_used_at.as_ref().map(php_date),
                "created_at": key.created_at.as_ref().map(php_date),
            })
        })
        .collect();

    let teams: Vec<Value> = if feature_flags::teams_enabled().await? {
        WorkspaceTeam::query()
            .filter(WorkspaceTeam::workspace_id.eq(&workspace.id))
            .order_by(WorkspaceTeam::name.asc())
            .get()
            .await?
            .iter()
            .map(|team| json!({ "id": team.id, "name": team.name }))
            .collect()
    } else {
        Vec::new()
    };

    let workspace_proxies: Vec<Value> = WorkspaceProxy::query()
        .filter(proxy_access::usable(&authorization))
        .order_by(WorkspaceProxy::label.asc())
        .get()
        .await?
        .iter()
        .map(|proxy| {
            json!({
                "id": proxy.id,
                "label": proxy.label,
                "country_code": proxy.country_code,
                "group": proxy.group,
            })
        })
        .collect();

    Ok(inertia::render(
        "Profile/Profile",
        props! {
            apiKeys => api_keys,
            newApiKey => current.get::<String>("new_api_key"),
            triggers => triggers(&user, &workspace.id).await?,
            teams,
            canManageWorkspaceProxies => user.can(WorkspacePolicy::update, &workspace).await?,
            workspaceProxies => workspace_proxies,
            twoFactorEnabled => identity::has_two_factor_enabled(&user),
            sso => json!({
                "enabled": sso_enabled,
                "providers": {
                    "saml": sso_enabled && provider::provider(provider::SAML, true).await?.is_some(),
                    "ldap": sso_enabled && provider::provider(provider::LDAP, true).await?.is_some(),
                },
                "linked": if sso_enabled { linked_identities(&user).await? } else { json!([]) },
            }),
        },
    ))
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<UpdateProfile>,
) -> laravel::Result<Redirect> {
    db::transaction_with_attempts(3, async |_| {
        let mut user = if form.email != user.email {
            user_identity::change_email(&user, &form.email, Some(&user)).await?
        } else {
            user.clone()
        };

        update!(user {
            name: form.name.clone(),
            timezone: form.timezone.clone(),
        })
        .await?;

        Ok(())
    })
    .await?;

    Ok(Redirect::back().with_success("Profile updated."))
}

pub async fn update_preference(
    Authenticated(mut user): Authenticated<User>,
    Valid(form): Valid<UpdatePreference>,
) -> laravel::Result<Redirect> {
    update!(user {
        explorer_view_mode: form.value
    })
    .await?;

    Ok(Redirect::back())
}

pub async fn update_onboarding(
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<UpdateOnboarding>,
) -> laravel::Result<StatusCode> {
    db::transaction_with_attempts(3, async |_| {
        let user = User::query()
            .filter(User::id.eq(&user.id))
            .lock_for_update()
            .first()
            .await?
            .or_abort(404)?;

        let mut versions = match user.onboarding_versions.as_ref() {
            Some(Value::Object(versions)) => versions.clone(),
            _ => Map::new(),
        };
        let previous = versions.get(&form.key).map_or(0, onboarding_version);
        versions.insert(form.key.clone(), json!(previous.max(form.version)));

        let versions = Some(Value::Object(versions));
        if versions != *user.onboarding_versions {
            update!(User::query().filter(User::id.eq(&user.id)) {
                onboarding_versions: versions,
            })
            .await?;
        }

        Ok(())
    })
    .await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn reset_onboarding(Authenticated(user): Authenticated<User>) -> laravel::Result<StatusCode> {
    update!(User::query().filter(User::id.eq(&user.id)) {
        onboarding_versions: None::<Value>,
    })
    .await?;

    Ok(StatusCode::NO_CONTENT)
}

pub async fn update_password(auth: Auth<User>, Valid(form): Valid<UpdatePassword>) -> laravel::Result<Redirect> {
    auth.update_password(&form.password).await?;

    Ok(Redirect::back().with_success("Password changed."))
}

pub async fn update_icon(
    Authenticated(mut user): Authenticated<User>,
    Valid(form): Valid<UpdateIcon>,
) -> laravel::Result<Redirect> {
    if let Some(icon_type) = form.icon_type.present() {
        update!(user { icon_type }).await?;
    }
    if let Some(icon_value) = form.icon_value.present() {
        update!(user { icon_value }).await?;
    }
    if let Some(icon_color) = form.icon_color.present() {
        update!(user { icon_color }).await?;
    }

    Ok(Redirect::back().with_success("Profile icon updated."))
}

pub async fn update_avatar(
    Authenticated(mut user): Authenticated<User>,
    Valid(form): Valid<UpdateAvatar>,
) -> laravel::Result<Redirect> {
    let old_path = user.avatar_path.clone();
    let filename = uploads::store_raster_image(&form.avatar, &icon_upload_dir(&user)).await?;

    let saved = update!(user {
        avatar_path: Some(filename.clone()),
        icon_type: "upload",
        icon_value: None::<String>,
    })
    .await;
    if let Err(error) = saved {
        let persisted = User::query()
            .filter(User::id.eq(&user.id))
            .filter(User::avatar_path.eq(&filename))
            .exists()
            .await
            .unwrap_or_else(|verification| {
                tracing::error!("{verification}");
                true
            });
        if !persisted && let Err(cleanup) = uploads::delete(&filename).await {
            tracing::error!("{cleanup}");
        }

        return Err(error);
    }

    if let Some(old_path) = old_path.filter(|old_path| *old_path != filename)
        && let Err(error) = uploads::delete(&old_path).await
    {
        tracing::error!("{error}");
    }

    Ok(Redirect::back().with_success("Avatar updated."))
}

pub async fn destroy_avatar(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Redirect> {
    let old_path = user.avatar_path.clone();

    update!(user {
        avatar_path: None::<String>,
        icon_type: "color",
        icon_value: None::<String>,
        icon_color: None::<String>,
    })
    .await?;

    if let Some(old_path) = old_path
        && let Err(error) = uploads::delete(&old_path).await
    {
        tracing::error!("{error}");
    }

    Ok(Redirect::back().with_success("Avatar removed."))
}

pub fn icon_upload_dir(user: &User) -> String {
    format!("users/{}/user", storage_path::split(&user.id))
}

fn onboarding_version(value: &Value) -> i64 {
    match value {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|n| n as i64))
            .unwrap_or(0),
        Value::String(text) => text.trim().parse::<f64>().map_or(0, |n| n as i64),
        Value::Bool(true) => 1,
        _ => 0,
    }
}

/// The user's triggers on flows of the workspace, with their config and endpoint URL.
async fn triggers(user: &User, workspace_id: &str) -> laravel::Result<Vec<Value>> {
    let triggers = FlowTrigger::query()
        .filter(FlowTrigger::user_id.eq(&user.id))
        .filter(db::raw!(
            "EXISTS (SELECT 1 FROM flows WHERE flows.id = flow_triggers.flow_id AND flows.workspace_id = {workspace_id})"
        ))
        .latest(FlowTrigger::updated_at)
        .get()
        .await?;

    let flow_ids: HashSet<&str> = triggers.iter().map(|trigger| trigger.flow_id.as_str()).collect();
    let flows: HashMap<String, Flow> = if flow_ids.is_empty() {
        HashMap::new()
    } else {
        Flow::query()
            .filter(Flow::id.is_in(flow_ids.into_iter().collect::<Vec<_>>()))
            .get()
            .await?
            .into_iter()
            .map(|flow| (flow.id.clone(), flow))
            .collect()
    };

    Ok(triggers
        .iter()
        .map(|trigger| {
            let mut attributes = match serde_json::to_value(trigger) {
                Ok(Value::Object(attributes)) => attributes,
                _ => Map::new(),
            };
            for relation in ["flow", "user", "team"] {
                attributes.shift_remove(relation);
            }
            for (key, value) in [
                ("last_triggered_at", &trigger.last_triggered_at),
                ("created_at", &trigger.created_at),
                ("updated_at", &trigger.updated_at),
            ] {
                attributes.insert(key.to_owned(), json!(value.as_ref().map(php_date)));
            }
            crate::support::json::insert_after(&mut attributes, "input_template", "config", json!(trigger.config));
            attributes.insert(
                "endpoint_url".to_owned(),
                json!(laravel::url::to(&format!(
                    "/api/trigger/{}",
                    trigger.token.as_deref().unwrap_or_default()
                ))),
            );
            attributes.insert(
                "flow".to_owned(),
                flows.get(&trigger.flow_id).map_or(Value::Null, |flow| {
                    json!({
                        "id": flow.id,
                        "name": flow.name,
                        "proxy_mode": flow.proxy_mode,
                        "workspace_proxy_id": flow.workspace_proxy_id,
                        "icon_url": null,
                        "library_locked": false,
                    })
                }),
            );

            Value::Object(attributes)
        })
        .collect())
}

/// The user's linked SSO identities by provider type.
async fn linked_identities(user: &User) -> laravel::Result<Value> {
    let identities = UserExternalIdentity::query()
        .filter(UserExternalIdentity::user_id.eq(&user.id))
        .get()
        .await?;
    let provider_ids: Vec<i64> = identities
        .iter()
        .map(|identity| identity.identity_provider_id)
        .collect();
    let providers: HashMap<i64, IdentityProvider> = if provider_ids.is_empty() {
        HashMap::new()
    } else {
        IdentityProvider::query()
            .filter(IdentityProvider::id.is_in(provider_ids))
            .get()
            .await?
            .into_iter()
            .map(|provider| (provider.id, provider))
            .collect()
    };

    let mut linked = Map::new();
    for identity in &identities {
        if let Some(provider) = providers.get(&identity.identity_provider_id) {
            linked.insert(
                provider.kind.clone(),
                json!({ "name": provider.name, "email": identity.email_snapshot }),
            );
        }
    }

    Ok(if linked.is_empty() {
        json!([])
    } else {
        Value::Object(linked)
    })
}
