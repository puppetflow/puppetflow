use std::collections::HashMap;

use laravel::db::{self, col};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::{DatabaseRules, InvalidInput, Rule, Rules, Sometimes, ValidatesRequest};
use serde_json::{Map, Value, json};

use crate::enums::{IntegrationCategoryEnum, MailboxWatcherRuleField, MailboxWatcherRuleOperator};
use crate::http::handlers::flows::shared::{self, ensure_in_workspace, resolve_workspace_folder_id};
use crate::http::{CurrentContext, FlashMessage, back_with_error, back_with_success};
use crate::models::{Flow, Folder, Integration, Mailbox, MailboxDomain, User, Workspace, WorkspaceProxy};
use crate::proprietary::authorization::assignment;
use crate::proprietary::authorization::on_behalf::{resolve_owner_or_fail, resolve_owner_or_fallback};
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use};
use crate::proprietary::models::FlowRepositoryLink;
use crate::proprietary::policies::{DataTablePolicy, FlowPolicy, MailboxWatcherPolicy};
use crate::proprietary::services::feature_flags;
use crate::rules::ValidNodalGraph;
use crate::services::auth::session;
use crate::services::explorer::filters::ExplorerQuery;
use crate::services::explorer::{ExplorerFilters, access, ownership};
use crate::services::flow::query::{editor, explorer, tree};
use crate::services::flow::{
    attributes, creation, data_table_import, input_resource_import, mailbox_watcher_import, persistence, placement,
    proxy_filters, repository_link, snippet_import,
};
use crate::services::library::{input_schemas, snippet_references};
use crate::services::runs::settings::EffectiveSettings;
use crate::support::browser_language;

const STORE_KEYS: [&str; 24] = [
    "name",
    "description",
    "visibility",
    "team_id",
    "owner_id",
    "folder_id",
    "workspace_folder_id",
    "code",
    "source_type",
    "flow_type",
    "nodal_graph",
    "default_inputs",
    "create_data_tables",
    "data_table_schemas",
    "create_mailbox_watchers",
    "mailbox_watcher_schemas",
    "mailbox_mappings",
    "import_snippets",
    "snippet_schemas",
    "queue_index",
    "proxy_mode",
    "workspace_proxy_id",
    "proxy_filter_rules",
    "repo_link",
];

const UPDATE_KEYS: [&str; 37] = [
    "name",
    "description",
    "readme",
    "flow_type",
    "folder_id",
    "workspace_folder_id",
    "available_in_mcp",
    "queue_index",
    "proxy_mode",
    "workspace_proxy_id",
    "proxy_filter_rules",
    "visibility",
    "timeout_seconds",
    "operator_seconds",
    "max_retries",
    "include_raw_output",
    "include_input_in_output",
    "include_context_in_output",
    "always_success_response",
    "export_artifacts_screenshots",
    "export_artifacts_downloads",
    "export_artifacts_recording",
    "runs_retention_limit",
    "viewport_width",
    "viewport_height",
    "keyboard_speed",
    "user_agent",
    "language",
    "disable_web_security",
    "click_markers_enabled",
    "finally_enabled",
    "default_inputs",
    "icon_type",
    "icon_value",
    "icon_color",
    "cover_color",
    "owner_id",
];

#[laravel::input]
pub struct ProxyFilterRuleInput {
    #[validate(required, min_value(0), max_value(49))]
    rule_group: i64,
    #[validate(required, one_of("country_code", "group"))]
    field: String,
    #[validate(required, one_of("equals", "not_equals"))]
    operator: String,
    #[validate(required, max_length(255))]
    value: String,
}

#[laravel::input]
pub struct DataTableSchema {
    #[validate(required, max_length(64))]
    source_id: String,
    #[validate(required, max_length(128))]
    name: String,
    description: Option<String>,
    #[validate(max_length(100))]
    group: Option<String>,
    #[validate(required, max_items(100))]
    columns: Vec<DataTableColumnSchema>,
}

#[laravel::input]
pub struct DataTableColumnSchema {
    #[validate(required, max_length(63), regex(r"\A[A-Za-z][A-Za-z0-9_]*\z"))]
    name: String,
    #[serde(rename = "type")]
    #[validate(required, one_of("string", "number", "boolean", "datetime"))]
    kind: String,
}

#[laravel::input]
pub struct MailboxWatcherSchema {
    #[validate(required, max_length(64))]
    source_id: String,
    #[validate(required, max_length(100))]
    name: String,
    #[validate(max_length(100))]
    group: Option<String>,
    mailbox: MailboxSchema,
    extract_enabled: bool,
    #[validate(required, one_of("regex", "selector"))]
    extract_mode: String,
    #[validate(max_length(500))]
    extract_expression: Option<String>,
    is_active: bool,
    #[validate(min_value(1000), max_value(86_400_000))]
    timeout: Option<i64>,
    #[validate(required, max_items(100))]
    rules: Vec<MailboxWatcherRuleSchema>,
}

