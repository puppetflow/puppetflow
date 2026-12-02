// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;
use std::sync::LazyLock;

use indexmap::IndexMap;
use laravel::db;
use laravel::http::client;
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Str;
use regex::Regex;
use serde_json::{Map, Value, json};
use sha1::{Digest, Sha1};

use crate::dto::library::{
    LibraryBlueprint, LibraryCatalog, LibraryChildItem, LibraryDataTable, LibraryFlowItem, LibraryInputDefinition,
    LibraryManifest, LibraryMetadata, LibraryNodalGraph, LibrarySnippetItem, LibraryStats,
};
use crate::models::User;
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use, shared_view};
use crate::proprietary::models::PrivateLibrary;
use crate::proprietary::services::feature_flags;
use crate::services::flow::nodal_compiler;
use crate::services::library::{external_client, input_schemas, snippet_references};
use crate::services::snippet;
use crate::services::storage::filesystem::{self, StorageDisk};
use crate::support::coerce;
use crate::support::json_column::JsonText;

const CACHE_DIR: &str = "library-cache";

const MANIFEST: &str = "library-cache/manifest.json";

const RAW_CACHE_DIR: &str = "library-cache/raw";

const CACHE_TTL: i64 = 3600;

const CACHE_VERSION: i64 = 11;

static METADATA_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:blueprints/)?([^/]+)/metadata\.json$").expect("valid regex"));

static CHILD_PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:blueprints/)?([^/]+)/(flows|snippets)/([^/]+)\.(js|json)$").expect("valid regex")
});

static GITHUB_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"github\.com[:/]([^/]+)/([^/]+?)(?:\.git)?(?:/tree/(.+))?/?$").expect("valid regex"));

static CHILD_CATALOG_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(private:\d+:)?(?:flow|snippet):([^:]+):[^:]+$").expect("valid regex"));

static LINE_BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\r\n|[\n\x0B\x0C\r]").expect("valid regex"));

static TITLE_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^//(?-u:\s)*@(?i:(title|description))(?-u:\s)+(.+)$").expect("valid regex"));

static PARAM_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^//(?-u:\s)*@(?i:param)(?-u:\s)+(.+)$").expect("valid regex"));

static DATA_TABLE_TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^//(?-u:\s)*@(?i:resource)(?-u:\s)+(?i:data-table)(?-u:\s)+(.+)$").expect("valid regex")
});

static PARAM_TYPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\{[^}]+\}(?-u:\s)*").expect("valid regex"));

static IDENTIFIER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([a-zA-Z_$][a-zA-Z0-9_$]*)").expect("valid regex"));

static INPUT_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-zA-Z_$][a-zA-Z0-9_$]*\n?$").expect("valid regex"));

/// The catalogue listing filters; private libraries are merged in when both a workspace and a
/// user are given.
#[derive(Clone, Copy, Debug, Default)]
pub struct CatalogFilters<'a> {
    pub kind: Option<&'a str>,
    pub search: Option<&'a str>,
    pub category: Option<&'a str>,
    pub sort: Option<&'a str>,
    pub refresh: bool,
    pub identity_hash: Option<&'a str>,
    pub workspace_id: Option<&'a str>,
    pub user_id: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LibraryChild {
    Flow(LibraryFlowItem),
    Snippet(LibrarySnippetItem),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    View,
    Use,
}

struct TreeEntry {
    path: String,
    kind: String,
    sha: Option<String>,
}

#[derive(Default)]
struct SourceMetadata {
    title: Option<String>,
    description: Option<String>,
    args: Option<String>,
    default_inputs: Option<Value>,
    input_definitions: Option<Vec<LibraryInputDefinition>>,
    data_tables: Option<Value>,
}

pub async fn items(filters: CatalogFilters<'_>) -> laravel::Result<LibraryCatalog> {
    let manifest = manifest_with_private(filters.refresh, filters.workspace_id, filters.user_id, Access::View).await?;
    let cached_at = manifest.cached_at;
    let mut base_items = manifest.items;

    if let Some(kind) = filled_option(filters.kind) {
        base_items.retain(|item| {
            if kind == "flow" {
                !item.flows.is_empty()
            } else {
                !item.snippets.is_empty()
            }
        });
    }

    if let Some(search) = filled_option(filters.search) {
        let needle = search.to_lowercase();
        base_items.retain(|item| {
            [
                item.label.as_str(),
                item.title.as_str(),
                item.description.as_deref().unwrap_or_default(),
                item.namespace.as_str(),
                item.category.as_deref().unwrap_or_default(),
            ]
            .join(" ")
            .to_lowercase()
            .contains(&needle)
        });
    }

    let items: Vec<LibraryBlueprint> = match filled_option(filters.category) {
        Some(category) => base_items
            .iter()
            .filter(|item| item.category.as_deref() == Some(category))
            .cloned()
            .collect(),
        None => base_items.clone(),
    };

    let mut items = with_stats(items, filters.identity_hash).await;
    match filters.sort.unwrap_or("popular") {
        "liked" => items.sort_by(|a, b| b.stats.upvotes_count.cmp(&a.stats.upvotes_count)),
        "newest" => items.sort_by(|a, b| {
            b.source_sha
                .as_deref()
                .unwrap_or_default()
                .cmp(a.source_sha.as_deref().unwrap_or_default())
        }),
        _ => items.sort_by(|a, b| b.stats.downloads_count.cmp(&a.stats.downloads_count)),
    }

    let mut category_counts: IndexMap<String, i64> = IndexMap::new();
    for item in &base_items {
        let category = item.category.clone().unwrap_or_else(|| "Uncategorized".to_owned());
        *category_counts.entry(category).or_insert(0) += 1;
    }

    let mut categories: Vec<String> = Vec::new();
    for category in base_items.iter().filter_map(|item| item.category.as_deref()) {
        if filled(category) && !categories.iter().any(|known| known == category) {
            categories.push(category.to_owned());
        }
    }
    categories.sort();

    Ok(LibraryCatalog {
        items,
        categories,
        category_counts,
        total_count: base_items.len() as i64,
        cached_at,
    })
}

