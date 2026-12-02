use laravel::db;
use laravel::http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Rule, Rules, Sometimes, ValidatesRequest, invalid};
use serde_json::{Value, json};

use crate::http::handlers::ai_models::summary::{self, BulkIds};
use crate::http::handlers::integrations::mailbox::flows_using_mailboxes;
use crate::http::{CurrentContext, FlashMessage};
use crate::models::{Integration, Mailbox, MailboxDomain, MailboxEmail, User};
use crate::proprietary::authorization::visibility::{SharedColumns, shared_view};
use crate::proprietary::authorization::{assignment, scope};
use crate::proprietary::policies::MailboxPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::explorer::ownership;
use crate::services::integration::mailbox::managed;
use crate::services::mailbox;
use crate::support::ids;

#[laravel::input]
pub struct StoreMailbox {
    #[validate(required, max_length(100), regex(r"^[a-z0-9]([a-z0-9._-]*[a-z0-9])?$"))]
    slug: String,
    #[validate(max_length(100))]
    group: Option<String>,
    #[validate(required)]
    domain_id: i64,
    #[validate(max_length(255))]
    description: Option<String>,
    scope: Sometimes<String>,
    team_id: Option<String>,
    #[validate(exists(User::id))]
    user_id: Option<String>,
}

impl ValidatesRequest for StoreMailbox {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        scope_rule(rules).await
    }
}

#[laravel::input]
pub struct UpdateMailbox {
    #[validate(max_length(100), regex(r"^[a-z0-9]([a-z0-9._-]*[a-z0-9])?$"))]
    slug: Sometimes<String>,
    #[validate(max_length(100))]
    group: Sometimes<Option<String>>,
    #[validate(max_length(255))]
    description: Sometimes<Option<String>>,
    scope: Sometimes<String>,
    team_id: Sometimes<Option<String>>,
    #[validate(exists(User::id))]
    user_id: Sometimes<Option<String>>,
}

impl ValidatesRequest for UpdateMailbox {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        scope_rule(rules).await
    }
}

async fn scope_rule(rules: Rules) -> laravel::Result<Rules> {
    Ok(rules.field("scope", [Rule::one_of(feature_flags::allowed_scopes("owner").await?)]))
}