#[laravel::input]
pub struct MailboxSchema {
    #[validate(required, max_length(64))]
    source_id: String,
    #[validate(required, max_length(320))]
    address: String,
}

#[laravel::input]
pub struct MailboxWatcherRuleSchema {
    #[validate(required, min_value(0), max_value(99))]
    rule_group: i64,
    field: MailboxWatcherRuleField,
    operator: MailboxWatcherRuleOperator,
    #[validate(required, max_length(2000))]
    value: String,
}

#[laravel::input]
pub struct SnippetSchema {
    #[validate(required, max_length(100), regex(r"\A[a-zA-Z_][a-zA-Z0-9_]*\z"))]
    source_id: String,
    #[validate(required, max_length(255))]
    label: String,
    #[validate(max_length(1000))]
    description: Option<String>,
    #[validate(max_length(500))]
    args: Option<String>,
    code: Option<String>,
    #[validate(required, one_of("code", "nodal"))]
    snippet_type: String,
    #[validate(ValidNodalGraph::function())]
    nodal_graph: Option<Value>,
}

#[laravel::input]
pub struct RepoLink {
    #[validate(required)]
    integration_id: String,
    #[validate(required)]
    repo_full_name: String,
    #[validate(required)]
    branch: String,
    file_path: Option<String>,
}

#[laravel::input]
pub struct StoreFlow {
    #[validate(required, max_length(128))]
    name: String,
    description: Option<String>,
    visibility: Sometimes<String>,
    team_id: Option<String>,
    #[validate(exists(User::id))]
    owner_id: Option<String>,
    folder_id: Option<String>,
    workspace_folder_id: Option<String>,
    code: Option<String>,
    #[validate(one_of("code", "repository", "library"))]
    source_type: Sometimes<String>,
    #[validate(one_of("code", "nodal"))]
    flow_type: Sometimes<String>,
    #[validate(ValidNodalGraph::flow())]
    nodal_graph: Sometimes<Option<Value>>,
    default_inputs: Sometimes<Option<Value>>,
    create_data_tables: Sometimes<bool>,
    #[validate(required_if(create_data_tables, true), max_items(50))]
    data_table_schemas: Option<Vec<DataTableSchema>>,
    create_mailbox_watchers: Sometimes<bool>,
    #[validate(required_if(create_mailbox_watchers, true), max_items(50))]
    mailbox_watcher_schemas: Option<Vec<MailboxWatcherSchema>>,
    #[validate(required_if(create_mailbox_watchers, true), each(required, max_length(64)))]
    mailbox_mappings: Option<HashMap<String, String>>,
    import_snippets: Sometimes<bool>,
    #[validate(required_if(import_snippets, true), max_items(100))]
    snippet_schemas: Option<Vec<SnippetSchema>>,
    #[validate(min_value(1))]
    queue_index: Sometimes<Option<i64>>,
    #[validate(one_of("none", "auto", "specific"))]
    proxy_mode: Sometimes<String>,
    #[validate(required_if(proxy_mode, "specific"))]
    workspace_proxy_id: Option<i64>,
    #[validate(max_items(50))]
    proxy_filter_rules: Option<Vec<ProxyFilterRuleInput>>,
    #[validate(required_if(source_type, "repository"))]
    repo_link: Option<RepoLink>,
}

impl ValidatesRequest for StoreFlow {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let workspace_id = current_workspace_id(request)?;
        let rules = flow_rules(rules, &workspace_id).await?;

        Ok(rules)
    }
}

