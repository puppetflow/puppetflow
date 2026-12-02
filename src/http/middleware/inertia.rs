use std::collections::HashMap;

use laravel::db::{self, col};
use laravel::http::{Next, Response, middleware};
use laravel::inertia::{self, Props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Map, Value, json};

use crate::config::app::AppSettings;
use crate::config::puppetflow::Puppetflow;
use crate::http::current;
use crate::models::{Setting, User, Workspace};
use crate::proprietary::authorization::{is_instance_admin, shared_workspace_role};
use crate::proprietary::services::feature_flags::{self, cycle};
use crate::services::auth::{identity, session as auth_session};
use crate::services::{branding, media};
use crate::support::json;

pub struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {
    fn configure(&self, config: inertia::Config) -> inertia::Config {
        config.resolve_url_using(|request| {
            let url = request.url();
            match url.split_once('?') {
                Some((path, query)) => match crate::support::php_input::normalized_query(query) {
                    query if query.is_empty() => path.to_owned(),
                    query => format!("{path}?{query}"),
                },
                None => url.to_owned(),
            }
        })
    }

    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let user: Option<User> = request.user().await?;
        let session = request.session()?.clone();
        let config = laravel::config();
        let app = config.section::<AppSettings>();

        let mut props = Props::new();
        props
            .insert("branding", inertia::lazy(async || branding::current().await))
            .insert(
                "auth",
                inertia::lazy({
                    let (user, session) = (user.clone(), session.clone());
                    async move || shared_auth(user, &session).await
                }),
            )
            .insert("safe_mode", app.safe_mode)
            .insert(
                "currentWorkspace",
                inertia::lazy({
                    let (user, session) = (user.clone(), session.clone());
                    async move || current_workspace(user.as_ref(), &session).await
                }),
            )
            .insert(
                "workspaces",
                inertia::lazy({
                    let user = user.clone();
                    async move || workspaces(user.as_ref()).await
                }),
            );
        props
            .insert("settings", inertia::lazy(async || settings().await))
            .insert(
                "workspace_quota",
                inertia::lazy({
                    let user = user.clone();
                    async move || workspace_quota(user.as_ref()).await
                }),
            )
            .insert("impersonating", session.has("impersonate.admin_id"))
            .insert("run_quota", inertia::lazy(async || run_quota().await))
            .insert(
                "flash",
                inertia::lazy({
                    let session = session.clone();
                    async move || flash(&session)
                }),
            );

        Ok(props)
    }
}

/// Leaves out the `head` prop that the framework adds to every page, which PHP's pages don't have.
/// The root view still renders the head from the request's context.
#[middleware]
pub async fn without_head_prop(request: Request, next: Next) -> laravel::Result<Response> {
    if let Some(inertia) = request.extension::<inertia_core::Inertia>() {
        inertia.before_render(|_, _| Ok(()));
    }

    Ok(next.run(request).await)
}

/// Shares the root view's `locale`, `timezone` and `branding` on full page loads.
#[middleware]
pub async fn share_root_view_data(request: Request, next: Next) -> laravel::Result<Response> {
    if request.header("x-inertia").is_none() {
        let user: Option<User> = request.user().await?;
        let locale = laravel::config().section::<AppSettings>().locale.replace('_', "-");

        laravel::view::share("locale", locale);
        laravel::view::share("timezone", user.map_or_else(|| "UTC".to_owned(), |user| user.timezone));
        laravel::view::share("branding", branding::current().await?);
    }

    Ok(next.run(request).await)
}

async fn shared_auth(user: Option<User>, session: &Session) -> laravel::Result<Value> {
    let Some(user) = user else {
        return Ok(json!({ "user": null }));
    };
    let current_workspace_id = session.get::<Value>(auth_session::CURRENT_WORKSPACE);
    let workspace_role = shared_workspace_role(&user, current_workspace_id.as_ref().and_then(Value::as_str)).await?;

    Ok(json!({
        "user": {
            "id": user.id,
            "name": user.name,
            "email": user.email,
            "role": user.role,
            "workspace_role": workspace_role,
            "can_create_workspace": user.can_create_workspace,
            "timezone": user.timezone,
            "explorer_view_mode": user.explorer_view_mode,
            "onboarding_versions": user.onboarding_versions.as_ref().cloned().unwrap_or_else(|| json!([])),
            "avatar_url": user.avatar_url()?,
            "icon_type": user.icon_type,
            "icon_value": user.icon_value,
            "icon_color": user.icon_color,
            "icon_url": user.icon_url()?,
            "current_workspace_id": current_workspace_id,
            "two_factor_enabled": identity::has_two_factor_enabled(&user),
        },
    }))
}

async fn current_workspace(user: Option<&User>, session: &Session) -> laravel::Result<Option<Map<String, Value>>> {
    let Some(user) = user else {
        return Ok(None);
    };
    if let Some(workspace) = current::remembered().await {
        let mut array = workspace.to_array()?;
        if !is_instance_admin(user)
            && let Some(membership) = db::table("user_workspace")
                .select(["workspace_id", "role", "created_at", "updated_at"])
                .filter(col("user_id").eq(user.id.as_str()))
                .filter(col("workspace_id").eq(workspace.id.as_str()))
                .first::<Membership>()
                .await?
        {
            array.insert("pivot".to_owned(), pivot(user, &membership));
        }

        return Ok(Some(array));
    }
    let workspace = match session.get::<String>(auth_session::CURRENT_WORKSPACE) {
        Some(id) => Workspace::find(id).await?,
        None => None,
    };

    workspace.as_ref().map(Workspace::to_array).transpose()
}

