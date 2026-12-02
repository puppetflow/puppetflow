// Explicit proprietary scope: the paid shared mailbox-watcher scopes in this file implement paid
// Puppetflow features and are licensed under the Puppetflow Proprietary License.
// See LICENSE_PROPRIETARY.md.

use std::collections::HashMap;

use laravel::db::{self, Condition, col};
use laravel::http::StatusCode;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Rule, Rules, Sometimes, ValidatesRequest};
use serde_json::{Map, Value, json};

use crate::enums::{
    IntegrationCategoryEnum, IntegrationOtherProviderEnum, MailboxWatcherRuleField, MailboxWatcherRuleOperator,
};
use crate::http::CurrentContext;
use crate::models::{Flow, Integration, Mailbox, MailboxDomain, MailboxWatcher, MailboxWatcherRule, User};
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use, shared_view};
use crate::proprietary::authorization::{AuthorizationContext, assignment};
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::policies::{FlowPolicy, MailboxPolicy, MailboxWatcherPolicy};
use crate::proprietary::services::feature_flags;
use crate::services::explorer::ownership;
use crate::services::flow::serialization::{id_name, model};
use crate::support::ids;

const DATES: [&str; 2] = ["created_at", "updated_at"];

#[laravel::input]
pub struct WatcherRule {
    #[validate(required, min_value(0))]
    rule_group: i64,
    // Strings checked by `one_of` rather than enums, so their errors keep the order of the fields.
    #[validate(required, one_of("body", "subject", "to", "from", "has_attachments", "size"))]
    field: String,
    #[validate(
        required,
        one_of("contains", "not_contains", "equals", "greater_than", "less_than", "regex")
    )]
    operator: String,
    #[validate(required)]
    value: String,
}

#[laravel::input]
pub struct StoreWatcher {
    #[validate(required, max_length(100))]
    name: String,
    #[validate(required)]
    mailbox_id: String,
    #[validate(max_length(100))]
    group: Option<String>,
    extract_enabled: Sometimes<bool>,
    #[validate(one_of("regex", "selector"))]
    extract_mode: Sometimes<String>,
    #[validate(max_length(500))]
    extract_expression: Option<String>,
    is_active: Sometimes<bool>,
    #[validate(min_value(1000), max_value(86400000))]
    timeout: Option<i64>,
    scope: Sometimes<String>,
    team_id: Sometimes<Option<String>>,
    #[validate(each)]
    rules: Option<Vec<WatcherRule>>,
}

impl ValidatesRequest for StoreWatcher {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        scope_rule(rules).await
    }
}

#[laravel::input]
pub struct UpdateWatcher {
    #[validate(max_length(100))]
    name: Sometimes<String>,
    mailbox_id: Sometimes<String>,
    #[validate(max_length(100))]
    group: Sometimes<Option<String>>,
    extract_enabled: Sometimes<bool>,
    #[validate(one_of("regex", "selector"))]
    extract_mode: Sometimes<String>,
    #[validate(max_length(500))]
    extract_expression: Sometimes<Option<String>>,
    is_active: Sometimes<bool>,
    #[validate(min_value(1000), max_value(86400000))]
    timeout: Sometimes<Option<i64>>,
    scope: Sometimes<String>,
    team_id: Sometimes<Option<String>>,
    #[validate(exists(User::id))]
    user_id: Sometimes<Option<String>>,
    #[validate(each)]
    rules: Sometimes<Option<Vec<WatcherRule>>>,
}

impl ValidatesRequest for UpdateWatcher {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        scope_rule(rules).await
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct DestroyWatchers {
    #[validate(required, min_items(1), distinct)]
    ids: Vec<String>,
}

async fn scope_rule(rules: Rules) -> laravel::Result<Rules> {
    Ok(rules.field("scope", [Rule::one_of(feature_flags::allowed_scopes("owner").await?)]))
}

pub async fn index(CurrentContext { user, workspace, .. }: CurrentContext, flow: Flow) -> laravel::Result<Json<Value>> {
    authorize_flow(&user, &flow, &workspace.id).await?;
    let context = AuthorizationContext::for_workspace(&user, &flow.workspace_id).await?;

    if !feature_flags::enabled("mailbox_enabled").await? {
        return Ok(Json(json!([])));
    }

    let watchers = watchers_query(&flow)
        .filter(MailboxWatcher::stale.eq(false))
        .filter(MailboxWatcher::mailbox_id.is_in(usable_mailboxes(&flow.workspace_id)))
        .filter(watcher_matches(shared_view(
            &context,
            &watcher_columns().include_unowned(),
        )))
        .get()
        .await?;

    Ok(Json(Value::Array(
        serialize_watchers(&watchers, &flow.workspace_id).await?,
    )))
}

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    request: Request,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;
    authorize_flow(&user, &flow, &workspace.id).await?;