/// A blueprint by namespace or catalog key, with its flows' and snippets' code loaded. Retries on
/// a refreshed public catalogue when nothing matches.
pub async fn find_blueprint(
    namespace: &str,
    refresh: bool,
    workspace_id: Option<&str>,
    user_id: Option<&str>,
) -> laravel::Result<Option<LibraryBlueprint>> {
    let manifest = manifest_with_private(refresh, workspace_id, user_id, Access::Use).await?;
    let mut blueprint = find_in_manifest(manifest, namespace);

    if blueprint.is_none() && !refresh {
        let manifest = manifest_with_private(true, workspace_id, user_id, Access::Use).await?;
        blueprint = find_in_manifest(manifest, namespace);
    }

    match blueprint {
        Some(blueprint) => Ok(Some(with_blueprint_code(blueprint).await?)),
        None => Ok(None),
    }
}

pub async fn find_child(
    kind: &str,
    namespace: &str,
    reference: &str,
    refresh: bool,
    workspace_id: Option<&str>,
    user_id: Option<&str>,
    catalog_key: Option<&str>,
) -> laravel::Result<Option<LibraryChild>> {
    let catalog_key = filled_option(catalog_key);
    let lookup = catalog_key.map_or_else(|| namespace.to_owned(), blueprint_key_from_catalog_key);
    let mut blueprint = find_blueprint(&lookup, refresh, workspace_id, user_id).await?;
    if blueprint.is_none() && catalog_key.is_some() {
        blueprint = find_blueprint(namespace, refresh, workspace_id, user_id).await?;
    }

    let Some(blueprint) = blueprint else {
        return Ok(None);
    };

    Ok(if kind == "flow" {
        blueprint
            .flows
            .into_iter()
            .find(|item| item.item.reference == reference)
            .map(LibraryChild::Flow)
    } else {
        blueprint
            .snippets
            .into_iter()
            .find(|item| item.item.reference == reference)
            .map(LibraryChild::Snippet)
    })
}

pub async fn find_parent_blueprint(
    namespace: &str,
    catalog_key: Option<&str>,
    workspace_id: Option<&str>,
    user_id: Option<&str>,
) -> laravel::Result<Option<LibraryBlueprint>> {
    let lookup = filled_option(catalog_key).map_or_else(|| namespace.to_owned(), blueprint_key_from_catalog_key);

    find_blueprint(&lookup, false, workspace_id, user_id).await
}

/// Rebuilds a private library's manifest from its GitHub repository, recording the failure
/// message on the library when it can't.
pub async fn refresh_private_library(mut library: PrivateLibrary) -> laravel::Result<PrivateLibrary> {
    if !private_repositories_enabled().await? {
        return Err(laravel::abort(404));
    }

    if let Err(error) = refresh_from_github(&mut library).await {
        update!(library {
            last_error: Some(error.to_string()),
        })
        .await?;

        return Err(error);
    }

    Ok(PrivateLibrary::find(library.id).await?.unwrap_or(library))
}

pub async fn private_repositories_enabled() -> laravel::Result<bool> {
    feature_flags::enabled("private_libraries_enabled").await
}

async fn refresh_from_github(library: &mut PrivateLibrary) -> laravel::Result<()> {
    let (repo, url_branch) = github_repo_from_url(&library.url)?;
    let branch = if filled(&library.branch) {
        library.branch.clone()
    } else {
        url_branch
            .filter(|branch| filled(branch))
            .unwrap_or_else(|| "main".to_owned())
    };
    let branch = coerce::trim(&branch).to_owned();
    let manifest = build_private_manifest(&repo, &branch, library).await?;
    let manifest_branch = manifest.branch.clone().unwrap_or(branch);
    let manifest = serde_json::to_value(&manifest)?;

    library
        .update_values(db::values! {
            repo: Some(repo),
            branch: manifest_branch,
            manifest: JsonText(Some(manifest)),
            cached_at: Some(laravel::now().timestamp()),
            last_error: None::<String>,
        })
        .await?;

    Ok(())
}