#[laravel::input]
pub struct UpdateFlow {
    #[validate(max_length(128))]
    name: Sometimes<String>,
    description: Option<String>,
    readme: Sometimes<Option<String>>,
    #[validate(one_of("code", "nodal"))]
    flow_type: Sometimes<String>,
    folder_id: Option<String>,
    workspace_folder_id: Option<String>,
    available_in_mcp: Sometimes<bool>,
    #[validate(min_value(1))]
    queue_index: Sometimes<Option<i64>>,
    #[validate(one_of("none", "auto", "specific"))]
    proxy_mode: Sometimes<String>,
    #[validate(required_if(proxy_mode, "specific"))]
    workspace_proxy_id: Option<i64>,
    #[validate(max_items(50))]
    proxy_filter_rules: Option<Vec<ProxyFilterRuleInput>>,
    visibility: Sometimes<String>,
    #[validate(min_value(0), max_value(9_999_999))]
    timeout_seconds: Sometimes<i64>,
    #[validate(min_value(0), max_value(9_999_999))]
    operator_seconds: Sometimes<i64>,
    #[validate(min_value(0), max_value(255))]
    max_retries: Sometimes<i64>,
    include_raw_output: Sometimes<bool>,
    include_input_in_output: Sometimes<bool>,
    include_context_in_output: Sometimes<bool>,
    always_success_response: Sometimes<bool>,
    export_artifacts_screenshots: Sometimes<bool>,
    export_artifacts_downloads: Sometimes<bool>,
    export_artifacts_recording: Sometimes<bool>,
    #[validate(min_value(0), max_value(100_000))]
    runs_retention_limit: Sometimes<Option<i64>>,
    #[validate(min_value(320), max_value(3840))]
    viewport_width: Sometimes<Option<i64>>,
    #[validate(min_value(200), max_value(2160))]
    viewport_height: Sometimes<Option<i64>>,
    #[validate(min_value(0), max_value(10_000))]
    keyboard_speed: Sometimes<Option<i64>>,
    #[validate(max_length(512), regex(r"\A[\x20-\x7E]+\n?\z"))]
    user_agent: Sometimes<Option<String>>,
    #[validate(max_length(64))]
    language: Sometimes<Option<String>>,
    disable_web_security: Sometimes<bool>,
    click_markers_enabled: Sometimes<Option<bool>>,
    finally_enabled: Sometimes<bool>,
    default_inputs: Sometimes<Option<Value>>,
    #[validate(one_of("emoji", "color", "upload"))]
    icon_type: Sometimes<String>,
    #[validate(max_length(100))]
    icon_value: Option<String>,
    #[validate(max_length(7))]
    icon_color: Option<String>,
    #[validate(max_length(7))]
    cover_color: Option<String>,
    #[validate(exists(User::id))]
    owner_id: Sometimes<Option<String>>,
}

impl ValidatesRequest for UpdateFlow {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let flow: Flow = request.model("flow").await?;
        let workspace_id = current_workspace_id(request)?;

        Ok(
            !workspace_id.is_empty()
                && flow.workspace_id == workspace_id
                && user.can(FlowPolicy::update, &flow).await?,
        )
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let flow: Flow = request.model("flow").await?;
        let language =
            Rule::regex(browser_language::PATTERN).map_err(|error| laravel::Error::msg(error.to_string()))?;

        Ok(flow_rules(rules, &flow.workspace_id)
            .await?
            .field("language", [language]))
    }
}

#[laravel::query]
pub struct CreateQuery {
    pub folder_id: Option<String>,
    pub owner_id: Option<String>,
    pub view: Option<String>,
}

pub async fn index(
    CurrentContext { user, workspace, .. }: CurrentContext,
    Query(query): Query<ExplorerQuery>,
) -> laravel::Result<Page> {
    explorer::render(ExplorerFilters::from_query(query), &workspace.id, &user).await
}

pub async fn create(
    CurrentContext {
        user,
        workspace,
        authorization,
    }: CurrentContext,
    Query(query): Query<CreateQuery>,
) -> laravel::Result<Page> {
    let workspace_id = workspace.id.as_str();
    let repositories = if feature_flags::enabled("vcs_enabled").await? {
        Integration::query()
            .filter(Integration::category.eq(IntegrationCategoryEnum::Repository))
            .filter(Integration::is_active.eq(true))
            .filter(Integration::stale.eq(false))
            .filter(shared_use(&authorization, &SharedColumns::of("integrations")))
            .order_by(Integration::name)
            .get()
            .await?
            .into_iter()
            .filter(|integration| integration.provider_status() == Some("connected"))
            .map(|integration| Value::Object(integration.to_array()))
            .collect()
    } else {
        Vec::new()
    };

    let folder_id = query.folder_id.as_deref().map(str::trim).unwrap_or_default();
    let folder = if folder_id.is_empty() {
        None
    } else {
        Some(
            Folder::query()
                .filter(Folder::workspace_id.eq(workspace_id))
                .filter(Folder::id.eq(folder_id))
                .first()
                .await?
                .ok_or_else(|| laravel::abort(404))?,
        )
    };

    let mut requested_owner_id = folder
        .as_ref()
        .filter(|folder| !folder.is_shared)
        .and_then(|folder| folder.owner_id.clone());
    if requested_owner_id.is_none()
        && let Some(owner_id) = query.owner_id.as_deref().filter(|id| !id.trim().is_empty())
    {
        if !ownership::is_workspace_member(workspace_id, owner_id).await? {
            return Err(laravel::abort(404));
        }
        requested_owner_id = Some(owner_id.to_owned());
    }
    let personal_owner = resolve_owner_or_fallback(&user, workspace_id, requested_owner_id.as_deref()).await?;
    let team_ids = access::visible_team_ids(&authorization, workspace_id).await?;

    Ok(inertia::render(
        "Flow/FlowCreate/FlowCreate",
        props! {
            "personalTree" => tree::personal(workspace_id, &personal_owner).await?,
            "defaultOwnerId" => (personal_owner.id != user.id).then(|| personal_owner.id.clone()),
            "defaultFolderId" => folder.as_ref().map(|folder| folder.id.clone()),
            "defaultFolderTeamId" => folder.as_ref().and_then(|folder| folder.team_id.clone()),
            "repositoryIntegrations" => repositories,
            "workspaceTree" => tree::workspace(workspace_id, &user).await?,
            "teamTrees" => tree::teams(workspace_id, &user, &team_ids).await?,
            "view" => query.view,
        },
    ))
}

