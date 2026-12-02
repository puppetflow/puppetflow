use laravel::db;
use laravel::http::StatusCode;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::{DatabaseRules, InvalidInput, Rule, Rules, ValidatesRequest};
use serde_json::{Value, json};

use crate::http::CurrentContext;
use crate::http::handlers::workspaces::shared::serialize_proxy;
use crate::models::{User, Workspace, WorkspaceProxy};
use crate::proprietary::authorization::assignment;
use crate::proprietary::policies::WorkspacePolicy;
use crate::rules::{AllowedScope, PhpBoolean, php_bool};
use crate::services::auth::session;
use crate::services::explorer::ownership;
use crate::services::workspace::proxies::{self, ConnectionTest, ProxyEndpoint};

#[laravel::input]
#[validate(authenticated)]
pub struct ProxyProbe {
    #[validate(required, one_of("http", "https", "socks4", "socks5"))]
    scheme: String,
    #[validate(
        required,
        max_length(255),
        regex(r"\A(?:\[[0-9A-Fa-f:]+\]|[0-9A-Za-z](?:[0-9A-Za-z.-]*[0-9A-Za-z])?)\z")
    )]
    host: String,
    #[validate(required, between(1, 65535))]
    port: i64,
    #[validate(required, PhpBoolean)]
    authenticated: Value,
    #[validate(max_length(1000))]
    username: Option<String>,
    #[validate(max_length(4000))]
    password: Option<String>,
}

#[laravel::input]
pub struct ProxyForm {
    #[validate(required, max_length(255))]
    label: String,
    #[validate(required, one_of("http", "https", "socks4", "socks5"))]
    scheme: String,
    #[validate(
        required,
        max_length(255),
        regex(r"\A(?:\[[0-9A-Fa-f:]+\]|[0-9A-Za-z](?:[0-9A-Za-z.-]*[0-9A-Za-z])?)\z")
    )]
    host: String,
    #[validate(required, between(1, 65535))]
    port: i64,
    #[validate(
        min_length(2).message("The :attribute field must be 2 characters."),
        max_length(2).message("The :attribute field must be 2 characters."),
        regex(r"\A[A-Za-z]{2}\n?\z")
    )]
    country_code: Option<String>,
    #[validate(required, PhpBoolean)]
    authenticated: Value,
    #[validate(required, AllowedScope::owner())]
    visibility: String,
    #[validate(exists(User::id))]
    user_id: Option<String>,
    team_id: Option<String>,
    #[validate(max_length(255))]
    group: Option<String>,
    #[validate(max_length(1000))]
    username: Option<String>,
    #[validate(max_length(4000))]
    password: Option<String>,
}

impl ValidatesRequest for ProxyForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        Ok(request.authenticated().await?)
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let workspace_id = request
            .session()?
            .get::<String>(session::CURRENT_WORKSPACE)
            .unwrap_or_default();
        let mut unique = Rule::unique(WorkspaceProxy::label).filter(WorkspaceProxy::workspace_id.eq(workspace_id));
        if let Some(id) = request.route("workspace_proxy").and_then(|id| id.parse::<i64>().ok()) {
            unique = unique.ignore(id);
        }

        Ok(rules.field("label", [unique]))
    }
}

pub async fn test(context: CurrentContext, request: Request) -> laravel::Result<Json<Value>> {
    context
        .user
        .authorize(WorkspacePolicy::update, &context.workspace)
        .await?;

    test_connection(&request, None).await
}

pub async fn test_existing(
    context: CurrentContext,
    workspace_proxy: WorkspaceProxy,
    request: Request,
) -> laravel::Result<Json<Value>> {
    context
        .user
        .authorize(WorkspacePolicy::update, &context.workspace)
        .await?;
    abort_unless_current_workspace(&workspace_proxy, &context.workspace)?;

    test_connection(&request, Some(&workspace_proxy)).await
}

pub async fn detect_country(context: CurrentContext, request: Request) -> laravel::Result<Response> {
    context
        .user
        .authorize(WorkspacePolicy::update, &context.workspace)
        .await?;

    detect_proxy_country(&request, None).await
}

pub async fn detect_existing_country(
    context: CurrentContext,
    workspace_proxy: WorkspaceProxy,
    request: Request,
) -> laravel::Result<Response> {
    context
        .user
        .authorize(WorkspacePolicy::update, &context.workspace)
        .await?;
    abort_unless_current_workspace(&workspace_proxy, &context.workspace)?;

    detect_proxy_country(&request, Some(&workspace_proxy)).await
}

