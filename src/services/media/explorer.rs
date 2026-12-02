use std::collections::HashSet;

use laravel::auth::Authorizable;
use laravel::db::{self, Builder, Condition, Expr, col};
use laravel::inertia::{self, Page, props};
use serde_json::{Value, json};

use crate::config::puppetflow::Puppetflow;
use crate::models::{MediaAsset, MediaFolder, User};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::on_behalf::resolve_owner_or_fallback;
use crate::proprietary::policies::MediaFolderPolicy;
use crate::services::ai::natural_cmp;
use crate::services::explorer::{ExplorerFilters, access, breadcrumb_chain, ownership};
use crate::services::media::{picker, projector, tree};
use crate::services::runs::search::like;
use crate::support::json_column::JsonText;

const PER_PAGE: u64 = 24;

/// The media library page, with the same explorer contract as the flow explorer.
pub async fn render(
    filters: ExplorerFilters,
    tag: &str,
    inspecting_id: &str,
    workspace_id: &str,
    user: &User,
) -> laravel::Result<Page> {
    let context = AuthorizationContext::for_workspace(user, workspace_id).await?;
    let tag = tag.trim();
    let inspecting_id = inspecting_id.trim();
    let team_ids = access::visible_team_ids(&context, workspace_id).await?;
    let workspace_allowed = access::workspace_allowed(&context).await?;
    let search = filters.search.clone();

    let inspecting_asset = if inspecting_id.is_empty() {
        None
    } else {
        let asset = tree::assets(&context)
            .filter(MediaAsset::id.eq(inspecting_id))
            .first()
            .await?;
        Some(asset.ok_or_else(|| laravel::abort(404))?)
    };

    let current_folder = match &filters.folder_id {
        Some(folder_id) => Some(
            MediaFolder::query()
                .filter(MediaFolder::workspace_id.eq(workspace_id))
                .filter(MediaFolder::id.eq(folder_id))
                .first()
                .await?
                .ok_or_else(|| laravel::abort(404))?,
        ),
        None => None,
    };
    if let Some(folder) = &current_folder
        && !user.can(MediaFolderPolicy::view, folder).await?
    {
        return Err(laravel::abort(404));
    }
    let folder_id = current_folder.as_ref().map(|folder| folder.id.clone());

    let mut team_id = current_folder.as_ref().and_then(|folder| folder.team_id.clone());
    if team_id.is_none()
        && filters.is_workspace_view()
        && current_folder.is_none()
        && let Some(requested) = &filters.team_id
    {
        if !team_ids.contains(requested) {
            return Err(laravel::abort(404));
        }
        team_id = Some(requested.clone());
    }

    let mut personal_owner = user.clone();
    if !filters.is_workspace_view() {
        let requested_owner_id = match &current_folder {
            Some(folder) if folder.visibility == "owner" => Some(folder.user_id.clone()),
            _ => filters.owner_id.clone(),
        };
        if let Some(owner_id) = &requested_owner_id
            && !ownership::is_workspace_member(workspace_id, owner_id).await?
        {
            return Err(laravel::abort(404));
        }
        personal_owner = resolve_owner_or_fallback(user, workspace_id, requested_owner_id.as_deref()).await?;
    }

    let mut assets = tree::visible_assets(&context).with(MediaAsset::stored_upload);
    let mut folders = Vec::new();
    if filters.everywhere {
        assets = apply_search(assets, &search)?;
    } else if filters.is_workspace_view() {
        assets = match &team_id {
            Some(team_id) => assets
                .filter(MediaAsset::visibility.eq("team"))
                .filter(MediaAsset::team_id.eq(team_id)),
            None => assets.filter(MediaAsset::visibility.eq("workspace")),
        };
        assets = apply_folder_and_search(assets, folder_id.as_deref(), &search)?;
        folders = workspace_folders(&context, team_id.as_deref(), folder_id.as_deref(), workspace_allowed).await?;
    } else if filters.is_users_view() {
        assets = assets.filter(db::raw!("1 = 0"));
    } else {
        assets = assets
            .filter(MediaAsset::visibility.is_in(access::owner_fallback_visibilities().await?))
            .filter(MediaAsset::user_id.eq(&personal_owner.id));
        assets = apply_folder_and_search(assets, folder_id.as_deref(), &search)?;
        folders = tree::folders(&context)
            .scope(MediaFolder::personal)
            .filter(MediaFolder::user_id.eq(&personal_owner.id))
            .filter(match &folder_id {
                Some(folder_id) => MediaFolder::parent_id.eq(folder_id),
                None => MediaFolder::parent_id.is_null(),
            })
            .get()
            .await?;
    }
    if !tag.is_empty() {
        assets = assets.filter(col("media_assets.tags").json_contains(tag));
    }

    let paginated = assets
        .order_by(MediaAsset::updated_at.desc())
        .paginate(PER_PAGE)
        .await?
        .with_query_string();
    let mut items = projector::full_many(paginated.items(), user).await?.into_iter();
    let paginated = paginated.map(|_| items.next().unwrap_or(Value::Null));

    let tag_suggestions = tag_suggestions(&context).await?;
    let picker_data = picker::data(workspace_id, user).await?;

    let owner_names = tree::owner_names(&folders).await?;
    let folders: Vec<Value> = folders
        .iter()
        .map(|folder| folder.to_explorer_folder(owner_names.get(&folder.user_id).map(String::as_str)))
        .collect();
    let current_owner_name = match &current_folder {
        Some(folder) => {
            User::query()
                .filter(User::id.eq(&folder.user_id))
                .value(User::name)
                .await?
        }
        None => None,
    };
    let current_folder_value = current_folder
        .as_ref()
        .map(|folder| folder.to_explorer_folder(current_owner_name.as_deref()));
    let current_id = folder_id.clone();
    let breadcrumbs = breadcrumb_chain(
        current_folder.clone(),
        |folder: &MediaFolder| {
            let owner_name = (Some(&folder.id) == current_id.as_ref())
                .then_some(current_owner_name.as_deref())
                .flatten();
            folder.to_explorer_folder(owner_name)
        },
        async |folder: &MediaFolder| match &folder.parent_id {
            Some(parent_id) => MediaFolder::query().filter(MediaFolder::id.eq(parent_id)).first().await,
            None => Ok(None),
        },
    )
    .await?;

    let mut filters_payload = filters.to_payload(
        folder_id.as_deref(),
        (personal_owner.id != user.id).then_some(personal_owner.id.as_str()),
        team_id.as_deref(),
    );
    filters_payload["persistent_filters"] = if tag.is_empty() {
        json!([])
    } else {
        json!({ "tag": tag })
    };
    let inspecting_item = match &inspecting_asset {
        Some(asset) => projector::full(asset, user).await?,
        None => Value::Null,
    };

    let mut props = props! {
        "items" => paginated,
        "folders" => folders,
        "currentFolder" => current_folder_value,
        "breadcrumbs" => breadcrumbs,
    };
    for (key, value) in picker_data {
        props.insert(key, value);
    }
    props
        .insert("filters", filters_payload)
        .insert(
            "personalOwner",
            json!({ "id": personal_owner.id, "name": personal_owner.name }),
        )
        .insert("inspectingItem", inspecting_item)
        .insert(
            "maxUploadSize",
            laravel::config().section::<Puppetflow>().media.max_upload_bytes,
        )
        .insert("tagSuggestions", tag_suggestions)
        .insert("activeTag", (!tag.is_empty()).then_some(tag));

    Ok(inertia::render("Media/MediaLibrary/MediaLibrary", props))
}