pub async fn index(
    CurrentContext {
        user,
        workspace,
        authorization,
    }: CurrentContext,
) -> laravel::Result<Page> {
    let workspace_id = workspace.id.as_str();
    let is_admin = scope::is_administrator(&authorization);

    if !feature_flags::enabled("mailbox_enabled").await? {
        return Ok(inertia::render(
            "Mailbox/Mailboxes",
            props! {
                mailboxes => Vec::<Value>::new(),
                mailboxGroups => Vec::<String>::new(),
                domains => Vec::<Value>::new(),
                integrations => Vec::<Value>::new(),
                teams => Vec::<Value>::new(),
                isAdmin => is_admin,
            },
        ));
    }

    managed::sync_for_workspace(Some(&workspace), Some(&user)).await?;

    let models = Mailbox::query()
        .filter(Mailbox::stale.eq(false))
        .filter(shared_view(&authorization, &SharedColumns::of("mailboxes")))
        .with((Mailbox::domain, Mailbox::user, Mailbox::team))
        .order_by(Mailbox::created_at.desc())
        .get()
        .await?;

    let integration_ids: Vec<String> = models
        .iter()
        .filter_map(|mailbox| mailbox.domain.try_loaded().map(|domain| domain.integration_id.clone()))
        .collect();
    let domain_integrations = if integration_ids.is_empty() {
        Vec::new()
    } else {
        Integration::query()
            .filter(Integration::id.is_in(integration_ids))
            .get()
            .await?
    };
    let roles = ownership::owner_workspace_roles(
        workspace_id,
        models.iter().filter_map(|mailbox| mailbox.user_id.clone()),
    )
    .await?;

    let mut mailboxes = Vec::with_capacity(models.len());
    let mut integrations: Vec<(String, String)> = Vec::new();
    for mailbox in &models {
        let domain = mailbox.domain.try_loaded();
        let integration = domain.and_then(|domain| {
            domain_integrations
                .iter()
                .find(|integration| integration.id == domain.integration_id)
        });
        let emails_count = MailboxEmail::query()
            .filter(MailboxEmail::mailbox_id.eq(&mailbox.id))
            .count()
            .await?;
        let unread_count = MailboxEmail::query()
            .filter(MailboxEmail::mailbox_id.eq(&mailbox.id))
            .filter(MailboxEmail::is_read.eq(false))
            .count()
            .await?;
        let team = mailbox.team.try_loaded().and_then(Option::as_ref);
        let owner = mailbox.user.try_loaded().and_then(Option::as_ref);
        let domain_name = domain.map(|domain| domain.name.clone()).unwrap_or_default();

        if let Some(integration) = integration
            && !integrations.iter().any(|(id, _)| *id == integration.id)
        {
            integrations.push((integration.id.clone(), integration.name.clone()));
        }

        mailboxes.push(json!({
            "id": mailbox.id,
            "slug": mailbox.slug,
            "group": mailbox.group,
            "description": mailbox.description,
            "is_active": mailbox.is_active,
            "address": format!("{}@{}", mailbox.slug, domain_name),
            "domain_id": mailbox.domain_id,
            "domain_name": domain_name,
            "integration_id": integration.map(|integration| integration.id.clone()),
            "integration_name": integration.map(|integration| integration.name.clone()),
            "emails_count": emails_count,
            "unread_count": unread_count,
            "scope": mailbox.scope,
            "team_id": team.map(|team| team.id.clone()),
            "team_name": team.map(|team| team.name.clone()),
            "user_id": owner.map(|owner| owner.id.clone()),
            "user_name": owner.map(|owner| owner.name.clone()),
            "owner_workspace_role": ownership::role_of(&roles, mailbox.user_id.as_deref()),
            "created_at": summary::date(mailbox.created_at.as_ref()),
        }));
    }

    let mut unique_names: Vec<String> = Vec::new();
    let integrations: Vec<Value> = integrations
        .into_iter()
        .filter(|(_, name)| {
            if unique_names.contains(name) {
                return false;
            }
            unique_names.push(name.clone());
            true
        })
        .map(|(id, name)| json!({ "id": id, "name": name }))
        .collect();

    let domains: Vec<Value> = MailboxDomain::query()
        .filter(MailboxDomain::workspace_id.eq(workspace_id))
        .filter(MailboxDomain::is_verified.eq(true))
        .filter(MailboxDomain::is_active.eq(true))
        .filter(MailboxDomain::stale.eq(false))
        .order_by(MailboxDomain::name)
        .get()
        .await?
        .iter()
        .map(|domain| json!({ "id": domain.id, "name": domain.name }))
        .collect();

    let mut groups: Vec<String> = models
        .iter()
        .filter_map(|mailbox| mailbox.group.clone())
        .filter(|group| !group.is_empty())
        .collect();
    groups.sort();
    groups.dedup();

    Ok(inertia::render(
        "Mailbox/Mailboxes",
        props! {
            mailboxes => mailboxes,
            mailboxGroups => groups,
            domains => domains,
            integrations => integrations,
            teams => summary::teams(workspace_id).await?,
            isAdmin => is_admin,
        },
    ))
}

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;
    let expects_json = request.expects_json();
    let input: StoreMailbox = request.validate().await?;
    let workspace_id = workspace.id.as_str();

    let Some(domain) = MailboxDomain::query()
        .filter(MailboxDomain::id.eq(input.domain_id))
        .filter(MailboxDomain::workspace_id.eq(workspace_id))
        .filter(MailboxDomain::stale.eq(false))
        .first()
        .await?
    else {
        invalid!(domain_id => "The selected domain id is invalid.");
    };
    let team_id = ownership::resolve_workspace_team_id(input.team_id.as_deref(), workspace_id).await?;

    let scope = match input.scope.present() {
        Some(scope) => scope.clone(),
        None if feature_flags::workspace_sharing_enabled().await? => "workspace".to_owned(),
        None => "owner".to_owned(),
    };
    let team_id = if scope == "team" { team_id } else { None };

    let slug = input.slug.to_lowercase();
    let address = Mailbox::normalize_address(&slug, &domain.name);
    if Mailbox::query().filter(Mailbox::address.eq(&address)).exists().await? {
        invalid!(slug => "This mailbox address is already reserved.");
    }

    let owner_id =
        ownership::resolve_owner_id(&user, workspace_id, &user.id, input.user_id.as_deref(), "user_id").await?;
    assignment::validate(workspace_id, &owner_id, &scope, team_id.as_deref(), None, None).await?;

    let mailbox = Mailbox::create()
        .id(ids::generate(Mailbox::ID_PREFIX))
        .workspace_id(workspace_id)
        .user_id(Some(owner_id))
        .domain_id(domain.id)
        .slug(&slug)
        .group(input.group)
        .description(input.description)
        .scope(&scope)
        .team_id(team_id)
        .address(address)
        .await?;

    if expects_json {
        return Ok((
            StatusCode::CREATED,
            Json(json!({
                "mailbox": {
                    "id": mailbox.id,
                    "slug": mailbox.slug,
                    "domain": { "id": domain.id, "name": domain.name },
                },
            })),
        )
            .into_response());
    }

    Ok(Redirect::back().with_success("Mailbox created.").into_response())
}