pub async fn store(context: CurrentContext, request: Request) -> laravel::Result<Response> {
    let CurrentContext { user, workspace, .. } = context;
    user.authorize(WorkspacePolicy::update, &workspace).await?;
    let form = validated(&request, None).await?;
    let team_id = if form.visibility == "team" {
        ownership::resolve_workspace_team_id(form.team_id.as_deref(), &workspace.id).await?
    } else {
        None
    };
    let group = trimmed(form.group.as_deref());
    let attributes = Attributes::from(&form)?;
    let owner_id =
        ownership::resolve_owner_id(&user, &workspace.id, &user.id, form.user_id.as_deref(), "user_id").await?;

    let proxy = db::transaction(async |_| {
        assignment::validate(
            &workspace.id,
            &owner_id,
            &form.visibility,
            team_id.as_deref(),
            None,
            None,
        )
        .await?;

        create!(WorkspaceProxy {
            workspace_id: &workspace.id,
            label: &attributes.label,
            scheme: &attributes.scheme,
            host: &attributes.host,
            port: attributes.port,
            country_code: attributes.country_code.clone(),
            username: attributes.username.clone(),
            password: attributes.password.clone(),
            user_id: Some(owner_id.clone()),
            team_id: team_id.clone(),
            visibility: &form.visibility,
            group: group.clone(),
            ..
        })
        .await
    })
    .await?;

    let mut proxy = serialize_proxy(&proxy).await?;
    // PHP serializes the new model before reading back the column's database default.
    proxy["is_readonly"] = Value::Null;

    Ok((StatusCode::CREATED, Json(proxy)).into_response())
}

pub async fn update(
    context: CurrentContext,
    workspace_proxy: WorkspaceProxy,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let CurrentContext { user, workspace, .. } = context;
    user.authorize(WorkspacePolicy::update, &workspace).await?;
    abort_unless_current_workspace(&workspace_proxy, &workspace)?;
    let form = validated(&request, Some(&workspace_proxy)).await?;
    let attributes = Attributes::from(&form)?;
    let keep_username = php_bool(&form.authenticated) && is_blank(form.username.as_deref());
    let keep_password = php_bool(&form.authenticated) && is_blank(form.password.as_deref());
    let group = trimmed(form.group.as_deref());

    let updated = db::transaction(async |_| {
        let mut locked = WorkspaceProxy::query()
            .filter(WorkspaceProxy::id.eq(workspace_proxy.id))
            .filter(WorkspaceProxy::workspace_id.eq(&workspace.id))
            .lock_for_update()
            .first()
            .await?
            .or_abort(404)?;
        if locked.managed_by_env {
            laravel::abort!(403, "Managed proxies are read-only.");
        }

        let visibility = form.visibility.as_str();
        let team_id = if visibility == "team" {
            let requested = form.team_id.as_deref().or(locked.team_id.as_deref());
            ownership::resolve_workspace_team_id(requested, &workspace.id).await?
        } else {
            None
        };
        let fallback_owner_id = locked.user_id.clone().unwrap_or_else(|| user.id.clone());
        let owner_id = ownership::resolve_owner_id(
            &user,
            &workspace.id,
            &fallback_owner_id,
            form.user_id.as_deref(),
            "user_id",
        )
        .await?;

        let assignment_changed = locked.user_id.as_deref() != Some(owner_id.as_str())
            || team_id != locked.team_id
            || visibility != locked.visibility;
        if assignment_changed && proxies::is_assigned(locked.id, &workspace.id).await? {
            return Err(InvalidInput::new()
                .with(
                    "proxy",
                    "This proxy is assigned to one or more flows or triggers. Reassign them before changing its owner or visibility.",
                )
                .into());
        }
        assignment::validate(&workspace.id, &owner_id, visibility, team_id.as_deref(), None, None).await?;

        let username = if keep_username {
            stored(locked.username.as_ref())
        } else {
            attributes.username.clone()
        };
        let password = if keep_password {
            stored(locked.password.as_ref())
        } else {
            attributes.password.clone()
        };
        update!(locked {
            label: &attributes.label,
            scheme: &attributes.scheme,
            host: &attributes.host,
            port: attributes.port,
            country_code: attributes.country_code.clone(),
            username,
            password,
            user_id: Some(owner_id),
            team_id,
            visibility,
            group: group.clone(),
        })
        .await?;

        Ok(locked)
    })
    .await?;

    let fresh = updated.fresh().await?.unwrap_or(updated);

    Ok(Json(serialize_proxy(&fresh).await?))
}

