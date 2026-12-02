// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::collections::{HashSet, VecDeque};

use indexmap::IndexMap;
use laravel::db;
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use crate::dto::library::{LibraryBlueprint, LibraryFlowItem, LibraryImportOverrides, LibrarySnippetItem};
use crate::models::{Flow, Snippet, User, Workspace};
use crate::proprietary::authorization::assignment;
use crate::proprietary::policies::{DataTablePolicy, FlowPolicy, SnippetPolicy};
use crate::proprietary::services::feature_flags;
use crate::services::flow::{data_table_import, input_resource_import, persistence};
use crate::services::library::install::{self, SnippetDestination, SnippetFields};
use crate::services::library::snippet_dependencies::{covers_destination, invalid, namespace_of};
use crate::services::library::snippet_references::{self, Rewrites};
use crate::services::library::{appearance, catalog, external_client};
use crate::services::workspace::rows;
use crate::support::coerce;
use crate::support::json_column::JsonText;

/// What to install from a blueprint, and where.
#[derive(Clone, Debug, Default)]
pub struct ImportSelection {
    pub flows: Vec<String>,
    pub snippets: Vec<String>,
    pub include_snippets: bool,
    pub create_data_tables: bool,
    pub overrides: LibraryImportOverrides,
    pub scope: Option<String>,
    pub team_id: Option<String>,
}

pub struct ImportedResources {
    pub blueprint: LibraryBlueprint,
    pub flows: Vec<ImportedFlow>,
    pub snippets: Vec<Snippet>,
}

pub struct ImportedFlow {
    pub flow: Flow,
    /// Attributes assigned while importing, in assignment order.
    pub attributes: Vec<&'static str>,
}

const CREATED_FLOW_ATTRIBUTES: [&str; 28] = [
    "name",
    "description",
    "code",
    "source_type",
    "flow_type",
    "nodal_graph",
    "default_inputs",
    "blueprint_input_definitions",
    "workspace_id",
    "owner_id",
    "visibility",
    "team_id",
    "folder_id",
    "workspace_folder_id",
    "is_published",
    "library_external_id",
    "library_external_key",
    "library_namespace",
    "library_reference",
    "library_source_path",
    "library_source_sha",
    "library_source_url",
    "library_imported_at",
    "id",
    "content_updated_at",
    "updated_at",
    "created_at",
    "published_version_id",
];

struct Destinations<'a> {
    workspace_id: &'a str,
    owner_id: &'a str,
    overrides: &'a LibraryImportOverrides,
    snippet_scope: &'a str,
    snippet_team_id: Option<&'a str>,
}

