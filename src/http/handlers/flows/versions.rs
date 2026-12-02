use std::collections::HashMap;

use laravel::db;
use laravel::prelude::*;
use laravel::validation::Sometimes;
use serde_json::{Map, Value, json};

use crate::http::CurrentContext;
use crate::http::handlers::flows::shared::{ensure_current, ensure_in_workspace};
use crate::models::{Flow, FlowVersion, User};
use crate::proprietary::policies::FlowPolicy;
use crate::services::flow::persistence;
use crate::services::flow::serialization::date;

#[laravel::input]
#[validate(authenticated)]
pub struct Restore {
    client_updated_at: Sometimes<Option<String>>,
}

pub async fn index(CurrentContext { user, workspace, .. }: CurrentContext, flow: Flow) -> laravel::Result<Json<Value>> {
    ensure_in_workspace(&flow, &workspace.id)?;
    user.authorize(FlowPolicy::view, &flow).await?;

    let versions = FlowVersion::query()
        .filter(FlowVersion::flow_id.eq(&flow.id))
        .order_by(FlowVersion::version.desc())
        .get()
        .await?;
    let publisher_ids: Vec<String> = versions
        .iter()
        .filter_map(|version| version.published_by.clone())
        .collect();
    let publishers: HashMap<String, String> = User::query()
        .filter(User::id.is_in(&publisher_ids))
        .get()
        .await?
        .into_iter()
        .map(|publisher| (publisher.id, publisher.name))
        .collect();
    let versions: Vec<Value> = versions
        .iter()
        .map(|version| Value::Object(metadata(version, &publishers)))
        .collect();

    Ok(Json(json!({
        "current_version_id": flow.published_version_id,
        "versions": versions,
    })))
}

pub async fn show(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    flow_version: FlowVersion,
) -> laravel::Result<Json<Value>> {
    ensure_in_workspace(&flow, &workspace.id)?;
    user.authorize(FlowPolicy::view, &flow).await?;
    ensure_belongs(&flow, &flow_version)?;

    let mut version = metadata(&flow_version, &publisher_of(&flow_version).await?);
    version.insert("code".to_owned(), json!(flow_version.code));
    version.insert("nodal_graph".to_owned(), json!(flow_version.nodal_graph));

    Ok(Json(Value::Object(version)))
}

pub async fn restore(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    flow_version: FlowVersion,
    request: Request,
) -> laravel::Result<Json<Value>> {
    ensure_in_workspace(&flow, &workspace.id)?;
    user.authorize(FlowPolicy::update, &flow).await?;
    ensure_belongs(&flow, &flow_version)?;
    if flow.source_type != "code" {
        return Err(laravel::abort_with(
            423,
            "Duplicate externally managed flows before restoring a historical version.",
        ));
    }
    let input: Restore = request.validate().await?;
    let client_updated_at = input.client_updated_at.present().cloned().flatten();

    let flow = db::transaction_with_attempts(3, async |_| {
        let mut locked = Flow::query()
            .filter(Flow::id.eq(&flow.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        ensure_current(
            client_updated_at.as_deref(),
            &locked,
            "The draft was updated by someone else. Reload the flow before restoring a version.",
        )?;
        let nodal_graph = if flow_version.flow_type == "nodal" {
            json!(flow_version.nodal_graph)
        } else {
            Value::Null
        };
        let changes = Map::from_iter([
            ("code".to_owned(), json!(flow_version.code)),
            ("nodal_graph".to_owned(), nodal_graph),
            ("flow_type".to_owned(), json!(flow_version.flow_type)),
        ]);
        persistence::update(&mut locked, &changes).await?;

        Ok(locked.fresh().await?.unwrap_or(locked))
    })
    .await?;

    Ok(Json(json!({
        "restored_version": flow_version.version,
        "content_updated_at": date(flow.content_updated_at.as_ref()),
    })))
}

pub async fn publish(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    flow_version: FlowVersion,
) -> laravel::Result<Json<Value>> {
    ensure_in_workspace(&flow, &workspace.id)?;
    user.authorize(FlowPolicy::update, &flow).await?;
    ensure_belongs(&flow, &flow_version)?;

    db::transaction_with_attempts(3, async |_| {
        let mut locked = Flow::query()
            .filter(Flow::id.eq(&flow.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        locked
            .update()
            .published_version_id(flow_version.id)
            .is_published(true)
            .await?;

        Ok(())
    })
    .await?;

    Ok(Json(json!({
        "is_published": true,
        "published_version_id": flow_version.id,
        "published_version": flow_version.version,
    })))
}

fn ensure_belongs(flow: &Flow, version: &FlowVersion) -> laravel::Result<()> {
    laravel::abort_if(version.flow_id != flow.id, 404)
}

async fn publisher_of(version: &FlowVersion) -> laravel::Result<HashMap<String, String>> {
    let Some(publisher_id) = &version.published_by else {
        return Ok(HashMap::new());
    };

    Ok(User::query()
        .filter(User::id.eq(publisher_id))
        .first()
        .await?
        .map(|publisher| HashMap::from([(publisher.id, publisher.name)]))
        .unwrap_or_default())
}

fn metadata(version: &FlowVersion, publishers: &HashMap<String, String>) -> Map<String, Value> {
    let publisher = version
        .published_by
        .as_ref()
        .and_then(|id| publishers.get(id).map(|name| json!({ "id": id, "name": name })))
        .unwrap_or(Value::Null);

    Map::from_iter([
        ("id".to_owned(), json!(version.id)),
        ("version".to_owned(), json!(version.version)),
        ("flow_type".to_owned(), json!(version.flow_type)),
        ("published_at".to_owned(), date(Some(&version.published_at))),
        ("publisher".to_owned(), publisher),
    ])
}