async fn manifest_with_private(
    refresh: bool,
    workspace_id: Option<&str>,
    user_id: Option<&str>,
    access: Access,
) -> laravel::Result<LibraryManifest> {
    let mut manifest = manifest(refresh).await;
    manifest
        .items
        .extend(private_items(workspace_id, user_id, access).await?);

    Ok(manifest)
}

async fn manifest(refresh: bool) -> LibraryManifest {
    if !refresh && let Some(manifest) = stored_manifest().await.filter(is_fresh) {
        return manifest;
    }

    match refresh_manifest().await {
        Ok(manifest) => manifest,
        Err(_) => stored_manifest()
            .await
            .filter(is_public_current_version)
            .unwrap_or_else(LibraryManifest::empty),
    }
}

async fn stored_manifest() -> Option<LibraryManifest> {
    let contents = local_disk().ok()?.get_if_exists(MANIFEST).await.ok()??;

    Some(decode_manifest(&String::from_utf8_lossy(&contents)))
}

fn is_fresh(manifest: &LibraryManifest) -> bool {
    if !is_public_current_version(manifest) {
        return false;
    }
    let cached_at = manifest
        .cached_at
        .as_deref()
        .and_then(|cached_at| cached_at.parse::<laravel::time::Timestamp>().ok())
        .map_or(0, |cached_at| cached_at.as_second());

    cached_at > 0 && laravel::now().timestamp().as_second() - cached_at < CACHE_TTL
}

fn is_public_current_version(manifest: &LibraryManifest) -> bool {
    manifest.version == Some(CACHE_VERSION) && manifest.source_kind.as_deref() == Some("public")
}

async fn refresh_manifest() -> laravel::Result<LibraryManifest> {
    let payload = external_client::catalog()
        .await
        .filter(|payload| coerce::get(payload, "items").is_some_and(coerce::is_array))
        .ok_or_else(|| laravel::Error::msg("Unable to fetch the landing blueprints catalog."))?;

    let manifest = LibraryManifest::from_array(&json!({
        "version": CACHE_VERSION,
        "external_version": coerce::get_str(&payload, "version"),
        "cached_at": iso8601_now(),
        "source_kind": "public",
        "items": coerce::get(&payload, "items"),
    }));
    local_disk()?
        .put(MANIFEST, serde_json::to_string_pretty(&manifest)?)
        .await?;

    Ok(manifest)
}

fn decode_manifest(contents: &str) -> LibraryManifest {
    if contents.is_empty() {
        return LibraryManifest::empty();
    }

    match serde_json::from_str::<Value>(contents) {
        Ok(decoded) if coerce::get(&decoded, "items").is_some_and(coerce::is_array) => {
            LibraryManifest::from_array(&decoded)
        }
        _ => LibraryManifest::empty(),
    }
}

async fn private_items(
    workspace_id: Option<&str>,
    user_id: Option<&str>,
    access: Access,
) -> laravel::Result<Vec<LibraryBlueprint>> {
    if !private_repositories_enabled().await? {
        return Ok(Vec::new());
    }
    let (Some(workspace_id), Some(user_id)) = (filled_option(workspace_id), filled_option(user_id)) else {
        return Ok(Vec::new());
    };
    let Some(user) = User::find(user_id.to_owned()).await? else {
        return Ok(Vec::new());
    };

    let context = AuthorizationContext::for_workspace(&user, workspace_id).await?;
    let columns = SharedColumns::of("private_libraries").scope("visibility");
    let visible = match access {
        Access::View => shared_view(&context, &columns),
        Access::Use => shared_use(&context, &columns),
    };
    let libraries = PrivateLibrary::query()
        .filter(PrivateLibrary::stale.eq(false))
        .filter(PrivateLibrary::manifest.expr().is_not_null())
        .filter(visible)
        .get()
        .await?;

    Ok(libraries
        .iter()
        .filter_map(|library| library.manifest.as_ref())
        .filter(|manifest| coerce::is_array(manifest))
        .flat_map(|manifest| LibraryManifest::from_array(manifest).items)
        .collect())
}