pub async fn update(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut mailbox: Mailbox,
    request: Request,
) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;
    feature_flags::abort_if_stale(mailbox.stale)?;
    laravel::abort_unless(mailbox.workspace_id == workspace.id, 404)?;
    user.authorize(MailboxPolicy::update, &mailbox).await?;

    let mut input: UpdateMailbox = request.validate().await?;
    if let Sometimes::Present(team_id) = &input.team_id {
        input.team_id =
            Sometimes::Present(ownership::resolve_workspace_team_id(team_id.as_deref(), &mailbox.workspace_id).await?);
    }

    let scope_changed = input.scope.present().is_some_and(|scope| *scope != mailbox.scope);
    let team_changed = input
        .team_id
        .present()
        .is_some_and(|team_id| *team_id != mailbox.team_id);
    if scope_changed || team_changed {
        user.authorize(MailboxPolicy::manage_scope, &mailbox).await?;
    }

    let target_scope = input.scope.present().cloned().unwrap_or_else(|| mailbox.scope.clone());
    let mut target_team_id = None;
    if target_scope == "team" {
        target_team_id = input
            .team_id
            .present()
            .cloned()
            .flatten()
            .or_else(|| mailbox.team_id.clone());
        input.team_id = Sometimes::Present(target_team_id.clone());
    } else if !input.scope.is_missing() || !input.team_id.is_missing() {
        input.team_id = Sometimes::Present(None);
    }

    let requested_owner = input.user_id.present().cloned().flatten();
    let current_owner = mailbox.user_id.clone().unwrap_or_default();
    let owner_id = ownership::resolve_owner_id(
        &user,
        &mailbox.workspace_id,
        &current_owner,
        requested_owner.as_deref(),
        "user_id",
    )
    .await?;
    assignment::validate(
        &mailbox.workspace_id,
        &owner_id,
        &target_scope,
        target_team_id.as_deref(),
        None,
        None,
    )
    .await?;

    let domain_name = MailboxDomain::query()
        .filter(MailboxDomain::id.eq(mailbox.domain_id))
        .value(MailboxDomain::name)
        .await?
        .filter(|name| !name.is_empty())
        .ok_or_else(|| laravel::Error::msg("A valid mailbox domain is required."))?;
    let slug = match &input.slug {
        Sometimes::Present(slug) => {
            let slug = slug.to_lowercase();
            let taken = Mailbox::query()
                .filter(Mailbox::address.eq(Mailbox::normalize_address(&slug, &domain_name)))
                .filter(Mailbox::id.ne(&mailbox.id))
                .exists()
                .await?;
            if taken {
                return Ok(Redirect::back()
                    .with_errors(InvalidInput::new().with("slug", "This mailbox address is already reserved.")));
            }
            slug
        }
        Sometimes::Missing => mailbox.slug.clone(),
    };

    let mut update = mailbox
        .update()
        .slug(&slug)
        .address(Mailbox::normalize_address(&slug, &domain_name));
    if let Sometimes::Present(group) = input.group {
        update = update.group(group);
    }
    if let Sometimes::Present(description) = input.description {
        update = update.description(description);
    }
    if let Sometimes::Present(scope) = input.scope {
        update = update.scope(scope);
    }
    if let Sometimes::Present(team_id) = input.team_id {
        update = update.team_id(team_id);
    }
    if requested_owner.is_some() {
        update = update.user_id(Some(owner_id));
    }
    update.await?;

    Ok(Redirect::back().with_success("Mailbox updated."))
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mailbox: Mailbox,
) -> laravel::Result<Redirect> {
    laravel::abort_unless(mailbox.workspace_id == workspace.id, 404)?;
    user.authorize(MailboxPolicy::delete, &mailbox).await?;

    mailbox::delete_mailbox(mailbox).await?;

    Ok(Redirect::back().with_success("Mailbox deleted."))
}

pub async fn destroy_batch(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Redirect> {
    let input: BulkIds = request.validate().await?;
    input.ensure_exist("mailboxes", &workspace.id).await?;

    let mailboxes = Mailbox::query()
        .filter(Mailbox::id.is_in(&input.ids))
        .order_by(Mailbox::id)
        .get()
        .await?;
    for mailbox in &mailboxes {
        user.authorize(MailboxPolicy::delete, mailbox).await?;
    }

    let count = mailboxes.len();
    db::transaction_with_attempts(3, async |_| {
        for mailbox in &mailboxes {
            mailbox::delete_mailbox(mailbox.clone()).await?;
        }

        Ok(())
    })
    .await?;

    let message = if count == 1 {
        "Mailbox deleted.".to_owned()
    } else {
        format!("{count} mailboxes deleted.")
    };

    Ok(Redirect::back().with_success(message))
}

pub async fn watcher_usages(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mailbox: Mailbox,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_stale(mailbox.stale)?;
    laravel::abort_unless(mailbox.workspace_id == workspace.id, 404)?;
    user.authorize(MailboxPolicy::update, &mailbox).await?;

    let ids = [mailbox.id.clone()];

    Ok(Json(flows_using_mailboxes(&ids).await?))
}