fn pivot(user: &User, membership: &Membership) -> Value {
    json!({
        "user_id": user.id,
        "workspace_id": membership.workspace_id,
        "role": membership.role,
        "created_at": membership.created_at.as_ref().map(json::format),
        "updated_at": membership.updated_at.as_ref().map(json::format),
    })
}

#[derive(db::FromRow)]
struct Membership {
    workspace_id: String,
    role: String,
    created_at: Option<Timestamp>,
    updated_at: Option<Timestamp>,
}

async fn workspaces(user: Option<&User>) -> laravel::Result<Vec<Value>> {
    let Some(user) = user else {
        return Ok(Vec::new());
    };
    let active = Workspace::expires_at.is_null() | Workspace::expires_at.gt(laravel::now().timestamp());

    if is_instance_admin(user) {
        let workspaces = Workspace::query()
            .filter(active)
            .order_by(Workspace::name.asc())
            .get()
            .await?;

        return workspaces
            .iter()
            .map(|workspace| workspace_summary(workspace, None))
            .collect();
    }

    let workspaces = identity::member_workspaces(user).filter(active).get().await?;
    let memberships: HashMap<String, Membership> = db::table("user_workspace")
        .select(["workspace_id", "role", "created_at", "updated_at"])
        .filter(col("user_id").eq(user.id.as_str()))
        .get::<Membership>()
        .await?
        .into_iter()
        .map(|membership| (membership.workspace_id.clone(), membership))
        .collect();

    workspaces
        .iter()
        .map(|workspace| {
            workspace_summary(
                workspace,
                memberships.get(&workspace.id).map(|membership| pivot(user, membership)),
            )
        })
        .collect()
}

fn workspace_summary(workspace: &Workspace, pivot: Option<Value>) -> laravel::Result<Value> {
    let mut summary = json!({
        "id": workspace.id,
        "name": workspace.name,
        "slug": workspace.slug,
        "icon_type": workspace.icon_type,
        "icon_value": workspace.icon_value,
        "icon_color": workspace.icon_color,
        "icon_upload_path": workspace.icon_upload_path,
        "updated_at": workspace.updated_at.as_ref().map(json::format),
        "icon_url": workspace.icon_url()?,
    });
    if let Some(pivot) = pivot {
        summary["pivot"] = pivot;
    }

    Ok(summary)
}

async fn settings() -> laravel::Result<Value> {
    let config = laravel::config();
    let puppetflow = config.section::<Puppetflow>();

    let mut settings = json!({
        "invitation_requests_enabled": Setting::invitation_requests_enabled().await?,
        "magic_link_enabled": Setting::magic_link_enabled().await?,
        "server_timezone": config.section::<AppSettings>().timezone,
        "max_flow_timeout_seconds": puppetflow.max_flow_timeout_seconds,
        "default_user_agent": Workspace::instance_default_user_agent().unwrap_or_default(),
        "default_language": Workspace::instance_default_language().unwrap_or_default(),
        "grabber_chrome_store_url": puppetflow.grabber_chrome_store_url,
        "grabber_firefox_store_url": puppetflow.grabber_firefox_store_url,
        "documentation_url": puppetflow.documentation_url,
        "queues_counter": puppetflow.queues_counter,
        "media_upload": {
            "transport": media::transport::current(),
            "checksum_algorithm": media::transport::checksum_algorithm(),
            "max_file_bytes": puppetflow.media.max_upload_bytes,
            "max_files": puppetflow.media.max_upload_files,
        },
    });
    if let (Value::Object(settings), Value::Object(frontend)) = (
        &mut settings,
        serde_json::to_value(feature_flags::frontend_settings().await?)?,
    ) {
        settings.extend(frontend);
    }

    Ok(settings)
}

fn flash(session: &Session) -> Value {
    json!({
        "id": flash_id(session),
        "success": session.get::<Value>("success"),
        "error": session.get::<Value>("error"),
        "external_app_integration_id": session.get::<Value>("external_app_integration_id"),
    })
}

async fn workspace_quota(user: Option<&User>) -> laravel::Result<Option<Value>> {
    let Some(user) = user else {
        return Ok(None);
    };
    if !is_instance_admin(user) && !user.can_create_workspace {
        return Ok(None);
    }
    let limit = feature_flags::limit("workspace_limit").await?;
    if limit < 0 {
        return Ok(None);
    }
    let used = i64::try_from(Workspace::query().count().await?).unwrap_or(i64::MAX);

    Ok(Some(json!({
        "exceeded": used >= limit,
        "used": used,
        "limit": limit,
    })))
}

async fn run_quota() -> laravel::Result<Option<Value>> {
    let Some(cycle) = cycle::current().await? else {
        return Ok(None);
    };
    let Some(limit) = cycle.limit else {
        return Ok(None);
    };

    Ok(Some(json!({
        "exceeded": cycle.exceeded,
        "used": cycle.used,
        "limit": limit,
        "resets_at": cycle.ends_at,
    })))
}

/// A fresh id whenever a message is flashed, so the frontend shows a toast again even when two
/// consecutive messages are identical.
fn flash_id(session: &Session) -> Option<String> {
    let flashed = |key: &str| session.get::<Value>(key).is_some_and(|value| is_truthy(&value));
    if !flashed("success") && !flashed("error") {
        return None;
    }
    let micros = laravel::now().timestamp().as_microsecond();
    let entropy = getrandom::u64().unwrap_or_default();

    Some(format!(
        "{:08x}{:05x}{}.{:08}",
        micros / 1_000_000,
        micros % 1_000_000,
        entropy % 10,
        (entropy / 10) % 100_000_000
    ))
}

fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(string) => !string.is_empty() && string != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(_) => true,
    }
}