async fn build_private_manifest(
    repo: &str,
    branch: &str,
    library: &PrivateLibrary,
) -> laravel::Result<LibraryManifest> {
    let mut branch = branch.to_owned();
    let mut tree_response = github_tree(repo, &branch).await?;

    if tree_response.status().as_u16() == 404 {
        let repository = client::get(format!("https://api.github.com/repos/{repo}"))
            .timeout(12.seconds())
            .await?;
        let default_branch = if repository.successful() {
            repository
                .json::<Value>()
                .ok()
                .and_then(|repository| coerce::get_str(&repository, "default_branch").map(str::to_owned))
        } else {
            None
        };

        if let Some(default_branch) = default_branch.filter(|default| !default.is_empty() && *default != branch) {
            branch = default_branch;
            tree_response = github_tree(repo, &branch).await?;
        }
    }

    let tree = if tree_response.successful() {
        tree_entries(&tree_response.json::<Value>().unwrap_or(Value::Null))
    } else {
        match archive_tree(repo, &branch).await? {
            Some((archive_branch, tree)) => {
                branch = archive_branch;
                tree
            }
            None => {
                let status = tree_response.status().as_u16();
                let message = tree_response
                    .json::<Value>()
                    .ok()
                    .and_then(|body| coerce::get_str(&body, "message").map(str::to_owned))
                    .filter(|message| !message.is_empty());
                let reason = match message {
                    Some(message) => format!(" GitHub responded with {status}: {message}"),
                    None => format!(" GitHub responded with {status}."),
                };

                return Err(laravel::Error::msg(format!(
                    "Unable to fetch the library GitHub tree.{reason}"
                )));
            }
        }
    };

    let disk = local_disk()?;
    let blobs: Vec<&TreeEntry> = tree.iter().filter(|entry| entry.kind == "blob").collect();
    let mut metadata_by_service: IndexMap<String, LibraryMetadata> = IndexMap::new();
    let mut base_path_by_service: HashMap<String, String> = HashMap::new();
    let mut source_sha_by_service: HashMap<String, String> = HashMap::new();

    for entry in &blobs {
        let Some(captures) = METADATA_PATH.captures(&entry.path) else {
            continue;
        };
        let service = captures[1].to_owned();
        let raw = fetch_raw_cached(&disk, repo, &branch, &entry.path, entry.sha.as_deref()).await?;
        let values = raw
            .as_deref()
            .filter(|raw| filled(raw))
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .filter(coerce::is_array)
            .unwrap_or_else(|| Value::Array(Vec::new()));

        metadata_by_service.insert(service.clone(), LibraryMetadata::from_array(values));
        base_path_by_service.insert(service.clone(), entry.path.replace("/metadata.json", ""));
        source_sha_by_service.insert(
            service,
            entry
                .sha
                .clone()
                .unwrap_or_else(|| sha1_hex(&format!("{}{}", entry.path, raw.unwrap_or_default()))),
        );
    }

    let mut blueprints: IndexMap<String, LibraryBlueprint> = IndexMap::new();
    for (service, metadata) in &metadata_by_service {
        let namespace = metadata.namespace.clone().unwrap_or_else(|| service.clone());
        let base_path = base_path_by_service
            .get(service)
            .cloned()
            .unwrap_or_else(|| service.clone());
        blueprints.insert(
            namespace,
            blueprint_item(
                repo,
                &branch,
                service,
                metadata.clone(),
                &base_path,
                source_sha_by_service.get(service).cloned(),
                library,
            ),
        );
    }

    for entry in &blobs {
        let Some(captures) = CHILD_PATH.captures(&entry.path) else {
            continue;
        };
        let service = captures[1].to_owned();
        let is_flow = &captures[2] == "flows";
        let file = captures[3].to_owned();
        let extension = captures[4].to_owned();
        let metadata = metadata_by_service
            .get(&service)
            .cloned()
            .unwrap_or_else(|| LibraryMetadata::from_array(Value::Array(Vec::new())));
        let base_path = base_path_by_service
            .get(&service)
            .cloned()
            .unwrap_or_else(|| service.clone());
        let namespace = metadata.namespace.clone().unwrap_or_else(|| service.clone());

        let cached = match entry.sha.as_deref().filter(|sha| filled(sha)) {
            Some(sha) => disk.get_if_exists(&code_cache_path(sha, &extension)).await?,
            None => None,
        };
        let code = match cached {
            Some(contents) => String::from_utf8_lossy(&contents).into_owned(),
            None => fetch_raw_cached(&disk, repo, &branch, &entry.path, entry.sha.as_deref())
                .await?
                .unwrap_or_default(),
        };
        if !is_flow && extension == "json" && nodal_graph_from_json(&code).is_none() {
            continue;
        }
        let sha = entry
            .sha
            .clone()
            .unwrap_or_else(|| sha1_hex(&format!("{}{code}", entry.path)));
        let cache_path = code_cache_path(&sha, &extension);

        if !disk.exists(&cache_path).await? {
            disk.put(&cache_path, code.clone()).await?;
        }

        if !blueprints.contains_key(&namespace) {
            blueprints.insert(
                namespace.clone(),
                blueprint_item(
                    repo,
                    &branch,
                    &service,
                    metadata.clone(),
                    &base_path,
                    source_sha_by_service.get(&service).cloned(),
                    library,
                ),
            );
        }

        let code_metadata = metadata_from_source(&code, &extension);
        let kind = if is_flow { "flow" } else { "snippet" };
        let child = LibraryChildItem {
            key: catalog_key(&format!("{kind}:{namespace}:{file}"), library),
            namespace: namespace.clone(),
            reference: file.clone(),
            label: code_metadata.title.clone().unwrap_or_else(|| file.headline()),
            description: code_metadata
                .description
                .clone()
                .or_else(|| metadata.description.clone()),
            category: metadata.category.clone(),
            source_path: entry.path.clone(),
            source_sha: sha.clone(),
            source_url: format!("https://github.com/{repo}/blob/{branch}/{}", entry.path),
            cache_path,
            source_kind: "private".to_owned(),
            private_library_id: Some(library.id),
            code: None,
        };

        let blueprint = blueprints.get_mut(&namespace).expect("blueprint registered above");
        if is_flow {
            blueprint.flows.push(LibraryFlowItem {
                item: child,
                flow_type: if extension == "json" { "nodal" } else { "code" }.to_owned(),
                nodal_graph: None,
                default_inputs: code_metadata.default_inputs.unwrap_or_else(empty_array),
                input_definitions: code_metadata.input_definitions.unwrap_or_default(),
                data_tables: LibraryDataTable::normalize(&code_metadata.data_tables.unwrap_or(Value::Null)),
            });
        } else {
            blueprint.snippets.push(LibrarySnippetItem {
                item: child,
                args: code_metadata.args.unwrap_or_default(),
                snippet_type: if extension == "json" { "nodal" } else { "code" }.to_owned(),
                nodal_graph: None,
            });
        }
        let current_sha = blueprint.source_sha.clone().unwrap_or_default();
        blueprint.source_sha = Some(sha1_hex(&format!("{current_sha}{sha}")));
    }

    Ok(LibraryManifest {
        version: Some(CACHE_VERSION),
        external_version: None,
        cached_at: Some(iso8601_now()),
        repo: Some(repo.to_owned()),
        branch: Some(branch),
        source_kind: Some("private".to_owned()),
        private_library_id: Some(library.id),
        items: blueprints.into_values().collect(),
    })
}

