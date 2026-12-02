use laravel::auth::Authorizable;
use laravel::db;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use crate::config::puppetflow::Puppetflow;
use crate::models::{Flow, User};
use crate::proprietary::policies::FlowPolicy;
use crate::services::flow::attributes::{self, Field};
use crate::services::flow::{creation, persistence};

const SETTINGS: [&str; 4] = ["finally_enabled", "queue_index", "proxy_mode", "workspace_proxy_id"];

/// Updates a flow's run settings (finally step, queue, proxy), as MCP and the public API change them.
pub async fn update(flow: &Flow, actor: &User, attributes: &Map<String, Value>) -> laravel::Result<Flow> {
    actor.authorize(FlowPolicy::update, flow).await?;

    let queues = laravel::config().section::<Puppetflow>().queues_counter;
    let validated = attributes::validate(
        attributes,
        &[
            Field::boolean("finally_enabled").sometimes(),
            Field::integer("queue_index").sometimes().nullable().min(1).max(queues),
            Field::any("proxy_mode")
                .sometimes()
                .one_of(["none", "auto", "specific"]),
            Field::integer("workspace_proxy_id").sometimes().nullable(),
        ],
    )?;
    let mut settings: Map<String, Value> = validated
        .into_iter()
        .filter(|(key, _)| SETTINGS.contains(&key.as_str()))
        .collect();
    if settings.is_empty() {
        return Err(InvalidInput::new()
            .with("settings", "Provide at least one flow setting to update.")
            .into());
    }

    let workspace_id = flow.workspace_id.clone();
    let flow_id = flow.id.clone();
    let actor = actor.clone();
    db::transaction(async move |_| {
        let mut locked = Flow::query()
            .filter(Flow::workspace_id.eq(&workspace_id))
            .filter(Flow::id.eq(&flow_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        actor.authorize(FlowPolicy::update, &locked).await?;

        if settings.contains_key("proxy_mode") || settings.contains_key("workspace_proxy_id") {
            let proxy_mode = settings
                .get("proxy_mode")
                .map(persistence::text)
                .unwrap_or_else(|| locked.proxy_mode.clone());
            let proxy_id = match settings.get("workspace_proxy_id") {
                Some(value) => value.as_i64(),
                None => locked.workspace_proxy_id,
            };
            if proxy_mode != "specific" {
                settings.insert("workspace_proxy_id".to_owned(), Value::Null);
            } else {
                let Some(proxy_id) = proxy_id else {
                    return Err(InvalidInput::new()
                        .with("workspace_proxy_id", "Select a proxy when proxy_mode is specific.")
                        .into());
                };
                creation::ensure_proxy_usable(&actor, &locked.workspace_id, Some(&json!(proxy_id))).await?;
                settings.insert("workspace_proxy_id".to_owned(), json!(proxy_id));
            }
        }

        persistence::update(&mut locked, &settings).await?;

        Ok(locked.fresh().await?.unwrap_or(locked))
    })
    .await
}