    let input: StoreWatcher = request.validate().await?;
    let team_id = match &input.team_id {
        Sometimes::Present(team_id) => {
            ownership::resolve_workspace_team_id(team_id.as_deref(), &flow.workspace_id).await?
        }
        Sometimes::Missing => None,
    };
    let mailbox_id = workspace_mailbox_id(&input.mailbox_id, &flow.workspace_id).await?;

    let scope = input.scope.present().cloned().unwrap_or_else(|| "owner".to_owned());
    let team_id = if scope == "team" { team_id } else { None };
    assignment::validate(&flow.workspace_id, &user.id, &scope, team_id.as_deref(), None, None).await?;

    let mailbox = usable_mailbox(&mailbox_id, &flow.workspace_id).await?;
    user.authorize(MailboxPolicy::r#use, &mailbox).await?;

    let watcher = create!(MailboxWatcher {
        id: ids::generate(MailboxWatcher::ID_PREFIX),
        flow_id: &flow.id,
        user_id: Some(user.id.clone()),
        name: input.name,
        group: input.group,
        mailbox_id: mailbox_id,
        extract_enabled: input.extract_enabled.present().copied().unwrap_or(false),
        extract_mode: input
            .extract_mode
            .present()
            .cloned()
            .unwrap_or_else(|| "regex".to_owned()),
        extract_expression: input.extract_expression,
        is_active: input.is_active.present().copied().unwrap_or(true),
        timeout: input.timeout.map(timeout),
        scope: scope,
        team_id: team_id,
    })
    .await?;

    if let Some(rules) = &input.rules {
        create_rules(&watcher.id, rules).await?;
    }

    let serialized = created_attributes(serialize_watcher(&watcher, &flow.workspace_id).await?);

    Ok((StatusCode::CREATED, Json(serialized)).into_response())
}

pub async fn update(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    watcher: MailboxWatcher,
    request: Request,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("mailbox_enabled").await?;
    feature_flags::abort_if_stale(watcher.stale)?;
    authorize_flow(&user, &flow, &workspace.id).await?;
    laravel::abort_if(watcher.flow_id != flow.id, 404)?;
    user.authorize(MailboxWatcherPolicy::update, &watcher).await?;

    let input: UpdateWatcher = request.validate().await?;
    let workspace_id = flow.workspace_id.clone();
    let requested_team_id = match input.team_id.present() {
        Some(team_id) => Some(ownership::resolve_workspace_team_id(team_id.as_deref(), &workspace_id).await?),
        None => None,
    };
    let mailbox_id = match input.mailbox_id.present() {
        Some(mailbox_id) => Some(workspace_mailbox_id(mailbox_id, &workspace_id).await?),
        None => None,
    };

    let requested_scope = input.scope.present().cloned();
    let scope_changed = requested_scope.as_ref().is_some_and(|scope| *scope != watcher.scope);
    let team_changed = requested_team_id
        .as_ref()
        .is_some_and(|team_id| *team_id != watcher.team_id);
    if scope_changed || team_changed {
        user.authorize(MailboxWatcherPolicy::manage_scope, &watcher).await?;
    }

    let target_scope = requested_scope.clone().unwrap_or_else(|| watcher.scope.clone());
    let target_team_id = if target_scope == "team" {
        requested_team_id.clone().flatten().or_else(|| watcher.team_id.clone())
    } else {
        None
    };
    let team_id_update = if target_scope == "team" || requested_scope.is_some() || requested_team_id.is_some() {
        Some(target_team_id.clone())
    } else {
        None
    };

    let fallback_owner = watcher.user_id.clone().unwrap_or_else(|| user.id.clone());
    let owner_id = ownership::resolve_owner_id(
        &user,
        &workspace_id,
        &fallback_owner,
        input.user_id.present().and_then(Option::as_deref),
        "user_id",
    )
    .await?;
    if let Some(mailbox_id) = &mailbox_id {
        let mailbox = usable_mailbox(mailbox_id, &workspace_id).await?;
        user.authorize(MailboxPolicy::r#use, &mailbox).await?;
    }

    let watcher_id = watcher.id.clone();
    let assigns_owner = matches!(input.user_id, Sometimes::Present(Some(_)));
    let rules = match &input.rules {
        Sometimes::Present(rules) => Some(rules.as_deref()),
        Sometimes::Missing => None,
    };
    db::transaction(async |_| {
        assignment::validate(
            &workspace_id,
            &owner_id,
            &target_scope,
            target_team_id.as_deref(),
            None,
            None,
        )
        .await?;

        let mut current = watcher.clone();
        let mut update = current.update();
        if let Sometimes::Present(name) = &input.name {
            update = update.name(name.clone());
        }
        if let Some(mailbox_id) = &mailbox_id {
            update = update.mailbox_id(mailbox_id.clone());
        }
        if let Sometimes::Present(group) = &input.group {
            update = update.group(group.clone());
        }
        if let Sometimes::Present(extract_enabled) = input.extract_enabled {
            update = update.extract_enabled(extract_enabled);
        }
        if let Sometimes::Present(extract_mode) = &input.extract_mode {
            update = update.extract_mode(extract_mode.clone());
        }
        if let Sometimes::Present(extract_expression) = &input.extract_expression {
            update = update.extract_expression(extract_expression.clone());
        }
        if let Sometimes::Present(is_active) = input.is_active {
            update = update.is_active(is_active);
        }
        if let Sometimes::Present(value) = input.timeout {
            update = update.timeout(value.map(timeout));
        }
        if let Some(scope) = &requested_scope {
            update = update.scope(scope.clone());
        }
        if let Some(team_id) = &team_id_update {
            update = update.team_id(team_id.clone());
        }
        if assigns_owner {
            update = update.user_id(Some(owner_id.clone()));
        }
        update.await?;

        if let Some(rules) = &rules {
            MailboxWatcherRule::query()
                .filter(MailboxWatcherRule::mailbox_watcher_id.eq(&watcher_id))
                .delete()
                .await?;
            if let Some(rules) = rules {
                create_rules(&watcher_id, rules).await?;
            }
        }

        Ok(())
    })
    .await?;

    let watcher = MailboxWatcher::find(watcher_id)
        .await?
        .ok_or_else(|| laravel::abort(404))?;

    Ok(Json(serialize_watcher(&watcher, &flow.workspace_id).await?))
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    watcher: MailboxWatcher,
) -> laravel::Result<Json<Value>> {
    authorize_flow(&user, &flow, &workspace.id).await?;
    laravel::abort_if(watcher.flow_id != flow.id, 404)?;
    user.authorize(MailboxWatcherPolicy::delete, &watcher).await?;

    watcher.delete().await?;

    Ok(Json(json!({ "message": "Watcher deleted." })))
}

pub async fn destroy_batch(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    Valid(input): Valid<DestroyWatchers>,
) -> laravel::Result<Json<Value>> {
    authorize_flow(&user, &flow, &workspace.id).await?;

    let watchers = MailboxWatcher::query()
        .filter(MailboxWatcher::flow_id.eq(&flow.id))
        .filter(MailboxWatcher::id.is_in(input.ids.clone()))
        .order_by(MailboxWatcher::id.asc())
        .get()
        .await?;
    let mut errors = InvalidInput::new();
    for (index, id) in input.ids.iter().enumerate() {
        if !watchers.iter().any(|watcher| watcher.id == *id) {
            errors = errors.with(format!("ids.{index}"), format!("The selected ids.{index} is invalid."));
        }
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }

    for watcher in &watchers {
        user.authorize(MailboxWatcherPolicy::delete, watcher).await?;
    }

    let count = watchers.len();
    db::transaction_with_attempts(3, async |_| {
        for watcher in &watchers {
            MailboxWatcher::query()
                .filter(MailboxWatcher::id.eq(&watcher.id))
                .delete()
                .await?;
        }
        Ok(())
    })
    .await?;

    Ok(Json(json!({
        "message": if count == 1 { "Watcher deleted.".to_owned() } else { format!("{count} watchers deleted.") },
    })))
}

pub async fn suggestions(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
) -> laravel::Result<Json<Value>> {
    if !feature_flags::enabled("mailbox_enabled").await? {
        return Ok(Json(json!([])));
    }

    authorize_flow(&user, &flow, &workspace.id).await?;
    let context = AuthorizationContext::for_workspace(&user, &flow.workspace_id).await?;

    let mailboxes: HashMap<String, Mailbox> = Mailbox::query()
        .filter(Mailbox::stale.eq(false))
        .filter(Mailbox::domain_id.is_in(active_domains()))
        .filter(shared_use(&context, &SharedColumns::of("mailboxes")))
        .get()
        .await?
        .into_iter()
        .map(|mailbox| (mailbox.id.clone(), mailbox))
        .collect();
    if mailboxes.is_empty() {
        return Ok(Json(json!([])));
    }

    let watchers = watchers_query(&flow)
        .filter(MailboxWatcher::stale.eq(false))
        .filter(MailboxWatcher::is_active.eq(true))
        .filter(MailboxWatcher::mailbox_id.is_in(mailboxes.keys().cloned().collect::<Vec<_>>()))
        .filter(watcher_matches(shared_use(&context, &watcher_columns())))
        .order_by(MailboxWatcher::name.asc())
        .get()
        .await?;

    let team_ids: Vec<String> = watchers
        .iter()
        .filter_map(|watcher| mailboxes.get(&watcher.mailbox_id)?.team_id.clone())
        .collect();
    let teams = team_names(team_ids).await?;

    let suggestions = watchers
        .iter()
        .map(|watcher| {
            let mailbox = mailboxes
                .get(&watcher.mailbox_id)
                .ok_or_else(|| laravel::abort_with(500, "The watcher mailbox is unavailable."))?;
            Ok(json!({
                "id": watcher.id,
                "name": watcher.name,
                "address": mailbox.address,
                "scope": mailbox.scope,
                "team_name": mailbox.team_id.as_ref().and_then(|id| teams.get(id)),
            }))
        })
        .collect::<laravel::Result<Vec<Value>>>()?;

    Ok(Json(Value::Array(suggestions)))
}

pub async fn setup_status(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
) -> laravel::Result<Json<Value>> {
    if !feature_flags::enabled("mailbox_enabled").await? {
        return Ok(Json(json!({
            "has_mailbox_integration": false,
            "has_mailbox": false,
        })));
    }

    authorize_flow(&user, &flow, &workspace.id).await?;
    let context = AuthorizationContext::for_workspace(&user, &flow.workspace_id).await?;

    let has_mailbox_integration = Integration::query()
        .filter(Integration::workspace_id.eq(&flow.workspace_id))
        .filter(Integration::category.eq(IntegrationCategoryEnum::Other))
        .filter(Integration::provider.eq(IntegrationOtherProviderEnum::Mailbox.value()))
        .filter(Integration::is_active.eq(true))
        .filter(Integration::stale.eq(false))
        .filter(shared_use(&context, &SharedColumns::of("integrations")))
        .exists()
        .await?;
    let has_mailbox = Mailbox::query()
        .filter(Mailbox::workspace_id.eq(&flow.workspace_id))
        .filter(Mailbox::is_active.eq(true))
        .filter(Mailbox::stale.eq(false))
        .filter(Mailbox::domain_id.is_in(active_domains()))
        .filter(shared_use(&context, &SharedColumns::of("mailboxes")))
        .exists()
        .await?;

    Ok(Json(json!({
        "has_mailbox_integration": has_mailbox_integration,
        "has_mailbox": has_mailbox,
    })))
}

/// The watchers of the flow whose mailbox and team belong to the flow's workspace.
fn watchers_query(flow: &Flow) -> db::Builder<MailboxWatcher> {
    let workspace_mailboxes = db::table("mailboxes")
        .select(["mailboxes.id"])
        .filter(col("mailboxes.workspace_id").eq(flow.workspace_id.as_str()));
    let workspace_teams = db::table("workspace_teams")
        .select(["workspace_teams.id"])
        .filter(col("workspace_teams.workspace_id").eq(flow.workspace_id.as_str()));

    MailboxWatcher::query()
        .filter(MailboxWatcher::flow_id.eq(&flow.id))
        .filter(col("mailbox_watchers.mailbox_id").is_in(workspace_mailboxes))
        .filter(col("mailbox_watchers.scope").ne("team") | col("mailbox_watchers.team_id").is_in(workspace_teams))
}

fn watcher_columns() -> SharedColumns {
    SharedColumns::of("mailbox_watchers")
        .workspace("flows.workspace_id")
        .owner("mailbox_watchers.user_id")
        .scope("mailbox_watchers.scope")
        .team("mailbox_watchers.team_id")
}

/// The watchers matching `condition`, which may read the columns of their flow.
fn watcher_matches(condition: Condition) -> Condition {
    col("mailbox_watchers.id").is_in(
        db::table("mailbox_watchers")
            .select(["mailbox_watchers.id"])
            .join("flows", col("flows.id").eq(col("mailbox_watchers.flow_id")))
            .filter(condition),
    )
}

/// The mailboxes that aren't stale, in a domain that isn't stale.
fn usable_mailboxes(workspace_id: &str) -> db::Builder {
    db::table("mailboxes")
        .select(["mailboxes.id"])
        .filter(col("mailboxes.workspace_id").eq(workspace_id))
        .filter(col("mailboxes.stale").eq(false))
        .filter(col("mailboxes.domain_id").is_in(active_domains()))
}

fn active_domains() -> db::Builder {
    db::table("mailbox_domains")
        .select(["mailbox_domains.id"])
        .filter(col("mailbox_domains.stale").eq(false))
}

async fn workspace_mailbox_id(mailbox_id: &str, workspace_id: &str) -> laravel::Result<String> {
    Mailbox::query()
        .filter(Mailbox::workspace_id.eq(workspace_id))
        .filter(Mailbox::id.eq(mailbox_id))
        .value(Mailbox::id)
        .await?
        .ok_or_else(|| laravel::abort(404))
}

async fn usable_mailbox(mailbox_id: &str, workspace_id: &str) -> laravel::Result<Mailbox> {
    Mailbox::query()
        .filter(Mailbox::id.eq(mailbox_id))
        .filter(Mailbox::workspace_id.eq(workspace_id))
        .filter(Mailbox::stale.eq(false))
        .filter(Mailbox::domain_id.is_in(active_domains()))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(404))
}

async fn create_rules(watcher_id: &str, rules: &[WatcherRule]) -> laravel::Result<()> {
    for rule in rules {
        let field: MailboxWatcherRuleField = rule.field.parse()?;
        let operator: MailboxWatcherRuleOperator = rule.operator.parse()?;
        create!(MailboxWatcherRule {
            mailbox_watcher_id: watcher_id,
            rule_group: i32::try_from(rule.rule_group).unwrap_or(i32::MAX),
            field: field,
            operator: operator,
            value: &rule.value,
        })
        .await?;
    }

    Ok(())
}

fn timeout(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

async fn authorize_flow(user: &User, flow: &Flow, workspace_id: &str) -> laravel::Result<()> {
    laravel::abort_if(flow.workspace_id != workspace_id, 404)?;
    user.authorize(FlowPolicy::view, flow).await
}

async fn team_names(mut team_ids: Vec<String>) -> laravel::Result<HashMap<String, String>> {
    team_ids.sort();
    team_ids.dedup();
    if team_ids.is_empty() {
        return Ok(HashMap::new());
    }

    Ok(WorkspaceTeam::query()
        .filter(WorkspaceTeam::id.is_in(team_ids))
        .get()
        .await?
        .into_iter()
        .map(|team| (team.id, team.name))
        .collect())
}

/// A freshly created watcher as Eloquent returns it: the attributes in the order they were filled,
/// then the keys set on insert, without the columns left to their database default.
fn created_attributes(serialized: Value) -> Value {
    const FILLED: [&str; 15] = [
        "user_id",
        "name",
        "group",
        "mailbox_id",
        "extract_enabled",
        "extract_mode",
        "extract_expression",
        "is_active",
        "timeout",
        "scope",
        "team_id",
        "flow_id",
        "id",
        "updated_at",
        "created_at",
    ];
    let Value::Object(mut attributes) = serialized else {
        return serialized;
    };
    let mut ordered = Map::new();
    for key in FILLED {
        if let Some(value) = attributes.shift_remove(key) {
            ordered.insert(key.to_owned(), value);
        }
    }
    attributes.shift_remove("stale");
    ordered.extend(attributes);

    Value::Object(ordered)
}

async fn serialize_watcher(watcher: &MailboxWatcher, workspace_id: &str) -> laravel::Result<Value> {
    Ok(serialize_watchers(std::slice::from_ref(watcher), workspace_id)
        .await?
        .pop()
        .unwrap_or(Value::Null))
}

/// Watchers with their rules, mailbox and domain, owner and team, and the owner's workspace role.
async fn serialize_watchers(watchers: &[MailboxWatcher], workspace_id: &str) -> laravel::Result<Vec<Value>> {
    if watchers.is_empty() {
        return Ok(Vec::new());
    }

    let watcher_ids: Vec<&str> = watchers.iter().map(|watcher| watcher.id.as_str()).collect();
    let mut rules: HashMap<String, Vec<Value>> = HashMap::new();
    for rule in MailboxWatcherRule::query()
        .filter(MailboxWatcherRule::mailbox_watcher_id.is_in(watcher_ids))
        .order_by(MailboxWatcherRule::id.asc())
        .get()
        .await?
    {
        rules
            .entry(rule.mailbox_watcher_id.clone())
            .or_default()
            .push(Value::Object(model(&rule, &["watcher"], &["created_at"])));
    }

    let mailbox_ids: Vec<&str> = watchers.iter().map(|watcher| watcher.mailbox_id.as_str()).collect();
    let mailboxes: Vec<Mailbox> = Mailbox::query().filter(Mailbox::id.is_in(mailbox_ids)).get().await?;
    let domain_ids: Vec<i64> = mailboxes.iter().map(|mailbox| mailbox.domain_id).collect();
    let domains: HashMap<i64, MailboxDomain> = if domain_ids.is_empty() {
        HashMap::new()
    } else {
        MailboxDomain::query()
            .filter(MailboxDomain::id.is_in(domain_ids))
            .get()
            .await?
            .into_iter()
            .map(|domain| (domain.id, domain))
            .collect()
    };
    let mailboxes: HashMap<String, Value> = mailboxes
        .iter()
        .map(|mailbox| {
            let mut attributes = model(mailbox, &["user", "workspace", "team", "domain"], &DATES);
            attributes.insert(
                "domain".to_owned(),
                domains.get(&mailbox.domain_id).map_or(Value::Null, |domain| {
                    Value::Object(model(domain, &["workspace", "integration"], &DATES))
                }),
            );
            (mailbox.id.clone(), Value::Object(attributes))
        })
        .collect();

    let mut user_ids: Vec<String> = watchers.iter().filter_map(|watcher| watcher.user_id.clone()).collect();
    user_ids.sort();
    user_ids.dedup();
    let users: HashMap<String, String> = if user_ids.is_empty() {
        HashMap::new()
    } else {
        User::query()
            .filter(User::id.is_in(user_ids.clone()))
            .get()
            .await?
            .into_iter()
            .map(|user| (user.id, user.name))
            .collect()
    };
    let teams = team_names(watchers.iter().filter_map(|watcher| watcher.team_id.clone()).collect()).await?;
    let has_owners = user_ids.iter().any(|id| !id.is_empty());
    let roles = ownership::owner_workspace_roles(workspace_id, user_ids).await?;

    Ok(watchers
        .iter()
        .map(|watcher| {
            let mut attributes: Map<String, Value> = model(watcher, &["flow", "user", "team", "mailbox"], &DATES);
            if has_owners {
                attributes.insert(
                    "owner_workspace_role".to_owned(),
                    json!(ownership::role_of(&roles, watcher.user_id.as_deref())),
                );
            }
            attributes.insert(
                "rules".to_owned(),
                Value::Array(rules.remove(&watcher.id).unwrap_or_default()),
            );
            attributes.insert(
                "mailbox".to_owned(),
                mailboxes.get(&watcher.mailbox_id).cloned().unwrap_or(Value::Null),
            );
            attributes.insert(
                "user".to_owned(),
                watcher
                    .user_id
                    .as_ref()
                    .and_then(|id| {
                        users
                            .get(id)
                            .map(|name| json!({ "id": id, "name": name, "icon_url": null }))
                    })
                    .unwrap_or(Value::Null),
            );
            attributes.insert(
                "team".to_owned(),
                watcher
                    .team_id
                    .as_ref()
                    .and_then(|id| teams.get(id).map(|name| id_name(id, name)))
                    .unwrap_or(Value::Null),
            );
            Value::Object(attributes)
        })
        .collect())
}