/// Installs the selected flows and snippets of a blueprint in the workspace, with the snippets
/// they depend on unless the selection opts out.
pub async fn import(
    namespace: &str,
    selection: ImportSelection,
    user: &User,
    workspace: &Workspace,
) -> laravel::Result<ImportedResources> {
    let workspace_id = workspace.id.as_str();
    let blueprint = catalog::find_blueprint(namespace, false, Some(workspace_id), Some(&user.id))
        .await?
        .ok_or_else(|| laravel::abort(404))?;

    let selected_flows: Vec<LibraryFlowItem> = blueprint
        .flows
        .iter()
        .filter(|item| selection.flows.contains(&item.item.reference))
        .cloned()
        .collect();
    let mut selected_snippets: Vec<LibrarySnippetItem> = blueprint
        .snippets
        .iter()
        .filter(|item| selection.snippets.contains(&item.item.reference))
        .cloned()
        .collect();
    let create_data_tables =
        selection.create_data_tables && selected_flows.iter().any(|item| !item.data_tables.is_empty());

    if selected_flows.is_empty() && selected_snippets.is_empty() {
        return Err(laravel::abort_with(422, "Select at least one flow or snippet."));
    }

    let overrides = &selection.overrides;
    let owner_id = overrides.owner_id(&user.id).to_owned();
    let (snippet_default_scope, snippet_default_team_id) = if selected_flows.is_empty() {
        (
            selection.scope.clone().unwrap_or_else(|| "owner".to_owned()),
            selection.team_id.clone(),
        )
    } else {
        (
            overrides.flow_visibility().to_owned(),
            overrides.flow_team_id().map(str::to_owned),
        )
    };
    let snippet_scope = overrides.snippet_scope(&snippet_default_scope).to_owned();
    let snippet_team_id = overrides
        .snippet_team_id(&snippet_scope, snippet_default_team_id.as_deref())
        .map(str::to_owned);

    if selection.include_snippets {
        selected_snippets = with_snippet_dependencies(
            &blueprint,
            &selected_flows,
            selected_snippets,
            user,
            &SnippetDestination {
                workspace_id,
                owner_id: &owner_id,
                scope: &snippet_scope,
                team_id: snippet_team_id.as_deref(),
            },
        )
        .await?;
    }
    if !selected_snippets.is_empty() {
        feature_flags::abort_if_disabled("snippets_enabled").await?;
    }

    let destinations = Destinations {
        workspace_id,
        owner_id: &owner_id,
        overrides,
        snippet_scope: &snippet_scope,
        snippet_team_id: snippet_team_id.as_deref(),
    };
    authorize_destinations(
        user,
        &destinations,
        !selected_flows.is_empty(),
        create_data_tables,
        !selected_snippets.is_empty(),
    )
    .await?;

    let flow_references: Vec<String> = selected_flows.iter().map(|item| item.item.reference.clone()).collect();
    let snippet_reference_list: Vec<String> = selected_snippets
        .iter()
        .map(|item| item.item.reference.clone())
        .collect();
    let mut selected_conventions: Vec<String> = Vec::new();
    for item in &selected_snippets {
        let convention = import_convention(item);
        if !selected_conventions.contains(&convention) {
            selected_conventions.push(convention);
        }
    }
    let external_id = blueprint.stats.id;

    let (snippets, flows) = db::transaction_with_attempts(3, async |_| {
        rows::users(&[Some(&user.id), Some(&owner_id)]).await?;
        rows::workspaces(&[Some(workspace_id)]).await?;
        authorize_destinations(
            user,
            &destinations,
            !selected_flows.is_empty(),
            false,
            !selected_snippets.is_empty(),
        )
        .await?;
        abort_if_attached_children_already_exist(&blueprint, &flow_references, &snippet_reference_list, workspace_id)
            .await?;

        let installed =
            snippet_references::map_for_workspace(workspace_id, user, None, Some(&selected_conventions)).await?;
        for item in &selected_snippets {
            let convention = import_convention(item);
            if installed.contains_key(&convention) {
                return Err(invalid(format!(
                    "The snippet reference \"{convention}\" conflicts with an installed snippet."
                )));
            }
        }

        let mut snippets = Vec::with_capacity(selected_snippets.len());
        for item in &selected_snippets {
            snippets.push(
                import_snippet(
                    item,
                    &blueprint,
                    workspace_id,
                    &user.id,
                    external_id,
                    overrides,
                    &snippet_default_scope,
                    snippet_default_team_id.as_deref(),
                )
                .await?,
            );
        }

        let rewrites = snippet_reference_rewrites(
            &blueprint,
            &selected_flows,
            &selected_snippets,
            &snippets,
            workspace_id,
            user,
        )
        .await?;
        for snippet in &mut snippets {
            install::rewrite_and_publish(snippet, &rewrites, &user.id).await?;
        }

        let mut flows = Vec::with_capacity(selected_flows.len());
        for item in &selected_flows {
            flows.push(
                import_flow(
                    item,
                    &blueprint,
                    workspace,
                    user,
                    external_id,
                    overrides,
                    &rewrites,
                    create_data_tables,
                )
                .await?,
            );
        }

        Ok((snippets, flows))
    })
    .await?;

    if let Some(external_id) = external_id.filter(|id| *id > 0) {
        external_client::record_event(
            external_id,
            "import",
            &external_client::identity_hash(Some(workspace_id), Some(&user.id)),
            json!({
                "namespace": namespace,
                "flows": flow_references,
                "snippets": snippet_reference_list,
            }),
        )
        .await;
    }

    Ok(ImportedResources {
        blueprint,
        flows,
        snippets,
    })
}

async fn authorize_destinations(
    user: &User,
    destinations: &Destinations<'_>,
    has_flows: bool,
    create_data_tables: bool,
    has_snippets: bool,
) -> laravel::Result<()> {
    let overrides = destinations.overrides;
    if has_flows {
        user.authorize(FlowPolicy::create, ()).await?;
        if create_data_tables {
            user.authorize(DataTablePolicy::create, ()).await?;
        }
        assignment::validate(
            destinations.workspace_id,
            destinations.owner_id,
            overrides.flow_visibility(),
            overrides.flow_team_id(),
            overrides.flow_folder_id(),
            overrides.flow_workspace_folder_id(),
        )
        .await?;
    }
    if has_snippets {
        user.authorize(SnippetPolicy::create, ()).await?;
        assignment::validate(
            destinations.workspace_id,
            destinations.owner_id,
            destinations.snippet_scope,
            destinations.snippet_team_id,
            None,
            None,
        )
        .await?;
    }

    Ok(())
}