pub async fn import_mailbox_options(
    CurrentContext {
        workspace,
        authorization,
        ..
    }: CurrentContext,
) -> laravel::Result<Json<Value>> {
    if !feature_flags::enabled("mailbox_enabled").await? {
        return Ok(Json(json!({ "mailboxes": [], "domains": [] })));
    }

    let mailboxes: Vec<Value> = Mailbox::query()
        .filter(Mailbox::workspace_id.eq(&workspace.id))
        .filter(Mailbox::is_active.eq(true))
        .filter(Mailbox::stale.eq(false))
        .filter(db::exists(
            db::table("mailbox_domains")
                .filter(col("mailbox_domains.id").eq(col("mailboxes.domain_id")))
                .filter(col("mailbox_domains.stale").eq(false)),
        ))
        .filter(shared_use(&authorization, &SharedColumns::of("mailboxes")))
        .order_by(Mailbox::group)
        .order_by(Mailbox::address)
        .get()
        .await?
        .into_iter()
        .map(|mailbox| json!({ "id": mailbox.id, "address": mailbox.address, "group": mailbox.group }))
        .collect();
    let domains: Vec<Value> = MailboxDomain::query()
        .filter(MailboxDomain::workspace_id.eq(&workspace.id))
        .filter(MailboxDomain::is_verified.eq(true))
        .filter(MailboxDomain::is_active.eq(true))
        .filter(MailboxDomain::stale.eq(false))
        .order_by(MailboxDomain::name)
        .get()
        .await?
        .into_iter()
        .map(|domain| json!({ "id": domain.id, "name": domain.name }))
        .collect();

    Ok(Json(json!({ "mailboxes": mailboxes, "domains": domains })))
}

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    let input: StoreFlow = request.validate().await?;
    ensure_distinct_source_ids(&input)?;
    if let Some(link) = &input.repo_link {
        ensure_workspace_integration(&workspace.id, &link.integration_id).await?;
    }

    let workspace_id = workspace.id.clone();
    let mut validated = shared::submitted(&request, &STORE_KEYS)?;
    if let Some(default_inputs) = shared::raw_default_inputs(&request) {
        validated.insert("default_inputs".to_owned(), default_inputs);
    }

    let create_data_tables = input.create_data_tables.present().copied().unwrap_or(false);
    let data_table_schemas = list(validated.remove("data_table_schemas"));
    let create_mailbox_watchers = input.create_mailbox_watchers.present().copied().unwrap_or(false);
    let mailbox_watcher_schemas = list(validated.remove("mailbox_watcher_schemas"));
    let mailbox_mappings = match validated.remove("mailbox_mappings") {
        Some(Value::Object(mappings)) => mappings,
        _ => Map::new(),
    };
    let snippet_schemas = list(validated.remove("snippet_schemas"));
    let snippet_schemas = if input.import_snippets.present().copied().unwrap_or(false) {
        snippet_schemas
    } else {
        Vec::new()
    };
    for key in ["create_data_tables", "create_mailbox_watchers", "import_snippets"] {
        validated.remove(key);
    }

    if validated.get("proxy_mode").is_none_or(Value::is_null) {
        validated.insert("proxy_mode".to_owned(), json!("none"));
    }
    let proxy_mode = text(validated.get("proxy_mode"));
    let source_type = validated
        .get("source_type")
        .and_then(Value::as_str)
        .unwrap_or("code")
        .to_owned();
    if source_type == "repository" {
        let rules = proxy_filters::normalize_json(validated.get("proxy_filter_rules"))?;
        validated.insert("proxy_filter_rules".to_owned(), rules);
    }
    if proxy_mode != "specific" {
        validated.insert("workspace_proxy_id".to_owned(), Value::Null);
    }
    if validated.contains_key("team_id") {
        let team_id =
            ownership::resolve_workspace_team_id(optional(&validated, "team_id").as_deref(), &workspace_id).await?;
        validated.insert("team_id".to_owned(), json!(team_id));
    }
    for key in ["folder_id", "workspace_folder_id"] {
        if validated.contains_key(key) {
            let folder_id =
                resolve_workspace_folder_id(optional(&validated, key).as_deref(), &workspace_id, key).await?;
            validated.insert(key.to_owned(), json!(folder_id));
        }
    }
    let requested_owner_id = validated
        .remove("owner_id")
        .and_then(|id| id.as_str().map(str::to_owned));

    let mut data = validated.clone();
    data.insert("workspace_id".to_owned(), json!(workspace_id));
    data.insert("owner_id".to_owned(), json!(user.id));
    if data.get("visibility").is_none_or(Value::is_null) {
        data.insert("visibility".to_owned(), json!("owner"));
    }
    let visibility = text(data.get("visibility"));
    if visibility == "owner"
        && let Some(requested_owner_id) = requested_owner_id
    {
        if !ownership::is_workspace_member(&workspace_id, &requested_owner_id).await? {
            return Err(laravel::abort(404));
        }
        let owner = resolve_owner_or_fail(&user, &workspace_id, &requested_owner_id).await?;
        data.insert("owner_id".to_owned(), json!(owner.id));
    }
    match visibility.as_str() {
        "workspace" => {
            data.insert("folder_id".to_owned(), Value::Null);
            data.insert("team_id".to_owned(), Value::Null);
        }
        "team" => {
            data.insert("folder_id".to_owned(), Value::Null);
            data.insert("team_id".to_owned(), json!(optional(&validated, "team_id")));
        }
        _ => {
            data.insert("workspace_folder_id".to_owned(), Value::Null);
            data.insert("team_id".to_owned(), Value::Null);
        }
    }
    let owner_id = text(data.get("owner_id"));
    let team_id = optional(&data, "team_id");
    assignment::validate(
        &workspace_id,
        &owner_id,
        &visibility,
        optional(&validated, "team_id").as_deref(),
        optional(&data, "folder_id").as_deref(),
        optional(&data, "workspace_folder_id").as_deref(),
    )
    .await?;

    if create_data_tables {
        user.authorize(DataTablePolicy::create, ()).await?;
    }
    if create_mailbox_watchers {
        feature_flags::abort_if_disabled("mailbox_enabled").await?;
        user.authorize(MailboxWatcherPolicy::create, ()).await?;
    }
    if !snippet_schemas.is_empty() {
        feature_flags::abort_if_disabled("snippets_enabled").await?;
    }
    let repo_link = input.repo_link.as_ref();
    let mut repository_integration = None;
    if source_type == "repository" {
        feature_flags::abort_if_disabled("vcs_enabled").await?;
        if let Some(link) = repo_link {
            repository_integration =
                Some(repository_link::available_integration(&workspace_id, &link.integration_id, &user).await?);
        }
    }

    let flow = db::transaction_with_attempts(3, async |_| {
        let mut data = data.clone();
        if source_type == "repository" && proxy_mode == "specific" {
            creation::ensure_proxy_usable(&user, &workspace_id, data.get("workspace_proxy_id")).await?;
        }

        if !snippet_schemas.is_empty() {
            let rewrites = snippet_import::import(
                &snippet_schemas,
                &user,
                &snippet_import::Owner {
                    workspace_id: &workspace_id,
                    owner_id: &owner_id,
                    scope: &visibility,
                    team_id: team_id.as_deref(),
                },
            )
            .await?;
            let code = data.get("code").and_then(Value::as_str).unwrap_or_default();
            data.insert("code".to_owned(), json!(snippet_references::code(code, &rewrites)));
            if let Some(graph) = data
                .get("nodal_graph")
                .filter(|graph| graph.is_object() || graph.is_array())
            {
                let graph = snippet_references::graph(Some(graph), &rewrites);
                data.insert("nodal_graph".to_owned(), json!(graph));
            }
        }

        if create_data_tables {
            let code = data.get("code").and_then(Value::as_str).map(str::to_owned);
            let graph = data
                .get("nodal_graph")
                .filter(|graph| graph.is_object() || graph.is_array())
                .cloned();
            let default_inputs = data.get("default_inputs").and_then(Value::as_object).cloned();
            let imported = data_table_import::import_with_content(
                &data_table_schemas,
                default_inputs.as_ref(),
                code.as_deref().unwrap_or_default(),
                graph.as_ref(),
                &user,
                &data_table_import::Owner {
                    workspace_id: &workspace_id,
                    owner_id: &owner_id,
                    visibility: &visibility,
                    team_id: team_id.as_deref(),
                },
            )
            .await?;
            data.insert("default_inputs".to_owned(), json!(imported.default_inputs));
            if code.is_some() {
                data.insert("code".to_owned(), json!(imported.code));
            }
            if graph.is_some() {
                data.insert("nodal_graph".to_owned(), json!(imported.nodal_graph));
            }
        }

        let mut watchers = Vec::new();
        if create_mailbox_watchers {
            let default_inputs = data.get("default_inputs").and_then(Value::as_object).cloned();
            let prepared = mailbox_watcher_import::prepare(
                &mailbox_watcher_schemas,
                &mailbox_mappings,
                default_inputs.as_ref(),
                &workspace_id,
                &user,
            )
            .await?;
            data.insert("default_inputs".to_owned(), json!(prepared.default_inputs));
            watchers = prepared.watchers;
        }

        let mut flow = if source_type == "repository" {
            persistence::create(&data).await?
        } else {
            creation::create(&data, &user, &workspace, false, Some(&owner_id)).await?
        };
        if create_mailbox_watchers {
            mailbox_watcher_import::create(&flow, &watchers).await?;
        }

        let current = flow.default_inputs.as_ref().and_then(Value::as_object).cloned();
        let cleared = input_resource_import::clear_unavailable(current.as_ref(), &flow, &user, &workspace).await?;
        if cleared != current {
            let changes = Map::from_iter([("default_inputs".to_owned(), json!(cleared))]);
            persistence::update(&mut flow, &changes).await?;
        }

        if source_type == "repository"
            && let Some(link) = repo_link
        {
            let integration = repository_integration.as_ref().ok_or_else(|| laravel::abort(422))?;
            FlowRepositoryLink::create()
                .flow_id(flow.id.clone())
                .integration_id(Some(integration.id.clone()))
                .repo_full_name(link.repo_full_name.clone())
                .branch(link.branch.clone())
                .file_path(link.file_path.clone().unwrap_or_default())
                .await?;
        }

        Ok(flow)
    })
    .await?;

    let url = shared::editor_url(&flow);
    if request.header("x-inertia").is_some() {
        request.session()?.flash("success", "Flow created.");
        return Ok(inertia::location(&url)?.into_response());
    }

    Ok(Redirect::to(url).with_success("Flow created.").into_response())
}

