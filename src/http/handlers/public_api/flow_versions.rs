use std::collections::HashMap;

use laravel::auth::Authenticated;
use laravel::db;
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use super::input::{self, Rule};
use super::{error, resolve_flow, to_json};
use crate::models::{Flow, FlowVersion, User};
use crate::proprietary::policies::FlowPolicy;
use crate::services::data_table::time;
use crate::services::flow::persistence;

#[derive(serde::Deserialize)]
pub struct FlowParams {
    id: String,
}

#[derive(serde::Deserialize)]
pub struct VersionParams {
    id: String,
    version: String,
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<FlowParams>,
) -> laravel::Result<Response> {
    let flow = match authorized(&params.id, &user, false).await? {
        Ok(flow) => flow,
        Err(response) => return Ok(response),
    };

    let versions = FlowVersion::query()
        .filter(FlowVersion::flow_id.eq(&flow.id))
        .order_by(FlowVersion::version.desc())
        .get()
        .await?;
    let publishers = publishers(&versions).await?;

    Ok(Json(json!({
        "flow_id": flow.id,
        "published_version": published_version(&flow).await?,
        "content_updated_at": to_json(flow.content_updated_at.as_ref().or(flow.updated_at.as_ref())),
        "versions": versions
            .iter()
            .map(|version| Value::Object(metadata(version, &publishers)))
            .collect::<Vec<_>>(),
    }))
    .into_response())
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<VersionParams>,
) -> laravel::Result<Response> {
    let number = version_number(&params.version)?;
    let flow = match authorized(&params.id, &user, false).await? {
        Ok(flow) => flow,
        Err(response) => return Ok(response),
    };
    let Some(version) = version(&flow, number).await? else {
        return Ok(error(404, "Flow version not found."));
    };

    let mut data = metadata(&version, &publishers(std::slice::from_ref(&version)).await?);
    data.insert("code".to_owned(), json!(version.code));
    data.insert("nodal_graph".to_owned(), json!(version.nodal_graph));

    Ok(Json(Value::Object(data)).into_response())
}

pub async fn restore(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<VersionParams>,
    request: Request,
) -> laravel::Result<Response> {
    let number = version_number(&params.version)?;
    let flow = match authorized(&params.id, &user, true).await? {
        Ok(flow) => flow,
        Err(response) => return Ok(response),
    };
    let input = input::all(&request);
    input::validate(&input, vec![("content_updated_at", vec![Rule::Required, Rule::String])]).await?;
    let client_timestamp = input::string(&input, "content_updated_at")
        .as_deref()
        .and_then(time::parse)
        .ok_or_else(|| input::invalid("content_updated_at", "The content timestamp is invalid."))?;

    let result = db::transaction_with_attempts(3, async |_| {
        let locked = Flow::query()
            .filter(Flow::workspace_id.eq(&flow.workspace_id))
            .filter(Flow::id.eq(&flow.id))
            .lock_for_update()
            .first()
            .await?;
        let Some(mut locked) = locked else {
            return Ok(None);
        };
        if !user.can(FlowPolicy::update, &locked).await? {
            return Ok(None);
        }
        if locked.source_type != "code" {
            return Err(laravel::abort_with(
                423,
                "Duplicate externally managed flows before restoring a historical version.",
            ));
        }
        let Some(version) = version(&locked, number).await? else {
            return Ok(None);
        };

        let server_timestamp = locked.content_updated_at.or(locked.updated_at);
        if server_timestamp != Some(client_timestamp) {
            return Err(input::invalid(
                "content_updated_at",
                "This flow changed since it was read. Read the latest flow and retry.",
            ));
        }

        let nodal_graph = if version.flow_type == "nodal" {
            json!(version.nodal_graph)
        } else {
            Value::Null
        };
        let changes = Map::from_iter([
            ("code".to_owned(), json!(version.code)),
            ("nodal_graph".to_owned(), nodal_graph),
            ("flow_type".to_owned(), json!(version.flow_type)),
        ]);
        persistence::update(&mut locked, &changes).await?;

        Ok(Some((locked, version)))
    })
    .await?;

    let Some((locked, version)) = result else {
        return Ok(error(404, "Flow or version not found."));
    };
    let restored = Flow::find(locked.id.clone()).await?.unwrap_or(locked);

    Ok(Json(json!({
        "flow_id": restored.id,
        "restored_version": version.version,
        "flow_type": restored.flow_type,
        "is_published": restored.is_published,
        "published_version": published_version(&restored).await?,
        "content_updated_at": to_json(restored.content_updated_at.as_ref().or(restored.updated_at.as_ref())),
    }))
    .into_response())
}

/// The visible flow the user may view, or update with `update`, else the API's 404 / 403.
async fn authorized(id: &str, user: &User, update: bool) -> laravel::Result<Result<Flow, Response>> {
    let Some(flow) = resolve_flow(id, user).await? else {
        return Ok(Err(error(404, "Flow not found.")));
    };
    let allowed = if update {
        user.can(FlowPolicy::update, &flow).await?
    } else {
        user.can(FlowPolicy::view, &flow).await?
    };
    if !allowed {
        return Ok(Err(error(403, "Forbidden.")));
    }

    Ok(Ok(flow))
}

/// The `{version}` route segment, which only matches digits.
fn version_number(segment: &str) -> laravel::Result<i64> {
    let digits = !segment.is_empty() && segment.bytes().all(|byte| byte.is_ascii_digit());
    digits
        .then(|| segment.parse::<i64>().ok())
        .flatten()
        .ok_or_else(|| laravel::abort(404))
}

async fn version(flow: &Flow, number: i64) -> laravel::Result<Option<FlowVersion>> {
    if number < 1 {
        return Ok(None);
    }
    let Ok(number) = i32::try_from(number) else {
        return Ok(None);
    };

    FlowVersion::query()
        .filter(FlowVersion::flow_id.eq(&flow.id))
        .filter(FlowVersion::version.eq(number))
        .first()
        .await
}

async fn published_version(flow: &Flow) -> laravel::Result<Option<i32>> {
    let Some(version_id) = flow.published_version_id else {
        return Ok(None);
    };

    Ok(FlowVersion::find(version_id).await?.map(|version| version.version))
}

async fn publishers(versions: &[FlowVersion]) -> laravel::Result<HashMap<String, String>> {
    let ids: Vec<String> = versions
        .iter()
        .filter_map(|version| version.published_by.clone())
        .collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }

    Ok(User::query()
        .filter(User::id.is_in(ids))
        .get()
        .await?
        .into_iter()
        .map(|publisher| (publisher.id, publisher.name))
        .collect())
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
        ("published_at".to_owned(), to_json(Some(&version.published_at))),
        ("publisher".to_owned(), publisher),
    ])
}