#[expect(clippy::too_many_arguments, reason = "the import settings of one flow")]
async fn import_flow(
    item: &LibraryFlowItem,
    blueprint: &LibraryBlueprint,
    workspace: &Workspace,
    user: &User,
    external_id: Option<i64>,
    overrides: &LibraryImportOverrides,
    rewrites: &Rewrites,
    create_data_tables: bool,
) -> laravel::Result<ImportedFlow> {
    let owner_id = overrides.owner_id(&user.id);
    let visibility = overrides.flow_visibility();
    let reference = filled_or(&item.item.reference, "flow");
    let label = filled_or(&item.item.label, reference);

    let code = snippet_references::code(item.item.code.as_deref().unwrap_or_default(), rewrites);
    let nodal_graph = if item.flow_type == "nodal" {
        snippet_references::graph(
            snippet_references::item_graph(item.nodal_graph.as_ref()).as_ref(),
            rewrites,
        )
    } else {
        None
    };
    let mut default_inputs =
        Some(item.default_inputs.clone()).filter(|inputs| coerce::is_array(inputs) && !coerce::is_empty_array(inputs));
    if create_data_tables && !item.data_tables.is_empty() {
        let schemas = serde_json::to_value(&item.data_tables)?;
        default_inputs = map_inputs(default_inputs.as_ref(), async |inputs| {
            data_table_import::import(
                schemas.as_array().map(Vec::as_slice).unwrap_or_default(),
                inputs,
                &data_table_import::Owner {
                    workspace_id: &workspace.id,
                    owner_id,
                    visibility,
                    team_id: overrides.flow_team_id(),
                },
            )
            .await
        })
        .await?;
    }

    let description = if overrides.has_description {
        overrides.description.clone().filter(|description| filled(description))
    } else {
        item.item.description.clone().or_else(|| blueprint.description.clone())
    };
    let attributes = json!({
        "name": overrides.name.clone().unwrap_or_else(|| label.to_owned()),
        "description": description,
        "code": code,
        "source_type": "library",
        "flow_type": item.flow_type,
        "nodal_graph": nodal_graph,
        "default_inputs": default_inputs,
        "blueprint_input_definitions": item.input_definitions,
        "workspace_id": workspace.id,
        "owner_id": owner_id,
        "visibility": visibility,
        "team_id": overrides.flow_team_id(),
        "folder_id": overrides.flow_folder_id(),
        "workspace_folder_id": overrides.flow_workspace_folder_id(),
        "is_published": true,
        "library_external_id": external_id,
        "library_external_key": item.item.key,
        "library_namespace": item.item.namespace,
        "library_reference": item.item.reference,
        "library_source_path": item.item.source_path,
        "library_source_sha": item.item.source_sha,
        "library_source_url": item.item.source_url,
        "library_imported_at": laravel::now().timestamp().to_string(),
    });
    let mut flow = persistence::create(attributes.as_object().expect("flow attributes are an object")).await?;

    let current_inputs = flow.default_inputs.as_ref().cloned().filter(coerce::is_array);
    let default_inputs = map_inputs(current_inputs.as_ref(), async |inputs| {
        input_resource_import::clear_unavailable(inputs, &flow, user, workspace).await
    })
    .await?;
    if default_inputs != *flow.default_inputs {
        flow.update_values(db::values! { default_inputs: JsonText(default_inputs) })
            .await?;
    }

    let mut attributes = CREATED_FLOW_ATTRIBUTES.to_vec();
    for attribute in appearance::apply(&mut flow, blueprint).await? {
        if !attributes.contains(&attribute) {
            attributes.push(attribute);
        }
    }

    Ok(ImportedFlow { flow, attributes })
}