pub async fn show(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    request: Request,
) -> laravel::Result<Page> {
    ensure_in_workspace(&flow, &workspace.id)?;
    user.authorize(FlowPolicy::view, &flow).await?;
    let filters: Map<String, Value> = request.parse()?;

    editor::render(flow, &user, Value::Object(filters)).await
}

pub async fn update(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    request: Request,
) -> laravel::Result<Redirect> {
    let _input: UpdateFlow = request.validate().await?;
    ensure_in_workspace(&flow, &workspace.id)?;
    user.authorize(FlowPolicy::update, &flow).await?;

    let mut data = shared::submitted(&request, &UPDATE_KEYS)?;
    if let Some(default_inputs) = shared::raw_default_inputs(&request) {
        data.insert("default_inputs".to_owned(), default_inputs);
    }
    if let Some(rules) = data.get("proxy_filter_rules") {
        let rules = proxy_filters::normalize_json(Some(rules))?;
        data.insert("proxy_filter_rules".to_owned(), rules);
    }

    let proxy_mode = data
        .get("proxy_mode")
        .and_then(Value::as_str)
        .map_or_else(|| flow.proxy_mode.clone(), str::to_owned);
    let requested_proxy_id = match data.get("workspace_proxy_id") {
        Some(value) => attributes::integer(value),
        None => flow.workspace_proxy_id,
    };
    let proxy_configuration_changed = proxy_mode != flow.proxy_mode || requested_proxy_id != flow.workspace_proxy_id;
    if proxy_mode != "specific" {
        data.insert("workspace_proxy_id".to_owned(), Value::Null);
    }
    for key in ["folder_id", "workspace_folder_id"] {
        if data.contains_key(key) {
            let folder_id =
                resolve_workspace_folder_id(optional(&data, key).as_deref(), &flow.workspace_id, key).await?;
            data.insert(key.to_owned(), json!(folder_id));
        }
    }

    let visibility_changed = data
        .get("visibility")
        .and_then(Value::as_str)
        .is_some_and(|visibility| visibility != flow.visibility);
    let folder_changed = data.contains_key("folder_id") && optional(&data, "folder_id") != flow.folder_id;
    let workspace_folder_changed =
        data.contains_key("workspace_folder_id") && optional(&data, "workspace_folder_id") != flow.workspace_folder_id;
    if visibility_changed || folder_changed || workspace_folder_changed {
        user.authorize(FlowPolicy::manage_scope, &flow).await?;
    }

    match optional(&data, "owner_id") {
        Some(requested) => {
            let owner_id =
                ownership::resolve_owner_id(&user, &flow.workspace_id, &flow.owner_id, Some(&requested), "owner_id")
                    .await?;
            data.insert("owner_id".to_owned(), json!(owner_id));
        }
        None => {
            data.remove("owner_id");
        }
    }
    if optional(&data, "owner_id").is_some_and(|owner_id| owner_id != flow.owner_id)
        && flow.visibility == "owner"
        && !data.contains_key("folder_id")
    {
        data.insert("folder_id".to_owned(), Value::Null);
    }

    let owner_id = optional(&data, "owner_id").unwrap_or_else(|| flow.owner_id.clone());
    let visibility = data
        .get("visibility")
        .and_then(Value::as_str)
        .map_or_else(|| flow.visibility.clone(), str::to_owned);
    let folder_id = if data.contains_key("folder_id") {
        optional(&data, "folder_id")
    } else {
        flow.folder_id.clone()
    };
    let workspace_folder_id = if data.contains_key("workspace_folder_id") {
        optional(&data, "workspace_folder_id")
    } else {
        flow.workspace_folder_id.clone()
    };
    assignment::validate(
        &flow.workspace_id,
        &owner_id,
        &visibility,
        flow.team_id.as_deref(),
        folder_id.as_deref(),
        workspace_folder_id.as_deref(),
    )
    .await?;

    apply_limits(&flow, &workspace, &mut data).await?;

    let has_library_schema = flow
        .library_namespace
        .as_deref()
        .is_some_and(|namespace| !namespace.is_empty() && namespace != "0")
        && (flow
            .blueprint_input_definitions
            .as_ref()
            .is_some_and(|definitions| definitions.is_array() || definitions.is_object())
            || flow.flow_type == "code");
    if has_library_schema && let Some(default_inputs) = data.get("default_inputs") {
        let definitions = input_schemas::current_definitions(&flow, None);
        if !definitions.is_empty() {
            let values = if default_inputs.is_object() || default_inputs.is_array() {
                default_inputs.clone()
            } else {
                Value::Array(Vec::new())
            };
            let sanitized = input_schemas::sanitize(&definitions, &values);
            let sanitized = if sanitized.is_empty() {
                Value::Null
            } else {
                Value::Object(sanitized)
            };
            data.insert("default_inputs".to_owned(), sanitized);
        }
    }

    db::transaction_with_attempts(3, async |_| {
        if proxy_mode == "specific" && proxy_configuration_changed {
            let Some(proxy_id) = requested_proxy_id else {
                return Err(InvalidInput::new().with("workspace_proxy_id", "Select a proxy.").into());
            };
            creation::ensure_proxy_usable(&user, &flow.workspace_id, Some(&json!(proxy_id))).await?;
        }
        let mut flow = flow.clone();
        placement::update_attributes(&mut flow, &data).await
    })
    .await?;

    Ok(back_with_success("Flow updated."))
}

