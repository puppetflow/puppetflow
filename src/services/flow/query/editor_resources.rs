use std::collections::{HashMap, HashSet};

use laravel::db::{self, Condition, col};
use serde_json::{Map, Value, json};

use crate::enums::IntegrationCategoryEnum;
use crate::models::{
    AiModel, Flow, FlowAction, FlowTrigger, FlowUserInput, Integration, Mailbox, MailboxDomain, MailboxWatcher,
    MailboxWatcherRule, NotificationChannel, User, UserVariable,
};
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use, shared_view};
use crate::proprietary::authorization::{AuthorizationContext, scope};
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::services::feature_flags;
use crate::services::flow::query::owner_roles;
use crate::services::flow::serialization::{self, id_name};

const DATES: [&str; 3] = ["created_at", "updated_at", "last_triggered_at"];

/// The triggers, actions, mailbox watchers and usable resources of the flow editor page, keyed by
/// prop name.
pub async fn get(
    flow: &Flow,
    user: &User,
    context: &AuthorizationContext,
    team_ids: &[String],
    can_edit: bool,
) -> laravel::Result<Map<String, Value>> {
    let teams_enabled = feature_flags::teams_enabled().await?;
    let mailbox_enabled = feature_flags::enabled("mailbox_enabled").await?;

    let my_triggers = FlowTrigger::query()
        .filter(FlowTrigger::flow_id.eq(&flow.id))
        .filter(FlowTrigger::user_id.eq(&user.id))
        .with(FlowTrigger::team)
        .order_by(db::raw!("COALESCE(\"group\", '')"))
        .order_by(FlowTrigger::label)
        .get()
        .await?;
    let my_actions = FlowAction::query()
        .filter(FlowAction::flow_id.eq(&flow.id))
        .filter(FlowAction::user_id.eq(&user.id))
        .with(FlowAction::team)
        .order_by(db::raw!("COALESCE(\"group\", '')"))
        .order_by(FlowAction::label)
        .get()
        .await?;

    let others = if can_edit {
        if context.is_instance_admin() {
            None
        } else {
            Some(col("scope").ne("owner"))
        }
    } else {
        Some(shared_children(team_ids).await?)
    };
    let mut other_triggers_query = FlowTrigger::query()
        .filter(FlowTrigger::flow_id.eq(&flow.id))
        .filter(FlowTrigger::user_id.ne(&user.id));
    let mut other_actions_query = FlowAction::query()
        .filter(FlowAction::flow_id.eq(&flow.id))
        .filter(FlowAction::user_id.ne(&user.id));
    if let Some(condition) = others {
        other_triggers_query = other_triggers_query.filter(condition.clone());
        other_actions_query = other_actions_query.filter(condition);
    }
    let other_triggers = other_triggers_query
        .with((FlowTrigger::user, FlowTrigger::team))
        .get()
        .await?;
    let other_actions = other_actions_query
        .with((FlowAction::user, FlowAction::team))
        .get()
        .await?;

    let mut my_triggers_json: Vec<Value> = my_triggers
        .iter()
        .map(|trigger| trigger_json(trigger, flow, context, false))
        .collect();
    let mut other_triggers_json: Vec<Value> = other_triggers
        .iter()
        .map(|trigger| trigger_json(trigger, flow, context, true))
        .collect();
    let mut my_actions_json: Vec<Value> = my_actions
        .iter()
        .map(|action| action_json(action, flow, context, false))
        .collect();
    let mut other_actions_json: Vec<Value> = other_actions
        .iter()
        .map(|action| action_json(action, flow, context, true))
        .collect();
    for items in [
        &mut my_triggers_json,
        &mut other_triggers_json,
        &mut my_actions_json,
        &mut other_actions_json,
    ] {
        owner_roles::project_models(&flow.workspace_id, items, "user_id").await?;
    }

    let repositories = if feature_flags::enabled("vcs_enabled").await? {
        Integration::query()
            .filter(Integration::category.eq(IntegrationCategoryEnum::Repository))
            .filter(Integration::is_active.eq(true))
            .filter(Integration::stale.eq(false))
            .filter(shared_use(context, &SharedColumns::of("integrations")))
            .with(Integration::team)
            .order_by(Integration::name)
            .get()
            .await?
            .into_iter()
            .filter(|integration| integration.provider_status() == Some("connected"))
            .map(|integration| integration_with_team(&integration))
            .collect()
    } else {
        Vec::new()
    };

    let mut watchers = if mailbox_enabled {
        mailbox_watchers(flow, context).await?
    } else {
        Vec::new()
    };
    owner_roles::project_models(&flow.workspace_id, &mut watchers, "user_id").await?;

    let mut by_category: HashMap<&'static str, Vec<Value>> = HashMap::new();
    let mut enabled_categories = Vec::new();
    for (category, flag) in [
        (IntegrationCategoryEnum::Vault, "vaults_enabled"),
        (IntegrationCategoryEnum::Ai, "ai_enabled"),
        (IntegrationCategoryEnum::Messenger, "messenger_enabled"),
    ] {
        if feature_flags::enabled(flag).await? {
            enabled_categories.push(category);
        }
    }
    if !enabled_categories.is_empty() {
        let integrations = Integration::query()
            .filter(Integration::is_active.eq(true))
            .filter(Integration::stale.eq(false))
            .filter(Integration::category.is_in(enabled_categories))
            .filter(shared_use(context, &SharedColumns::of("integrations")))
            .get()
            .await?;
        for integration in integrations {
            by_category
                .entry(integration.category.value())
                .or_default()
                .push(integration_summary(&integration));
        }
    }

    let mailbox_integrations = if mailbox_enabled {
        Integration::query()
            .filter(Integration::category.eq(IntegrationCategoryEnum::Other))
            .filter(Integration::provider.eq("mailbox"))
            .filter(Integration::is_active.eq(true))
            .filter(Integration::stale.eq(false))
            .filter(shared_use(context, &SharedColumns::of("integrations")))
            .with(Integration::team)
            .get()
            .await?
            .iter()
            .map(integration_with_team)
            .collect()
    } else {
        Vec::new()
    };

    let mailbox_domains: Vec<Value> = if mailbox_enabled {
        MailboxDomain::query()
            .filter(MailboxDomain::workspace_id.eq(&flow.workspace_id))
            .filter(MailboxDomain::is_verified.eq(true))
            .filter(MailboxDomain::is_active.eq(true))
            .filter(MailboxDomain::stale.eq(false))
            .order_by(MailboxDomain::name)
            .get()
            .await?
            .iter()
            .map(|domain| json!({ "id": domain.id, "name": domain.name }))
            .collect()
    } else {
        Vec::new()
    };

    let mailboxes: Vec<Value> = if mailbox_enabled {
        let mailboxes = Mailbox::query()
            .filter(Mailbox::is_active.eq(true))
            .filter(Mailbox::stale.eq(false))
            .filter(active_domain())
            .filter(shared_use(context, &SharedColumns::of("mailboxes")))
            .get()
            .await?;
        let domain_ids: Vec<i64> = mailboxes.iter().map(|mailbox| mailbox.domain_id).collect();
        let domain_names: HashMap<i64, String> = if domain_ids.is_empty() {
            HashMap::new()
        } else {
            MailboxDomain::query()
                .filter(MailboxDomain::id.is_in(domain_ids))
                .get()
                .await?
                .into_iter()
                .map(|domain| (domain.id, domain.name))
                .collect()
        };
        mailboxes
            .iter()
            .map(|mailbox| {
                json!({
                    "id": mailbox.id,
                    "slug": mailbox.slug,
                    "domain_id": mailbox.domain_id,
                    "domain": domain_names
                        .get(&mailbox.domain_id)
                        .map(|name| json!({ "id": mailbox.domain_id, "name": name })),
                })
            })
            .collect()
    } else {
        Vec::new()
    };

    let variables_enabled = feature_flags::enabled("variables_enabled").await?;
    let variable_groups = if variables_enabled {
        sorted_unique(
            UserVariable::query()
                .filter(UserVariable::stale.eq(false))
                .filter(shared_view(context, &SharedColumns::of("user_variables")))
                .filter(UserVariable::group.is_not_null())
                .distinct()
                .pluck(UserVariable::group)
                .await?
                .into_iter()
                .flatten(),
        )
    } else {
        Vec::new()
    };
    let ai_model_groups = sorted_unique(
        AiModel::query()
            .filter(AiModel::stale.eq(false))
            .filter(shared_view(context, &SharedColumns::of("ai_models")))
            .filter(AiModel::group.is_not_null())
            .distinct()
            .pluck(AiModel::group)
            .await?
            .into_iter()
            .flatten(),
    );
    let channel_groups = sorted_unique(
        NotificationChannel::query()
            .filter(NotificationChannel::stale.eq(false))
            .filter(shared_view(context, &SharedColumns::of("notification_channels")))
            .filter(NotificationChannel::group.is_not_null())
            .distinct()
            .pluck(NotificationChannel::group)
            .await?
            .into_iter()
            .flatten(),
    );
    let mailbox_groups = sorted_unique(
        Mailbox::query()
            .filter(Mailbox::workspace_id.eq(&flow.workspace_id))
            .filter(Mailbox::stale.eq(false))
            .filter(Mailbox::group.is_not_null())
            .distinct()
            .pluck(Mailbox::group)
            .await?
            .into_iter()
            .flatten(),
    );

    let teams: Vec<Value> = if teams_enabled {
        WorkspaceTeam::query()
            .filter(WorkspaceTeam::workspace_id.eq(&flow.workspace_id))
            .order_by(WorkspaceTeam::name)
            .get()
            .await?
            .iter()
            .map(|team| id_name(&team.id, &team.name))
            .collect()
    } else {
        Vec::new()
    };

    let my_manual_input = FlowUserInput::query()
        .filter(FlowUserInput::flow_id.eq(&flow.id))
        .filter(FlowUserInput::user_id.eq(&user.id))
        .first()
        .await?
        .and_then(|input| input.input.into_inner())
        .unwrap_or(Value::Null);

    let trigger_groups = groups_of(&my_triggers_json);
    let action_groups = groups_of(&my_actions_json);
    let watcher_groups = groups_of(&watchers);

    let mut props = Map::new();
    props.insert("myManualInput".to_owned(), my_manual_input);
    props.insert("myTriggers".to_owned(), Value::Array(my_triggers_json));
    props.insert("myActions".to_owned(), Value::Array(my_actions_json));
    props.insert("triggerGroups".to_owned(), json!(trigger_groups));
    props.insert("actionGroups".to_owned(), json!(action_groups));
    props.insert("otherTriggers".to_owned(), Value::Array(other_triggers_json));
    props.insert("otherActions".to_owned(), Value::Array(other_actions_json));
    props.insert("teams".to_owned(), Value::Array(teams));
    props.insert("variableGroups".to_owned(), json!(variable_groups));
    for (prop, category) in [
        ("vaultIntegrations", IntegrationCategoryEnum::Vault),
        ("aiIntegrations", IntegrationCategoryEnum::Ai),
        ("messengerIntegrations", IntegrationCategoryEnum::Messenger),
    ] {
        props.insert(
            prop.to_owned(),
            Value::Array(by_category.remove(category.value()).unwrap_or_default()),
        );
    }
    props.insert("mailboxIntegrations".to_owned(), Value::Array(mailbox_integrations));
    props.insert("mailboxDomains".to_owned(), Value::Array(mailbox_domains));
    props.insert("aiModelGroups".to_owned(), json!(ai_model_groups));
    props.insert("channelGroups".to_owned(), json!(channel_groups));
    props.insert("mailboxGroups".to_owned(), json!(mailbox_groups));
    props.insert("repositoryIntegrations".to_owned(), Value::Array(repositories));
    props.insert("mailboxWatchers".to_owned(), Value::Array(watchers));
    props.insert("watcherGroups".to_owned(), json!(watcher_groups));
    props.insert("mailboxes".to_owned(), Value::Array(mailboxes));

    Ok(props)
}