async fn github_tree(repo: &str, branch: &str) -> laravel::Result<client::Response> {
    Ok(
        client::get(format!("https://api.github.com/repos/{repo}/git/trees/{branch}"))
            .query([("recursive", 1)])
            .timeout(12.seconds())
            .await?,
    )
}

fn tree_entries(body: &Value) -> Vec<TreeEntry> {
    coerce::get(body, "tree")
        .and_then(coerce::array_values)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|entry| {
            Some(TreeEntry {
                path: coerce::get_str(entry, "path")?.to_owned(),
                kind: coerce::get_str(entry, "type")?.to_owned(),
                sha: coerce::get_str(entry, "sha").map(str::to_owned),
            })
        })
        .collect()
}

/// Lists the repository from its zip archive when the GitHub API refuses the tree request.
async fn archive_tree(repo: &str, branch: &str) -> laravel::Result<Option<(String, Vec<TreeEntry>)>> {
    let mut candidates = vec![branch.to_owned()];
    if branch != "HEAD" {
        candidates.push("HEAD".to_owned());
    }

    for candidate in candidates {
        let response = client::get(format!("https://codeload.github.com/{repo}/zip/{candidate}"))
            .timeout(30.seconds())
            .await?;
        if !response.successful() {
            continue;
        }
        let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(response.bytes().clone())) else {
            continue;
        };

        let mut tree = Vec::new();
        for index in 0..archive.len() {
            let Ok(file) = archive.by_index_raw(index) else {
                continue;
            };
            let Ok(name) = file.name().map(|name| name.into_owned()) else {
                continue;
            };
            if name.ends_with('/') {
                continue;
            }
            let Some(separator) = name.find('/') else {
                continue;
            };
            if separator == name.len() - 1 {
                continue;
            }

            let path = name[separator + 1..].to_owned();
            let sha = sha1_hex(&format!("{path}:{}:{}", file.crc32(), file.size()));
            tree.push(TreeEntry {
                path,
                kind: "blob".to_owned(),
                sha: Some(sha),
            });
        }

        return Ok(Some((candidate, tree)));
    }

    Ok(None)
}

fn blueprint_item(
    repo: &str,
    branch: &str,
    service: &str,
    metadata: LibraryMetadata,
    base_path: &str,
    source_sha: Option<String>,
    library: &PrivateLibrary,
) -> LibraryBlueprint {
    let namespace = metadata.namespace.clone().unwrap_or_else(|| service.to_owned());
    let title = metadata.title.clone().unwrap_or_else(|| {
        if filled(&library.label) {
            library.label.clone()
        } else {
            namespace.headline()
        }
    });

    LibraryBlueprint {
        key: catalog_key(&format!("blueprint:{namespace}"), library),
        reference: service.to_owned(),
        label: title.clone(),
        title,
        description: metadata.description.clone().or_else(|| library.description.clone()),
        category: library
            .group
            .clone()
            .filter(|group| filled(group))
            .or_else(|| metadata.category.clone()),
        color: metadata.color.clone().unwrap_or_else(|| "green".to_owned()),
        icon_url: icon_url(repo, branch, base_path, &metadata),
        source_path: base_path.to_owned(),
        source_sha,
        source_url: format!("https://github.com/{repo}/tree/{branch}/{base_path}"),
        source_kind: "private".to_owned(),
        private_library_id: Some(library.id),
        private_library_label: Some(library.label.clone()),
        namespace,
        metadata,
        flows: Vec::new(),
        snippets: Vec::new(),
        stats: LibraryStats::empty(),
    }
}