#[expect(clippy::too_many_arguments, reason = "the import settings of one snippet")]
async fn import_snippet(
    item: &LibrarySnippetItem,
    blueprint: &LibraryBlueprint,
    workspace_id: &str,
    user_id: &str,
    external_id: Option<i64>,
    overrides: &LibraryImportOverrides,
    default_scope: &str,
    default_team_id: Option<&str>,
) -> laravel::Result<Snippet> {
    install::ensure_nodal_snippet_compiled(item)?;

    let scope = overrides.snippet_scope(default_scope);
    let description = if overrides.has_description {
        overrides.description.clone().filter(|description| filled(description))
    } else {
        item.item.description.clone().or_else(|| blueprint.description.clone())
    };
    let group = match (overrides.has_group, overrides.group.as_deref()) {
        (true, Some(group)) => Some(coerce::trim(group).to_owned()).filter(|group| filled(group)),
        _ => blueprint.category.clone(),
    };

    install::create_snippet(
        item,
        SnippetFields {
            label: overrides.label.clone().unwrap_or_else(|| item.item.label.clone()),
            description,
            group,
        },
        &SnippetDestination {
            workspace_id,
            owner_id: overrides.owner_id(user_id),
            scope,
            team_id: overrides.snippet_team_id(scope, default_team_id),
        },
        external_id,
    )
    .await
}

/// Adds the blueprint snippets that the selection calls, directly or through other snippets,
/// unless the workspace already has them.
async fn with_snippet_dependencies(
    blueprint: &LibraryBlueprint,
    selected_flows: &[LibraryFlowItem],
    selected_snippets: Vec<LibrarySnippetItem>,
    actor: &User,
    destination: &SnippetDestination<'_>,
) -> laravel::Result<Vec<LibrarySnippetItem>> {
    let mut available: IndexMap<String, &LibrarySnippetItem> = IndexMap::new();
    for item in &blueprint.snippets {
        let convention = snippet_references::convention(namespace_of(item), &item.item.reference);
        if available.contains_key(&convention) {
            return Err(invalid(format!(
                "Multiple snippets resolve to the library reference \"{convention}\"."
            )));
        }
        available.insert(convention, item);
    }
    if available.is_empty() {
        return Ok(selected_snippets);
    }

    let mut namespaces: Vec<String> = Vec::new();
    for item in available.values() {
        let namespace = namespace_of(item).to_owned();
        if !namespaces.contains(&namespace) {
            namespaces.push(namespace);
        }
    }
    let library_prefixes: Vec<String> = namespaces
        .iter()
        .map(|namespace| snippet_references::convention(namespace, ""))
        .collect();

    let mut queue: VecDeque<String> = VecDeque::new();
    for flow in selected_flows {
        queue.extend(child_references(flow.item.code.as_deref(), flow.nodal_graph.as_ref()));
    }
    for snippet in &selected_snippets {
        queue.extend(child_references(
            snippet.item.code.as_deref(),
            snippet.nodal_graph.as_ref(),
        ));
    }
    let mut selected: IndexMap<String, LibrarySnippetItem> = IndexMap::new();
    for item in selected_snippets {
        selected.insert(
            snippet_references::convention(namespace_of(&item), &item.item.reference),
            item,
        );
    }

    let mut installed = Rewrites::new();
    let mut checked_installed: HashSet<String> = HashSet::new();
    while let Some(convention) = queue.pop_front() {
        if checked_installed.insert(convention.clone()) {
            installed.extend(
                snippet_references::map_for_workspace(
                    destination.workspace_id,
                    actor,
                    Some(&namespaces),
                    Some(std::slice::from_ref(&convention)),
                )
                .await?,
            );
        }
        if installed.contains_key(&convention) || selected.contains_key(&convention) {
            if let Some(snippet_id) = installed.get(&convention)
                && let Some(snippet) = Snippet::find(snippet_id.clone()).await?
                && !covers_destination(&snippet, destination)
            {
                return Err(invalid(format!(
                    "The installed dependency \"{convention}\" is not visible to the selected destination."
                )));
            }

            continue;
        }

        let Some(dependency) = available.get(&convention).copied() else {
            if library_prefixes
                .iter()
                .any(|prefix| convention.starts_with(prefix.as_str()))
            {
                return Err(invalid(format!(
                    "The library dependency \"{convention}\" is missing from this blueprint."
                )));
            }

            continue;
        };

        queue.extend(child_references(
            dependency.item.code.as_deref(),
            dependency.nodal_graph.as_ref(),
        ));
        selected.insert(convention, dependency.clone());
    }

    Ok(selected.into_values().collect())
}

