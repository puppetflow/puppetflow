use laravel::db;
use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::validation::{Rule, Rules, Sometimes, ValidatesRequest, invalid};
use serde_json::{Map, Value, json};

use crate::enums::IntegrationCategoryEnum;
use crate::http::CurrentContext;
use crate::http::handlers::ai_models::summary;
use crate::models::{Flow, Integration, Mailbox, MailboxDomain, MailboxWatcher, User, Workspace};
use crate::proprietary::authorization::scope;
use crate::proprietary::policies::IntegrationPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::explorer::ownership;
use crate::services::flow::serialization::icon_url;
use crate::services::integration::mailbox;
use crate::support::crypt::SafeEncrypted;
use crate::support::ids;

use super::integrations::abort_if_readonly;
use super::messenger::Ability;

#[laravel::input]
pub struct CreateMailboxIntegration {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(
        required,
        max_length(255),
        regex(r"(?i)^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+$").message("Enter a valid domain name.")
    )]
    domain: String,
    scope: Sometimes<String>,
    team_id: Option<String>,
}

impl ValidatesRequest for CreateMailboxIntegration {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("scope", [Rule::one_of(feature_flags::allowed_scopes("owner").await?)]))
    }
}

#[laravel::input]
pub struct StoreDomain {
    #[validate(
        required,
        max_length(255),
        regex(r"(?i)^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+$").message("Enter a valid domain name.")
    )]
    name: String,
}

impl ValidatesRequest for StoreDomain {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }
}

pub async fn create_integration(
    CurrentContext {
        user,
        workspace,
        authorization,
    }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;
    laravel::abort_unless(scope::is_administrator(&authorization), 403)?;

    let input: CreateMailboxIntegration = request.validate().await?;
    let workspace_id = workspace.id.clone();
    let team_id = ownership::resolve_workspace_team_id(input.team_id.as_deref(), &workspace_id).await?;
    let scope = input.scope.present().cloned().unwrap_or_else(|| "owner".to_owned());
    let team_id = if scope == "team" { team_id } else { None };
    if scope == "team" && team_id.is_none() {
        return Err(laravel::abort_with(422, "A team must be selected."));
    }
    let domain_name = input.domain.to_lowercase();
    let name = input.name;

    let (integration, domain) = db::transaction(async move |_| {
        let integration = Integration::create()
            .id(ids::generate(Integration::ID_PREFIX))
            .workspace_id(&workspace_id)
            .user_id(&user.id)
            .category(IntegrationCategoryEnum::Other)
            .provider("mailbox")
            .name(&name)
            .config(SafeEncrypted::new(json!([]))?)
            .scope(&scope)
            .team_id(team_id)
            .await?;

        match mailbox::store_domain(&integration, &workspace_id, &domain_name).await? {
            Ok(domain) => Ok((integration, domain)),
            Err(error) => invalid!(domain => error),
        }
    })
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "integration": integration.to_array(),
            "domain": domain_json(&domain),
        })),
    )
        .into_response())
}

pub async fn list(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;
    authorize_mailbox_integration(&user, &workspace, &integration, Ability::Use).await?;
    feature_flags::abort_if_stale(integration.stale)?;

    let domains = MailboxDomain::query()
        .filter(MailboxDomain::integration_id.eq(&integration.id))
        .filter(MailboxDomain::stale.eq(false))
        .order_by(MailboxDomain::name)
        .get()
        .await?;

    let mut values = Vec::with_capacity(domains.len());
    for domain in &domains {
        let mailboxes_count = Mailbox::query()
            .filter(Mailbox::domain_id.eq(domain.id))
            .count()
            .await?;
        let mut map = domain_json(domain);
        map.insert("mailboxes_count".to_owned(), json!(mailboxes_count));
        values.push(Value::Object(map));
    }

    Ok(Json(json!({ "domains": values })))
}

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
    request: Request,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;
    authorize_mailbox_integration(&user, &workspace, &integration, Ability::Update).await?;
    feature_flags::abort_if_stale(integration.stale)?;
    abort_if_readonly(&integration)?;

    let input: StoreDomain = request.validate().await?;
    match mailbox::store_domain(&integration, &workspace.id, &input.name.to_lowercase()).await? {
        Ok(domain) => Ok((StatusCode::CREATED, Json(json!({ "domain": domain_json(&domain) }))).into_response()),
        Err(error) => Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "errors": { "name": error } })),
        )
            .into_response()),
    }
}

pub async fn show(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
    request: Request,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;
    authorize_mailbox_integration(&user, &workspace, &integration, Ability::Use).await?;
    feature_flags::abort_if_stale(integration.stale)?;
    let domain = bound_domain(&request, &integration).await?;
    feature_flags::abort_if_stale(domain.stale)?;

    Ok(Json(json!({
        "domain": domain_json(&domain),
        "dnsRecords": mailbox::generate_records(&domain),
    })))
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
    request: Request,
) -> laravel::Result<Json<Value>> {
    authorize_mailbox_integration(&user, &workspace, &integration, Ability::Update).await?;
    abort_if_readonly(&integration)?;
    let domain = bound_domain(&request, &integration).await?;

    mailbox::destroy_domain(domain).await?;

    Ok(Json(json!({ "success": true })))
}