fn apply_folder_and_search(
    query: Builder<MediaAsset>,
    folder_id: Option<&str>,
    search: &str,
) -> laravel::Result<Builder<MediaAsset>> {
    let query = match folder_id {
        Some(folder_id) => query.filter(MediaAsset::folder_id.eq(folder_id)),
        None if search.is_empty() => query.filter(MediaAsset::folder_id.is_null()),
        None => query,
    };

    apply_search(query, search)
}

fn apply_search(query: Builder<MediaAsset>, search: &str) -> laravel::Result<Builder<MediaAsset>> {
    if search.is_empty() {
        return Ok(query);
    }

    Ok(query.filter(search_condition(search)?))
}

fn search_condition(search: &str) -> laravel::Result<Condition> {
    let driver = db::default_connection()?.driver();
    let pattern = format!("%{search}%");

    Ok(db::any(["name", "original_filename", "description", "id"].map(
        |column| {
            like(
                driver,
                Expr::from(col(format!("media_assets.{column}"))),
                pattern.clone(),
            )
        },
    )))
}

async fn workspace_folders(
    context: &AuthorizationContext,
    team_id: Option<&str>,
    parent_id: Option<&str>,
    workspace_allowed: bool,
) -> laravel::Result<Vec<MediaFolder>> {
    let query = tree::folders(context).filter(match parent_id {
        Some(parent_id) => MediaFolder::parent_id.eq(parent_id),
        None => MediaFolder::parent_id.is_null(),
    });
    if let Some(team_id) = team_id {
        return query
            .filter(MediaFolder::visibility.eq("team"))
            .filter(MediaFolder::team_id.eq(team_id))
            .get()
            .await;
    }
    if !workspace_allowed {
        return Ok(Vec::new());
    }

    query.scope(MediaFolder::workspace_scope).get().await
}

/// Every tag of the visible assets, trimmed, without case-insensitive duplicates, in natural order.
async fn tag_suggestions(context: &AuthorizationContext) -> laravel::Result<Vec<String>> {
    let tag_lists: Vec<JsonText<Option<Value>>> = tree::visible_assets(context)
        .filter(MediaAsset::tags.expr().is_not_null())
        .pluck(MediaAsset::tags)
        .await?;

    let mut seen = HashSet::new();
    let mut tags: Vec<String> = tag_lists
        .into_iter()
        .filter_map(JsonText::into_inner)
        .filter_map(|tags| match tags {
            Value::Array(tags) => Some(tags),
            _ => None,
        })
        .flatten()
        .filter_map(|tag| tag.as_str().map(|tag| tag.trim().to_owned()))
        .filter(|tag| !tag.is_empty())
        .filter(|tag| seen.insert(tag.to_lowercase()))
        .collect();
    tags.sort_by(|left, right| natural_cmp(left, right));

    Ok(tags)
}