/// Children shared with the workspace or one of the user's teams, for viewers who can't edit.
async fn shared_children(team_ids: &[String]) -> laravel::Result<Condition> {
    let mut shared = vec![Condition::from(db::raw!("1 = 0"))];
    if feature_flags::workspace_sharing_enabled().await? {
        shared.push(col("scope").eq("workspace"));
    }
    if feature_flags::teams_enabled().await? {
        shared.push(col("scope").eq("team") & col("team_id").is_in(team_ids.to_vec()));
    }

    Ok(db::any(shared))
}

fn active_domain() -> Condition {
    db::exists(
        db::table("mailbox_domains")
            .filter(col("mailbox_domains.id").eq(col("mailboxes.domain_id")))
            .filter(col("mailbox_domains.stale").eq(false)),
    )
}

/// Viewers who may also update a child see its configuration.
fn can_configure(context: &AuthorizationContext, flow: &Flow, owner: &str, scope: &str, team: Option<&str>) -> bool {
    scope::can_view(context, &flow.workspace_id, Some(owner), scope, team)
        && scope::can_manage(context, &flow.workspace_id, Some(owner))
}

fn trigger_json(trigger: &FlowTrigger, flow: &Flow, context: &AuthorizationContext, with_user: bool) -> Value {
    let mut array = serialization::model(trigger, &["flow", "user", "team"], &DATES);
    if can_configure(
        context,
        flow,
        &trigger.user_id,
        &trigger.scope,
        trigger.team_id.as_deref(),
    ) {
        crate::support::json::insert_after(
            &mut array,
            "input_template",
            "config",
            trigger.config.as_ref().cloned().unwrap_or(Value::Null),
        );
        crate::support::json::insert_after(&mut array, "is_public", "token", json!(trigger.token));
        array.insert(
            "endpoint_url".to_owned(),
            json!(laravel::url::to(&format!(
                "/api/trigger/{}",
                trigger.token.as_deref().unwrap_or_default()
            ))),
        );
    }
    if with_user {
        array.insert(
            "user".to_owned(),
            trigger
                .user
                .try_loaded()
                .map_or(Value::Null, |user| id_name(&user.id, &user.name)),
        );
    }
    array.insert(
        "team".to_owned(),
        team_json(trigger.team.try_loaded().and_then(Option::as_ref)),
    );

    Value::Object(array)
}