#[laravel::input]
#[validate(authenticated)]
pub struct DestroyFlow {
    redirect_url: Option<String>,
}

pub async fn destroy(
    CurrentContext { user, .. }: CurrentContext,
    flow: Flow,
    request: Request,
) -> laravel::Result<Redirect> {
    user.authorize(FlowPolicy::delete, &flow).await?;
    let input: DestroyFlow = request.validate().await?;

    let deleted = db::transaction_with_attempts(3, async |_| {
        let Some(locked) = Flow::query()
            .filter(Flow::id.eq(&flow.id))
            .lock_for_update()
            .first()
            .await?
        else {
            return Ok(false);
        };
        if persistence::has_active_runs(std::slice::from_ref(&locked.id)).await? {
            return Ok(false);
        }
        persistence::delete(locked).await?;

        Ok(true)
    })
    .await?;
    if !deleted {
        return Ok(back_with_error(
            "Cannot delete a flow with an active or cancellation-requested run.",
        ));
    }

    let url = input
        .redirect_url
        .filter(|url| url == "/flows" || url.starts_with("/flows?"))
        .unwrap_or_else(|| "/flows".to_owned());

    Ok(Redirect::to(url).with_success("Flow deleted."))
}

async fn flow_rules(rules: Rules, workspace_id: &str) -> laravel::Result<Rules> {
    let queues = laravel::config()
        .section::<crate::config::puppetflow::Puppetflow>()
        .queues_counter;

    Ok(rules
        .field(
            "visibility",
            [Rule::one_of(feature_flags::allowed_scopes("owner").await?)],
        )
        .field("queue_index", [Rule::max_value(queues)])
        .field(
            "workspace_proxy_id",
            [Rule::exists(WorkspaceProxy::id).filter(WorkspaceProxy::workspace_id.eq(workspace_id))],
        ))
}