fn icon_url(repo: &str, branch: &str, base_path: &str, metadata: &LibraryMetadata) -> Option<String> {
    let icon = metadata.icon.as_deref().unwrap_or("icon.png");
    if icon.is_empty() {
        return None;
    }

    Some(format!(
        "https://raw.githubusercontent.com/{repo}/{branch}/{base_path}/{icon}"
    ))
}

async fn fetch_raw(repo: &str, branch: &str, path: &str) -> laravel::Result<Option<String>> {
    let response = client::get(format!("https://raw.githubusercontent.com/{repo}/{branch}/{path}"))
        .timeout(10.seconds())
        .await?;

    Ok(response.successful().then(|| response.text().into_owned()))
}

async fn fetch_raw_cached(
    disk: &StorageDisk,
    repo: &str,
    branch: &str,
    path: &str,
    sha: Option<&str>,
) -> laravel::Result<Option<String>> {
    let cache_path = sha
        .filter(|sha| filled(sha))
        .map(|sha| format!("{RAW_CACHE_DIR}/{sha}.txt"));

    if let Some(cache_path) = &cache_path
        && let Some(contents) = disk.get_if_exists(cache_path).await?
    {
        return Ok(Some(String::from_utf8_lossy(&contents).into_owned()));
    }

    let raw = fetch_raw(repo, branch, path).await?;
    if let (Some(raw), Some(cache_path)) = (&raw, &cache_path) {
        disk.put(cache_path, raw.clone()).await?;
    }

    Ok(raw)
}

fn github_repo_from_url(url: &str) -> laravel::Result<(String, Option<String>)> {
    let captures = GITHUB_URL
        .captures(url)
        .ok_or_else(|| laravel::Error::msg("Invalid library GitHub repository URL."))?;

    Ok((
        format!("{}/{}", &captures[1], &captures[2]),
        captures
            .get(3)
            .map(|branch| branch.as_str().trim_matches('/').to_owned()),
    ))
}

fn catalog_key(base_key: &str, library: &PrivateLibrary) -> String {
    format!("private:{}:{base_key}", library.id)
}

fn blueprint_key_from_catalog_key(catalog_key: &str) -> String {
    match CHILD_CATALOG_KEY.captures(catalog_key) {
        Some(captures) => format!(
            "{}blueprint:{}",
            captures.get(1).map_or("", |prefix| prefix.as_str()),
            &captures[2]
        ),
        None => catalog_key.to_owned(),
    }
}

fn metadata_from_source(source: &str, extension: &str) -> SourceMetadata {
    if extension == "json" {
        return metadata_from_json(serde_json::from_str(source).ok());
    }

    metadata_from_code(source)
}

fn metadata_from_json(decoded: Option<Value>) -> SourceMetadata {
    let Some(decoded) = decoded.filter(coerce::is_array) else {
        return SourceMetadata::default();
    };

    let subset = json_metadata_subset(&decoded);
    let text = |key: &str| {
        coerce::get_str(&subset, key)
            .map(|value| coerce::trim(value).to_owned())
            .filter(|value| !value.is_empty())
    };
    let args = match coerce::get(&subset, "args") {
        Some(Value::String(args)) => Some(coerce::trim(args).to_owned()),
        Some(args) if coerce::is_array(args) => Some(
            coerce::array_values(args)
                .unwrap_or_default()
                .into_iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
        ),
        _ => None,
    }
    .filter(|args| !args.is_empty());

    let mut metadata = SourceMetadata {
        title: text("title"),
        description: text("description"),
        args,
        ..SourceMetadata::default()
    };
    let input_definitions = input_definitions_from_metadata(coerce::get(&subset, "inputs"));
    if !input_definitions.is_empty() {
        metadata.default_inputs = Some(input_defaults(&input_definitions));
        metadata.input_definitions = Some(input_definitions);
    }
    if let Some(data_tables) = coerce::get(&decoded, "resources")
        .filter(|resources| coerce::is_array(resources))
        .and_then(|resources| coerce::get(resources, "data_tables"))
        .filter(|data_tables| coerce::is_array(data_tables))
    {
        metadata.data_tables = Some(Value::Array(
            coerce::array_values(data_tables)
                .unwrap_or_default()
                .into_iter()
                .filter(|data_table| coerce::is_array(data_table))
                .cloned()
                .collect(),
        ));
    }

    metadata
}

fn json_metadata_subset(decoded: &Value) -> Value {
    for key in ["metadata", "store", "library"] {
        if let Some(candidate) = coerce::get(decoded, key)
            && has_title_or_description(candidate)
        {
            return candidate.clone();
        }
    }
    if has_title_or_description(decoded) {
        return decoded.clone();
    }

    Value::Array(Vec::new())
}

