use laravel::axum::http::Uri;
use laravel::http::client;
use laravel::model::update;
use laravel::prelude::*;

use crate::config::puppetflow::Puppetflow;
use crate::dto::library::LibraryBlueprint;
use crate::models::Flow;
use crate::services::flow::persistence;
use crate::services::storage::{filesystem, uploads};

const COLORS: [(&str, &str); 10] = [
    ("green", "#16a34a"),
    ("blue", "#2563eb"),
    ("cyan", "#0891b2"),
    ("purple", "#7c3aed"),
    ("pink", "#db2777"),
    ("red", "#dc2626"),
    ("orange", "#ea580c"),
    ("amber", "#d97706"),
    ("slate", "#475569"),
    ("white", "#ffffff"),
];

const MAX_ICON_BYTES: usize = 2 * 1024 * 1024;

const GITHUB_RAW_HOST: &str = "raw.githubusercontent.com";

const COLOR_ATTRIBUTES: [&str; 2] = ["cover_color", "icon_color"];
const ICON_ATTRIBUTES: [&str; 3] = ["icon_type", "icon_value", "icon_upload_path"];
const REMOVED_ICON_ATTRIBUTES: [&str; 4] = ["icon_type", "icon_value", "icon_color", "icon_upload_path"];

/// Gives an imported flow the blueprint's color and downloads its icon, returning the attributes
/// it assigned in assignment order.
pub async fn apply(flow: &mut Flow, blueprint: &LibraryBlueprint) -> laravel::Result<Vec<&'static str>> {
    let color = resolve_color(&blueprint.color);
    let Some(icon_url) = blueprint.icon_url.as_deref() else {
        remove_icon(flow).await?;
        update!(flow {
            cover_color: Some(color.clone()),
            icon_color: Some(color),
        })
        .await?;

        return Ok([REMOVED_ICON_ATTRIBUTES.as_slice(), COLOR_ATTRIBUTES.as_slice()].concat());
    };

    update!(flow {
        cover_color: Some(color.clone()),
        icon_color: Some(color),
    })
    .await?;

    let url = match icon_url.parse::<Uri>() {
        Ok(url) if is_allowed_icon_url(&url, blueprint) => url,
        _ => {
            tracing::error!("Blueprint icon URL uses an untrusted origin.");
            return Ok(COLOR_ATTRIBUTES.to_vec());
        }
    };

    if let Err(error) = download_icon(flow, &url, icon_url).await {
        tracing::error!(%error, "unable to apply the blueprint icon");
        return Ok(COLOR_ATTRIBUTES.to_vec());
    }

    Ok([COLOR_ATTRIBUTES.as_slice(), ICON_ATTRIBUTES.as_slice()].concat())
}

pub fn resolve_color(color: &str) -> String {
    let normalized = color.to_lowercase();
    let is_hex = normalized.len() == 7
        && normalized.starts_with('#')
        && normalized[1..].bytes().all(|byte| byte.is_ascii_hexdigit());
    if is_hex {
        return normalized;
    }

    COLORS
        .iter()
        .find(|(name, _)| *name == normalized)
        .map_or(COLORS[0].1, |(_, hex)| hex)
        .to_owned()
}

async fn download_icon(flow: &mut Flow, url: &Uri, icon_url: &str) -> laravel::Result<()> {
    let response = client::get(icon_fetch_url(url, icon_url)).timeout(10.seconds()).await?;
    if !response.successful() {
        return Err(laravel::Error::msg(format!(
            "Unable to download blueprint icon ({}).",
            response.status().as_u16()
        )));
    }

    let contents = response.bytes().to_vec();
    if contents.is_empty() || contents.len() > MAX_ICON_BYTES {
        return Err(laravel::Error::msg("Blueprint icon must be between 1 byte and 2 MB."));
    }

    update_icon(flow, contents).await
}