fn current_workspace_id(request: &Request) -> laravel::Result<String> {
    Ok(request
        .session()?
        .get::<String>(session::CURRENT_WORKSPACE)
        .unwrap_or_default())
}

fn ensure_distinct_source_ids(input: &StoreFlow) -> laravel::Result<()> {
    let lists: [(&str, Vec<&str>); 3] = [
        (
            "data_table_schemas",
            input
                .data_table_schemas
                .iter()
                .flatten()
                .map(|schema| schema.source_id.as_str())
                .collect(),
        ),
        (
            "mailbox_watcher_schemas",
            input
                .mailbox_watcher_schemas
                .iter()
                .flatten()
                .map(|schema| schema.source_id.as_str())
                .collect(),
        ),
        (
            "snippet_schemas",
            input
                .snippet_schemas
                .iter()
                .flatten()
                .map(|schema| schema.source_id.as_str())
                .collect(),
        ),
    ];

    let mut errors = InvalidInput::new();
    let mut failed = false;
    for (list, ids) in lists {
        for (index, id) in ids.iter().enumerate() {
            if ids.iter().filter(|other| *other == id).count() > 1 {
                let attribute = format!("{list}.{index}.source_id");
                let message = format!("The {} field has a duplicate value.", attribute.replace('_', " "));
                errors = errors.with(&attribute, message);
                failed = true;
            }
        }
    }

    if failed { Err(errors.into()) } else { Ok(()) }
}