pub async fn destroy(context: CurrentContext, workspace_proxy: WorkspaceProxy) -> laravel::Result<Json<Value>> {
    let CurrentContext { user, workspace, .. } = context;
    user.authorize(WorkspacePolicy::update, &workspace).await?;
    abort_unless_current_workspace(&workspace_proxy, &workspace)?;

    let deleted = db::transaction(async |_| {
        let locked = WorkspaceProxy::query()
            .filter(WorkspaceProxy::id.eq(workspace_proxy.id))
            .filter(WorkspaceProxy::workspace_id.eq(&workspace.id))
            .lock_for_update()
            .first()
            .await?
            .or_abort(404)?;
        if locked.managed_by_env {
            laravel::abort!(403, "Managed proxies are read-only.");
        }
        if proxies::is_assigned(locked.id, &workspace.id).await? {
            return Err(InvalidInput::new()
                .with(
                    "proxy",
                    "This proxy is assigned to one or more flows or triggers. Reassign them before deleting it.",
                )
                .into());
        }

        locked.delete().await?;

        Ok(())
    })
    .await;

    match deleted {
        Err(error) if db::is_foreign_key_violation(&error) => Err(InvalidInput::new()
            .with(
                "proxy",
                "This proxy was assigned to a flow or trigger while it was being deleted. Reassign it and try again.",
            )
            .into()),
        deleted => {
            deleted?;

            Ok(Json(json!({ "message": "Proxy deleted." })))
        }
    }
}

struct Attributes {
    label: String,
    scheme: String,
    host: String,
    port: i16,
    country_code: Option<String>,
    username: Option<String>,
    password: Option<String>,
}

impl Attributes {
    fn from(form: &ProxyForm) -> laravel::Result<Self> {
        Ok(Self {
            label: form.label.trim().to_owned(),
            scheme: form.scheme.clone(),
            host: form.host.trim_matches(['[', ']']).to_owned(),
            port: i16::try_from(form.port).map_err(|error| laravel::Error::msg(error.to_string()))?,
            country_code: form.country_code.as_deref().map(str::to_ascii_uppercase),
            username: if php_bool(&form.authenticated) {
                form.username.clone()
            } else {
                None
            },
            password: php_bool(&form.authenticated).then(|| form.password.clone().unwrap_or_default()),
        })
    }
}

async fn validated(request: &Request, proxy: Option<&WorkspaceProxy>) -> laravel::Result<ProxyForm> {
    let form: ProxyForm = request.validate().await?;
    let has_stored_username = proxy.is_some_and(|proxy| proxy.username.is_some());
    if php_bool(&form.authenticated) && !has_stored_username && is_blank(form.username.as_deref()) {
        return Err(InvalidInput::new()
            .with("username", "A username is required for proxy authentication.")
            .into());
    }

    Ok(form)
}

async fn test_connection(request: &Request, proxy: Option<&WorkspaceProxy>) -> laravel::Result<Json<Value>> {
    let endpoint = endpoint(request, proxy).await?;

    Ok(Json(match proxies::test_connection(&endpoint).await {
        ConnectionTest::Succeeded { ip, latency_ms } => json!({
            "ok": true,
            "message": "Connection successful.",
            "ip": ip,
            "latency_ms": latency_ms,
        }),
        ConnectionTest::Failed(message) => json!({ "ok": false, "message": message }),
    }))
}

async fn detect_proxy_country(request: &Request, proxy: Option<&WorkspaceProxy>) -> laravel::Result<Response> {
    let endpoint = endpoint(request, proxy).await?;

    Ok(match proxies::detect_country(&endpoint).await {
        Ok(detected) => Json(json!({
            "country_code": detected.country_code,
            "country": detected.country,
            "ip": detected.ip,
        }))
        .into_response(),
        Err(message) => (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "message": message }))).into_response(),
    })
}

/// The proxy to probe, falling back to the saved credentials the form left blank.
async fn endpoint(request: &Request, proxy: Option<&WorkspaceProxy>) -> laravel::Result<ProxyEndpoint> {
    let probe: ProxyProbe = request.validate().await?;
    let credentials = if php_bool(&probe.authenticated) {
        let username =
            non_blank(probe.username.as_deref()).or_else(|| stored(proxy.and_then(|proxy| proxy.username.as_ref())));
        let password =
            non_blank(probe.password.as_deref()).or_else(|| stored(proxy.and_then(|proxy| proxy.password.as_ref())));
        let Some(username) = username.filter(|username| !username.is_empty()) else {
            return Err(InvalidInput::new()
                .with("username", "A username is required for proxy authentication.")
                .into());
        };

        Some((username, password.unwrap_or_default()))
    } else {
        None
    };

    Ok(ProxyEndpoint {
        scheme: probe.scheme,
        host: probe.host,
        port: probe.port,
        credentials,
    })
}

fn abort_unless_current_workspace(proxy: &WorkspaceProxy, workspace: &Workspace) -> laravel::Result<()> {
    if proxy.workspace_id != workspace.id {
        return Err(laravel::abort(404));
    }

    Ok(())
}

fn stored(value: Option<&laravel::crypt::Encrypted<String>>) -> Option<String> {
    value.map(|value| AsRef::<str>::as_ref(value).to_owned())
}

fn non_blank(value: Option<&str>) -> Option<String> {
    value.filter(|value| !value.is_empty()).map(str::to_owned)
}

fn is_blank(value: Option<&str>) -> bool {
    value.is_none_or(str::is_empty)
}

fn trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}