fn action_json(action: &FlowAction, flow: &Flow, context: &AuthorizationContext, with_user: bool) -> Value {
    let mut array = serialization::model(action, &["flow", "user", "team"], &DATES);
    if can_configure(context, flow, &action.user_id, &action.scope, action.team_id.as_deref()) {
        crate::support::json::insert_after(
            &mut array,
            "label",
            "config",
            action.config.as_deref().cloned().unwrap_or(Value::Null),
        );
    }
    if with_user {
        array.insert(
            "user".to_owned(),
            action
                .user
                .try_loaded()
                .map_or(Value::Null, |user| id_name(&user.id, &user.name)),
        );
    }
    array.insert(
        "team".to_owned(),
        team_json(action.team.try_loaded().and_then(Option::as_ref)),
    );

    Value::Object(array)
}

fn team_json(team: Option<&WorkspaceTeam>) -> Value {
    team.map_or(Value::Null, |team| id_name(&team.id, &team.name))
}

/// The watchers of the flow the user may view, with their rules, mailbox and domain.
async fn mailbox_watchers(flow: &Flow, context: &AuthorizationContext) -> laravel::Result<Vec<Value>> {
    let watchers = MailboxWatcher::query()
        .filter(MailboxWatcher::flow_id.eq(&flow.id))
        .filter(MailboxWatcher::stale.eq(false))
        .filter(db::exists(
            db::table("mailboxes")
                .filter(col("mailboxes.id").eq(col("mailbox_watchers.mailbox_id")))
                .filter(col("mailboxes.stale").eq(false))
                .filter(active_domain()),
        ))
        .filter(
            col("mailbox_watchers.flow_id").is_in(
                db::table("flows").select(["flows.id"]).filter(shared_view(
                    context,
                    &SharedColumns::of("mailbox_watchers")
                        .workspace("flows.workspace_id")
                        .include_unowned(),
                )),
            ),
        )
        .with((MailboxWatcher::mailbox, MailboxWatcher::user, MailboxWatcher::team))
        .order_by(db::raw!("COALESCE(mailbox_watchers.\"group\", '')"))
        .order_by(MailboxWatcher::name)
        .get()
        .await?;
    if watchers.is_empty() {
        return Ok(Vec::new());
    }

    let watcher_ids: Vec<String> = watchers.iter().map(|watcher| watcher.id.clone()).collect();
    let mut rules: HashMap<String, Vec<Value>> = HashMap::new();
    for rule in MailboxWatcherRule::query()
        .filter(MailboxWatcherRule::mailbox_watcher_id.is_in(watcher_ids))
        .order_by(MailboxWatcherRule::id)
        .get()
        .await?
    {
        rules
            .entry(rule.mailbox_watcher_id.clone())
            .or_default()
            .push(Value::Object(serialization::model(
                &rule,
                &["watcher"],
                &["created_at"],
            )));
    }

    let domain_ids: Vec<i64> = watchers
        .iter()
        .filter_map(|watcher| watcher.mailbox.try_loaded().map(|mailbox| mailbox.domain_id))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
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

    Ok(watchers
        .iter()
        .map(|watcher| {
            let mut array = serialization::model(
                watcher,
                &["flow", "user", "team", "mailbox"],
                &["created_at", "updated_at"],
            );
            array.insert(
                "rules".to_owned(),
                Value::Array(rules.remove(&watcher.id).unwrap_or_default()),
            );
            array.insert(
                "mailbox".to_owned(),
                watcher.mailbox.try_loaded().map_or(Value::Null, |mailbox| {
                    let mut mailbox_array = serialization::model(
                        mailbox,
                        &["user", "workspace", "team", "domain"],
                        &["created_at", "updated_at"],
                    );
                    mailbox_array.insert(
                        "domain".to_owned(),
                        domains.get(&mailbox.domain_id).map_or(Value::Null, |domain| {
                            Value::Object(serialization::model(
                                domain,
                                &["workspace", "integration"],
                                &["created_at", "updated_at"],
                            ))
                        }),
                    );
                    Value::Object(mailbox_array)
                }),
            );
            array.insert(
                "user".to_owned(),
                watcher
                    .user
                    .try_loaded()
                    .and_then(Option::as_ref)
                    .map_or(Value::Null, |user| id_name(&user.id, &user.name)),
            );
            array.insert(
                "team".to_owned(),
                team_json(watcher.team.try_loaded().and_then(Option::as_ref)),
            );

            Value::Object(array)
        })
        .collect())
}