async fn ensure_workspace_integration(workspace_id: &str, integration_id: &str) -> laravel::Result<()> {
    let exists = Integration::query()
        .filter(Integration::workspace_id.eq(workspace_id))
        .filter(Integration::id.eq(integration_id))
        .exists()
        .await?;
    if !exists {
        return Err(InvalidInput::new()
            .with(
                "repo_link.integration_id",
                "The selected repo link.integration id is invalid.",
            )
            .into());
    }

    Ok(())
}

/// Caps the run limits a flow asks for by its workspace and the instance limits.
async fn apply_limits(flow: &Flow, workspace: &Workspace, data: &mut Map<String, Value>) -> laravel::Result<()> {
    if let Some(limit) = data.get("runs_retention_limit").and_then(attributes::integer) {
        let max = smallest_positive(
            feature_flags::maximum_retention_limit().await?,
            i64::from(workspace.runs_retention_max).max(0),
        );
        if max > 0 {
            let limit = if limit > 0 { limit.min(max) } else { max };
            data.insert("runs_retention_limit".to_owned(), json!(limit));
        }
    }

    if let Some(timeout) = data.get("timeout_seconds").and_then(attributes::integer) {
        let max = EffectiveSettings::new(flow, Some(workspace))
            .max_timeout_seconds()
            .await?;
        if max > 0 {
            let timeout = if timeout > 0 { timeout.min(max) } else { max };
            data.insert("timeout_seconds".to_owned(), json!(timeout));
        }
    }

    if let Some(retries) = data.get("max_retries").and_then(attributes::integer) {
        let global_max = feature_flags::maximum_retries_limit().await?;
        let configured_max = i64::from(workspace.max_retries_max).max(0);
        let max = if configured_max > 0 {
            configured_max.min(global_max)
        } else {
            global_max
        };
        let retries = if configured_max > 0 && retries == 0 {
            max
        } else {
            retries.min(max)
        };
        data.insert("max_retries".to_owned(), json!(retries));
    }

    Ok(())
}

fn smallest_positive(left: i64, right: i64) -> i64 {
    [left, right].into_iter().filter(|limit| *limit > 0).min().unwrap_or(0)
}

fn list(value: Option<Value>) -> Vec<Value> {
    match value {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

fn text(value: Option<&Value>) -> String {
    value.map(persistence::text).unwrap_or_default()
}

fn optional(data: &Map<String, Value>, key: &str) -> Option<String> {
    data.get(key).and_then(persistence::optional_text)
}