pub async fn verify(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
    request: Request,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;
    authorize_mailbox_integration(&user, &workspace, &integration, Ability::Update).await?;
    feature_flags::abort_if_stale(integration.stale)?;
    abort_if_readonly(&integration)?;
    let mut domain = bound_domain(&request, &integration).await?;
    feature_flags::abort_if_stale(domain.stale)?;

    let result = mailbox::verify_domain(&mut domain).await?;

    Ok(Json(serde_json::to_value(result)?))
}

pub async fn public_ip() -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;

    Ok(Json(json!({ "ip": mailbox::public_ip().await })))
}

pub async fn usages(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;
    authorize_mailbox_integration(&user, &workspace, &integration, Ability::Update).await?;
    feature_flags::abort_if_stale(integration.stale)?;

    let domain_ids: Vec<i64> = MailboxDomain::query()
        .filter(MailboxDomain::integration_id.eq(&integration.id))
        .filter(MailboxDomain::stale.eq(false))
        .pluck(MailboxDomain::id)
        .await?;
    let mailbox_ids: Vec<String> = Mailbox::query()
        .filter(Mailbox::domain_id.is_in(domain_ids))
        .filter(Mailbox::stale.eq(false))
        .pluck(Mailbox::id)
        .await?;

    Ok(Json(flows_using_mailboxes(&mailbox_ids).await?))
}

pub async fn domain_usages(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
    request: Request,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;
    authorize_mailbox_integration(&user, &workspace, &integration, Ability::Update).await?;
    feature_flags::abort_if_stale(integration.stale)?;
    let domain = bound_domain(&request, &integration).await?;
    feature_flags::abort_if_stale(domain.stale)?;

    let mailbox_ids: Vec<String> = Mailbox::query()
        .filter(Mailbox::domain_id.eq(domain.id))
        .filter(Mailbox::stale.eq(false))
        .pluck(Mailbox::id)
        .await?;

    Ok(Json(flows_using_mailboxes(&mailbox_ids).await?))
}

/// The flows whose watchers listen to one of the mailboxes, with the names of those watchers.
pub(crate) async fn flows_using_mailboxes(mailbox_ids: &[String]) -> laravel::Result<Value> {
    if mailbox_ids.is_empty() {
        return Ok(json!({ "flows": [], "watchers_count": 0 }));
    }

    let watchers = MailboxWatcher::query()
        .filter(MailboxWatcher::mailbox_id.is_in(mailbox_ids))
        .with(MailboxWatcher::flow)
        .get()
        .await?;
    if watchers.is_empty() {
        return Ok(json!({ "flows": [], "watchers_count": 0 }));
    }

    let mut groups: Vec<(&Flow, Vec<&str>)> = Vec::new();
    for watcher in &watchers {
        let flow = watcher
            .flow
            .try_loaded()
            .ok_or_else(|| laravel::abort_with(500, "Mailbox watcher flow not found."))?;
        match groups.iter_mut().find(|(grouped, _)| grouped.id == watcher.flow_id) {
            Some((_, names)) => names.push(&watcher.name),
            None => groups.push((flow, vec![&watcher.name])),
        }
    }

    let flows: Vec<Value> = groups
        .into_iter()
        .map(|(flow, names)| {
            json!({
                "flow_id": flow.id,
                "flow_name": flow.name,
                "icon_type": flow.icon_type,
                "icon_value": flow.icon_value,
                "icon_color": flow.icon_color,
                "icon_url": icon_url(flow),
                "watchers": names,
            })
        })
        .collect();

    Ok(json!({ "flows": flows, "watchers_count": watchers.len() }))
}

pub(crate) fn domain_json(domain: &MailboxDomain) -> Map<String, Value> {
    summary::attributes(
        domain,
        &["workspace", "integration"],
        &[
            ("created_at", domain.created_at.as_ref()),
            ("updated_at", domain.updated_at.as_ref()),
        ],
    )
}

async fn authorize_mailbox_integration(
    user: &User,
    workspace: &Workspace,
    integration: &Integration,
    ability: Ability,
) -> laravel::Result<()> {
    laravel::abort_unless(integration.workspace_id == workspace.id, 404)?;
    laravel::abort_unless(integration.category == IntegrationCategoryEnum::Other, 404)?;

    match ability {
        Ability::Use => user.authorize(IntegrationPolicy::r#use, integration).await,
        Ability::Update => user.authorize(IntegrationPolicy::update, integration).await,
    }
}

async fn bound_domain(request: &Request, integration: &Integration) -> laravel::Result<MailboxDomain> {
    let domain = request.model::<MailboxDomain>("domain").await?;
    laravel::abort_unless(domain.integration_id == integration.id, 404)?;

    Ok(domain)
}