async fn update_icon(flow: &mut Flow, contents: Vec<u8>) -> laravel::Result<()> {
    let (mime_type, extension) = raster_type(&contents).ok_or(uploads::InvalidUpload::RasterImage)?;
    let old_path = flow.icon_upload_path.clone();
    let directory = persistence::icon_upload_dir(flow);
    let filename = format!("{}.{extension}", filesystem::random_hex(20));
    let path = uploads::put(contents, &directory, &filename, Some(mime_type)).await?;

    let updated = update!(flow {
        icon_type: "upload".to_owned(),
        icon_value: None,
        icon_upload_path: Some(path.clone()),
    })
    .await;
    if let Err(error) = updated {
        let persisted = Flow::query()
            .filter(Flow::id.eq(&flow.id))
            .filter(Flow::icon_upload_path.eq(&path))
            .exists()
            .await
            .unwrap_or(true);
        if !persisted && let Err(cleanup) = uploads::delete(&path).await {
            tracing::error!(error = %cleanup, "unable to delete the unused flow icon");
        }

        return Err(error.into());
    }

    if old_path.as_deref() != Some(path.as_str()) {
        delete_file(old_path.as_deref()).await;
    }

    Ok(())
}

async fn remove_icon(flow: &mut Flow) -> laravel::Result<()> {
    let old_path = flow.icon_upload_path.clone();
    update!(flow {
        icon_type: "emoji".to_owned(),
        icon_value: None,
        icon_color: None,
        icon_upload_path: None,
    })
    .await?;
    delete_file(old_path.as_deref()).await;

    Ok(())
}

async fn delete_file(path: Option<&str>) {
    let Some(path) = path else {
        return;
    };
    if let Err(error) = uploads::delete(path).await {
        tracing::error!(%error, "unable to delete the previous flow icon");
    }
}

/// The public API can advertise an origin that is unreachable from a local instance, so public
/// icons are fetched through the configured catalog origin.
fn icon_fetch_url(url: &Uri, icon_url: &str) -> String {
    if url
        .host()
        .is_some_and(|host| host.eq_ignore_ascii_case(GITHUB_RAW_HOST))
    {
        return icon_url.to_owned();
    }

    let config = laravel::config();
    let Ok(catalog) = config.section::<Puppetflow>().blueprints_api_url.parse::<Uri>() else {
        return icon_url.to_owned();
    };
    let (Some(scheme), Some(host)) = (catalog.scheme_str(), catalog.host()) else {
        return icon_url.to_owned();
    };

    let port = catalog.port_u16().map(|port| format!(":{port}")).unwrap_or_default();
    let query = url
        .query()
        .filter(|query| !query.is_empty())
        .map(|query| format!("?{query}"))
        .unwrap_or_default();

    format!("{scheme}://{host}{port}{}{query}", url.path())
}

fn is_allowed_icon_url(url: &Uri, blueprint: &LibraryBlueprint) -> bool {
    if url
        .authority()
        .is_some_and(|authority| authority.as_str().contains('@'))
    {
        return false;
    }

    let scheme = url.scheme_str().unwrap_or_default().to_lowercase();
    let host = url.host().unwrap_or_default().to_lowercase();
    let port = url.port_u16();
    if scheme == "https" && host == GITHUB_RAW_HOST && matches!(port, None | Some(443)) {
        return true;
    }

    let config = laravel::config();
    [
        config.section::<Puppetflow>().blueprints_api_url.as_str(),
        blueprint.source_url.as_str(),
    ]
    .into_iter()
    .filter_map(|trusted| trusted.parse::<Uri>().ok())
    .any(|trusted| {
        scheme == trusted.scheme_str().unwrap_or_default().to_lowercase()
            && host == trusted.host().unwrap_or_default().to_lowercase()
            && port == trusted.port_u16()
    })
}

fn raster_type(contents: &[u8]) -> Option<(&'static str, &'static str)> {
    if contents.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("image/jpeg", "jpg"))
    } else if contents.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("image/png", "png"))
    } else if contents.starts_with(b"GIF87a") || contents.starts_with(b"GIF89a") {
        Some(("image/gif", "gif"))
    } else if contents.len() >= 12 && contents.starts_with(b"RIFF") && &contents[8..12] == b"WEBP" {
        Some(("image/webp", "webp"))
    } else {
        None
    }
}