/// An integration loaded with `team:id`.
fn integration_with_team(integration: &Integration) -> Value {
    let mut array = integration.to_array();
    array.insert(
        "team".to_owned(),
        integration
            .team
            .try_loaded()
            .and_then(Option::as_ref)
            .map_or(Value::Null, |team| json!({ "id": team.id })),
    );

    Value::Object(array)
}

/// An integration loaded with only `id`, `provider` and `name`: its appended attributes see no
/// config nor webhook ID.
fn integration_summary(integration: &Integration) -> Value {
    let mut bare = integration.clone();
    bare.config = None;
    bare.webhook_id = None;

    json!({
        "id": integration.id,
        "provider": integration.provider,
        "name": integration.name,
        "provider_status": bare.provider_status(),
        "provider_external_url": bare.provider_external_url(),
        "webhook_url": bare.webhook_url(),
        "is_readonly": bare.is_readonly(),
    })
}

fn groups_of(items: &[Value]) -> Vec<String> {
    sorted_unique(
        items
            .iter()
            .filter_map(|item| item.get("group").and_then(Value::as_str))
            .filter(|group| !group.is_empty() && *group != "0")
            .map(str::to_owned),
    )
}

fn sorted_unique(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut values: Vec<String> = values.into_iter().collect();
    values.sort();
    values.dedup();

    values
}