fn has_title_or_description(candidate: &Value) -> bool {
    coerce::is_array(candidate)
        && (coerce::get(candidate, "title").is_some() || coerce::get(candidate, "description").is_some())
}

fn nodal_graph_from_json(source: &str) -> Option<Value> {
    let decoded = serde_json::from_str::<Value>(source).ok().filter(coerce::is_array)?;

    for key in ["graph", "nodal_graph", "nodalGraph"] {
        if let Some(graph) = coerce::get(&decoded, key).and_then(graph_parts) {
            return Some(graph);
        }
    }

    graph_parts(&decoded)
}

fn graph_parts(value: &Value) -> Option<Value> {
    if !coerce::is_array(value) {
        return None;
    }
    let nodes = coerce::get(value, "nodes").filter(|nodes| coerce::is_array(nodes))?;
    let edges = coerce::get(value, "edges").filter(|edges| coerce::is_array(edges))?;

    Some(json!({ "nodes": nodes, "edges": edges }))
}

fn code_from_json(source: &str) -> String {
    serde_json::from_str::<Value>(source)
        .ok()
        .filter(coerce::is_array)
        .and_then(|decoded| coerce::get_str(&decoded, "code").map(str::to_owned))
        .unwrap_or_default()
}

async fn nodal_source(source: &str, context: &str, arguments: &[String]) -> laravel::Result<(String, Option<Value>)> {
    match nodal_graph_from_json(source) {
        None => Ok((code_from_json(source), None)),
        Some(graph) => Ok((nodal_compiler::compile(&graph, context, arguments).await?, Some(graph))),
    }
}

fn metadata_from_code(code: &str) -> SourceMetadata {
    let mut metadata = SourceMetadata::default();
    let mut params: Vec<String> = Vec::new();
    let mut data_tables: Vec<Value> = Vec::new();

    for line in LINE_BREAK.split(code) {
        let line = coerce::trim(line);
        if line.is_empty() {
            continue;
        }
        if !line.starts_with("//") {
            break;
        }
        if let Some(captures) = TITLE_TAG.captures(line) {
            let value = coerce::trim(&captures[2]).to_owned();
            if captures[1].eq_ignore_ascii_case("title") {
                metadata.title = Some(value);
            } else {
                metadata.description = Some(value);
            }

            continue;
        }
        if let Some(captures) = PARAM_TAG.captures(line) {
            if let Some(param) = param_name_from_doc_tag(&captures[1])
                && !params.contains(&param)
            {
                params.push(param);
            }

            continue;
        }
        if let Some(captures) = DATA_TABLE_TAG.captures(line)
            && let Ok(data_table) = serde_json::from_str::<Value>(&captures[1])
            && coerce::is_array(&data_table)
        {
            data_tables.push(data_table);
        }
    }

    if !data_tables.is_empty() {
        metadata.data_tables = Some(Value::Array(data_tables));
    }
    if !params.is_empty() {
        metadata.args = Some(params.join(", "));
    }
    let input_definitions = input_schemas::from_code(code);
    if !input_definitions.is_empty() {
        metadata.default_inputs = Some(input_defaults(&input_definitions));
        metadata.input_definitions = Some(input_definitions);
    }

    metadata
}

fn input_definitions_from_metadata(inputs: Option<&Value>) -> Vec<LibraryInputDefinition> {
    inputs
        .and_then(coerce::array_values)
        .unwrap_or_default()
        .into_iter()
        .filter(|input| coerce::is_array(input))
        .filter_map(|input| {
            let name = coerce::get_str(input, "name").filter(|name| INPUT_NAME.is_match(name))?;
            let kind = coerce::get_str(input, "type").filter(|kind| input_schemas::TYPES.contains(kind))?;

            Some(LibraryInputDefinition {
                name: name.to_owned(),
                kind: kind.to_owned(),
                default: coerce::array_get(input, "default")
                    .cloned()
                    .unwrap_or_else(|| input_schemas::default_value_for_type(kind)),
            })
        })
        .collect()
}

fn input_defaults(definitions: &[LibraryInputDefinition]) -> Value {
    let defaults: Map<String, Value> = definitions
        .iter()
        .map(|definition| (definition.name.clone(), definition.default.clone()))
        .collect();

    Value::Object(defaults)
}

fn param_name_from_doc_tag(value: &str) -> Option<String> {
    let value = coerce::trim(value);
    let value = PARAM_TYPE.replace(value, "");
    let value = value.trim_start_matches('[');

    IDENTIFIER.captures(value).map(|captures| captures[1].to_owned())
}

async fn with_stats(items: Vec<LibraryBlueprint>, identity_hash: Option<&str>) -> Vec<LibraryBlueprint> {
    let keys: Vec<String> = items.iter().map(|item| item.key.clone()).collect();
    let stats = external_client::stats(&keys, identity_hash).await;

    items
        .into_iter()
        .map(|item| {
            let item_stats = stats.get(&item.key).copied().unwrap_or_else(LibraryStats::empty);
            item.with_stats(item_stats)
        })
        .collect()
}