/// Maps the snippet conventions that the selected flows and snippets call to the IDs of the
/// imported or already installed snippets.
async fn snippet_reference_rewrites(
    blueprint: &LibraryBlueprint,
    selected_flows: &[LibraryFlowItem],
    selected_snippets: &[LibrarySnippetItem],
    imported_snippets: &[Snippet],
    workspace_id: &str,
    actor: &User,
) -> laravel::Result<Rewrites> {
    let mut namespaces: Vec<String> = Vec::new();
    let blueprint_namespace = filled_or(&blueprint.namespace, "library");
    for namespace in blueprint
        .snippets
        .iter()
        .map(namespace_of)
        .chain(std::iter::once(blueprint_namespace))
    {
        if !namespaces.iter().any(|known| known == namespace) {
            namespaces.push(namespace.to_owned());
        }
    }

    let mut required: Vec<String> = Vec::new();
    let references = selected_flows
        .iter()
        .map(|flow| child_references(flow.item.code.as_deref(), flow.nodal_graph.as_ref()))
        .chain(
            selected_snippets
                .iter()
                .map(|snippet| child_references(snippet.item.code.as_deref(), snippet.nodal_graph.as_ref())),
        );
    for convention in references.flatten() {
        if !required.contains(&convention) {
            required.push(convention);
        }
    }

    let mut rewrites =
        snippet_references::map_for_workspace(workspace_id, actor, Some(&namespaces), Some(&required)).await?;
    for (item, imported) in selected_snippets.iter().zip(imported_snippets) {
        rewrites.insert(import_convention(item), imported.id.clone());
    }

    Ok(rewrites)
}

async fn abort_if_attached_children_already_exist(
    blueprint: &LibraryBlueprint,
    flow_references: &[String],
    snippet_references: &[String],
    workspace_id: &str,
) -> laravel::Result<()> {
    let namespace = blueprint.namespace.as_str();
    if !filled(namespace) {
        return Ok(());
    }

    if !flow_references.is_empty() {
        let exists = Flow::query()
            .filter(Flow::workspace_id.eq(workspace_id))
            .filter(Flow::library_namespace.eq(namespace))
            .filter(Flow::library_reference.is_in(flow_references))
            .exists()
            .await?;
        if exists {
            return Err(laravel::abort_with(
                422,
                "This library flow is already in use. Duplicate the existing flow if you need an editable copy.",
            ));
        }
    }

    if !snippet_references.is_empty() {
        let exists = Snippet::query()
            .filter(Snippet::workspace_id.eq(workspace_id))
            .filter(Snippet::library_namespace.eq(namespace))
            .filter(Snippet::library_reference.is_in(snippet_references))
            .exists()
            .await?;
        if exists {
            return Err(laravel::abort_with(
                422,
                "This library snippet is already in use. Duplicate the existing snippet if you need an editable copy.",
            ));
        }
    }

    Ok(())
}

fn import_convention(item: &LibrarySnippetItem) -> String {
    snippet_references::convention(namespace_of(item), filled_or(&item.item.reference, "snippet"))
}

fn child_references(code: Option<&str>, graph: Option<&crate::dto::library::LibraryNodalGraph>) -> Vec<String> {
    snippet_references::references(code, snippet_references::item_graph(graph).as_ref())
}

/// Runs `apply` on default inputs keyed by name, keeping a list shaped as a list.
async fn map_inputs(
    inputs: Option<&Value>,
    apply: impl AsyncFnOnce(Option<&Map<String, Value>>) -> laravel::Result<Option<Map<String, Value>>>,
) -> laravel::Result<Option<Value>> {
    let (map, is_list) = match inputs {
        Some(Value::Object(map)) => (Some(map.clone()), false),
        Some(Value::Array(items)) => (
            Some(
                items
                    .iter()
                    .enumerate()
                    .map(|(index, value)| (index.to_string(), value.clone()))
                    .collect(),
            ),
            true,
        ),
        _ => (None, false),
    };

    Ok(apply(map.as_ref()).await?.map(|map| {
        if is_list {
            Value::Array(map.into_iter().map(|(_, value)| value).collect())
        } else {
            Value::Object(map)
        }
    }))
}

fn filled(value: &str) -> bool {
    !value.is_empty() && value != "0"
}

fn filled_or<'a>(value: &'a str, default: &'a str) -> &'a str {
    if filled(value) { value } else { default }
}