fn find_in_manifest(manifest: LibraryManifest, namespace: &str) -> Option<LibraryBlueprint> {
    manifest
        .items
        .into_iter()
        .find(|item| item.key == namespace || item.namespace == namespace)
}

async fn with_blueprint_code(blueprint: LibraryBlueprint) -> laravel::Result<LibraryBlueprint> {
    let disk = local_disk()?;

    let mut flows = Vec::with_capacity(blueprint.flows.len());
    for item in blueprint.flows.clone() {
        flows.push(flow_with_code(item, &disk).await?);
    }
    let mut snippets = Vec::with_capacity(blueprint.snippets.len());
    for item in blueprint.snippets.clone() {
        snippets.push(snippet_with_code(item, &disk).await?);
    }

    Ok(blueprint.with_children(flows, snippets, None))
}

async fn flow_with_code(item: LibraryFlowItem, disk: &StorageDisk) -> laravel::Result<LibraryFlowItem> {
    if item.flow_type == "nodal"
        && let Some(graph) = item.nodal_graph.clone()
        && coerce::trim(item.item.code.as_deref().unwrap_or_default()).is_empty()
    {
        let code = nodal_compiler::compile(&snippet_references::graph_value(&graph), "flow", &[]).await?;
        return Ok(item.with_code(code, Some(graph), None, None, None));
    }

    if let Some(code) = item.item.code.clone() {
        if item.input_definitions.is_empty() && item.flow_type == "code" {
            let metadata = metadata_from_code(&code);
            let nodal_graph = item.nodal_graph.clone();

            return Ok(item.with_code(
                code,
                nodal_graph,
                Some(metadata.default_inputs.unwrap_or_else(empty_array)),
                Some(metadata.input_definitions.unwrap_or_default()),
                None,
            ));
        }

        return Ok(item);
    }

    let source = read_local(disk, &item.item.cache_path).await?;
    let metadata = metadata_from_source(&source, &extension(&item.item.source_path));
    let default_inputs = metadata.default_inputs.unwrap_or_else(|| item.default_inputs.clone());
    let input_definitions = metadata
        .input_definitions
        .unwrap_or_else(|| item.input_definitions.clone());

    if item.flow_type != "nodal" {
        return Ok(item.with_code(source, None, Some(default_inputs), Some(input_definitions), None));
    }

    let (code, graph) = nodal_source(&source, "flow", &[]).await?;
    let graph = graph.as_ref().and_then(LibraryNodalGraph::from_value);

    Ok(item.with_code(code, graph, Some(default_inputs), Some(input_definitions), None))
}

async fn snippet_with_code(item: LibrarySnippetItem, disk: &StorageDisk) -> laravel::Result<LibrarySnippetItem> {
    if item.snippet_type == "nodal"
        && let Some(graph) = item.nodal_graph.clone()
        && coerce::trim(item.item.code.as_deref().unwrap_or_default()).is_empty()
    {
        let arguments = snippet::arguments::validate(&item.args)?;
        let code = nodal_compiler::compile(&snippet_references::graph_value(&graph), "function", &arguments).await?;
        return Ok(item.with_code(code, Some(graph)));
    }

    if item.item.code.is_some() {
        return Ok(item);
    }

    let source = read_local(disk, &item.item.cache_path).await?;
    if item.snippet_type != "nodal" {
        return Ok(item.with_code(source, None));
    }

    let arguments = snippet::arguments::validate(&item.args)?;
    let (code, graph) = nodal_source(&source, "function", &arguments).await?;
    let graph = graph.as_ref().and_then(LibraryNodalGraph::from_value);

    Ok(item.with_code(code, graph))
}

async fn read_local(disk: &StorageDisk, path: &str) -> laravel::Result<String> {
    if path.is_empty() {
        return Ok(String::new());
    }

    Ok(disk
        .get_if_exists(path)
        .await?
        .map(|contents| String::from_utf8_lossy(&contents).into_owned())
        .unwrap_or_default())
}

fn local_disk() -> laravel::Result<StorageDisk> {
    filesystem::disk("local")
}

fn code_cache_path(sha: &str, extension: &str) -> String {
    format!("{CACHE_DIR}/code/{sha}.{extension}")
}

fn extension(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn iso8601_now() -> String {
    laravel::now()
        .timestamp()
        .strftime("%Y-%m-%dT%H:%M:%S+00:00")
        .to_string()
}

fn sha1_hex(value: &str) -> String {
    hex::encode(Sha1::digest(value.as_bytes()).to_vec())
}

fn empty_array() -> Value {
    Value::Array(Vec::new())
}

/// A truthy string: neither empty nor `"0"`.
fn filled(value: &str) -> bool {
    !value.is_empty() && value != "0"
}

fn filled_option(value: Option<&str>) -> Option<&str> {
    value.filter(|value| filled(value))
}
