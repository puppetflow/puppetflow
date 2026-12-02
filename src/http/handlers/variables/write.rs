use laravel::db;
use laravel::http::StatusCode;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Rule, Rules, Sometimes, ValidatesRequest, invalid};
use serde_json::{Map, Value, json};

use crate::enums::IntegrationCategoryEnum;
use crate::http::{CurrentContext, FlashMessage};
use crate::models::{Integration, User, UserVariable};
use crate::proprietary::authorization::assignment;
use crate::proprietary::dto::user_variable::VaultReferenceInput;
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::policies::{IntegrationPolicy, UserVariablePolicy};
use crate::proprietary::services::feature_flags;
use crate::rules::DistinctItem;
use crate::services::explorer::ownership;
use crate::support::crypt::SafeEncrypted;
use crate::support::ids;

use super::pages::STRUCTURED_TYPES;

pub(super) const MCP_CREDENTIALS: &str = "mcp_credentials";
const VAULT_FIELDS: [&str; 8] = [
    "vault_provider",
    "vault_integration_id",
    "vault_vault_id",
    "vault_vault_name",
    "vault_item_id",
    "vault_item_name",
    "vault_field_label",
    "vault_field_type",
];

#[laravel::input]
pub struct StoreVariable {
    #[validate(required, max_length(255))]
    key: String,
    value: Option<String>,
    #[validate(required, one_of("text", "secret", "object", "array", "json", "vault", "otp"))]
    #[serde(rename = "type")]
    kind: String,
    #[validate(max_length(100))]
    group: Option<String>,
    scope: Sometimes<String>,
    team_id: Option<String>,
    #[validate(required_if(kind, "vault"))]
    vault_provider: Option<String>,
    #[validate(required_if(kind, "vault"))]
    vault_integration_id: Option<String>,
    #[validate(required_if(kind, "vault"))]
    vault_vault_id: Option<String>,
    #[validate(max_length(255))]
    vault_vault_name: Option<String>,
    #[validate(required_if(kind, "vault"))]
    vault_item_id: Option<String>,
    #[validate(max_length(255))]
    vault_item_name: Option<String>,
    #[validate(required_if(kind, "vault"))]
    vault_field_label: Option<String>,
    vault_field_type: Option<String>,
    #[validate(exists(User::id))]
    user_id: Option<String>,
}

impl ValidatesRequest for StoreVariable {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        scope_rule(rules).await
    }
}

#[laravel::input]
pub struct ImportVariables {
    #[validate(required, min_items(1), max_items(500))]
    variables: Vec<ImportedVariable>,
    #[validate(max_length(100))]
    group: Option<String>,
    scope: Sometimes<String>,
    team_id: Option<String>,
    #[validate(exists(User::id))]
    user_id: Option<String>,
}

#[laravel::input]
pub struct ImportedVariable {
    #[validate(required, max_length(255), DistinctItem)]
    key: String,
    value: Option<String>,
    #[validate(required, one_of("text", "secret", "object", "array", "json"))]
    #[serde(rename = "type")]
    kind: String,
}

impl ValidatesRequest for ImportVariables {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        scope_rule(rules).await
    }
}

#[laravel::input]
pub struct UpdateVariable {
    #[validate(max_length(255))]
    key: Sometimes<String>,
    value: Sometimes<Option<String>>,
    #[validate(one_of("text", "secret", "mcp_credentials", "object", "array", "json", "vault", "otp"))]
    #[serde(rename = "type")]
    kind: Sometimes<String>,
    #[validate(max_length(100))]
    group: Sometimes<Option<String>>,
    scope: Sometimes<String>,
    team_id: Sometimes<Option<String>>,
    vault_provider: Sometimes<Option<String>>,
    vault_integration_id: Sometimes<Option<String>>,
    vault_vault_id: Sometimes<Option<String>>,
    #[validate(max_length(255))]
    vault_vault_name: Sometimes<Option<String>>,
    vault_item_id: Sometimes<Option<String>>,
    #[validate(max_length(255))]
    vault_item_name: Sometimes<Option<String>>,
    vault_field_label: Sometimes<Option<String>>,
    vault_field_type: Sometimes<Option<String>>,
    #[validate(exists(User::id))]
    user_id: Sometimes<Option<String>>,
}

impl ValidatesRequest for UpdateVariable {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        scope_rule(rules).await
    }
}

async fn scope_rule(rules: Rules) -> laravel::Result<Rules> {
    Ok(rules.field("scope", [Rule::one_of(feature_flags::allowed_scopes("user").await?)]))
}

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("variables_enabled").await?;
    let expects_json = request.expects_json();
    let mut input: StoreVariable = request.validate().await?;

    let scope = input.scope.present().cloned().unwrap_or_else(|| "user".to_owned());
    let workspace_id = workspace.id.as_str();
    let team_id = ownership::resolve_workspace_team_id(input.team_id.as_deref(), workspace_id).await?;

    if scope == "team" {
        ensure_team(team_id.as_deref(), workspace_id).await?;
    }

    if STRUCTURED_TYPES.contains(&input.kind.as_str())
        && !is_valid_structured_value(&input.kind, input.value.as_deref().unwrap_or_default())
    {
        invalid!(value => format!("Value must be a valid {}.", input.kind));
    }

    if input.kind == "vault" {
        let integration_id = resolve_vault_integration_id(
            &user,
            workspace_id,
            input.vault_integration_id.as_deref().unwrap_or_default(),
        )
        .await?;
        input.vault_integration_id = Some(integration_id);
        let reference = VaultReferenceInput::from_validated(&store_vault_fields(&input), None)?;
        input.value = Some(reference.to_reference());
    }

    let owner_id =
        ownership::resolve_owner_id(&user, workspace_id, &user.id, input.user_id.as_deref(), "user_id").await?;

    if !assignment::owner_satisfies_scope(workspace_id, &owner_id, &scope, team_id.as_deref()).await? {
        invalid!(user_id => owner_scope_error(&scope));
    }

    let variable = create!(UserVariable {
        id: ids::generate(UserVariable::ID_PREFIX),
        key: input.key,
        value: SafeEncrypted::new(input.value.unwrap_or_default())?,
        kind: input.kind,
        team_id: if scope == "team" { team_id } else { None },
        scope: scope,
        group: input.group.filter(|group| !group.is_empty()),
        vault_provider: input.vault_provider,
        vault_integration_id: input.vault_integration_id,
        vault_vault_id: input.vault_vault_id,
        vault_vault_name: input.vault_vault_name,
        vault_item_id: input.vault_item_id,
        vault_item_name: input.vault_item_name,
        vault_field_label: input.vault_field_label,
        vault_field_type: input.vault_field_type,
        user_id: owner_id,
        workspace_id: workspace_id,
    })
    .await?;

    if expects_json {
        return Ok((
            StatusCode::CREATED,
            Json(json!({
                "variable": {
                    "id": variable.id,
                    "key": variable.key,
                    "type": variable.kind,
                    "scope": variable.scope,
                },
            })),
        )
            .into_response());
    }

    Ok(Redirect::back().with_success("Variable created.").into_response())
}

pub async fn import(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("variables_enabled").await?;
    let input: ImportVariables = request.validate().await?;

    let mut errors = InvalidInput::new();
    let mut duplicated = false;
    for (index, variable) in input.variables.iter().enumerate() {
        let duplicates = input.variables.iter().filter(|other| other.key == variable.key).count();
        if duplicates > 1 {
            errors = errors.with(
                format!("variables.{index}.key"),
                format!("The variables.{index}.key field has a duplicate value."),
            );
            duplicated = true;
        }
    }
    if duplicated {
        return Err(errors.into());
    }

    let workspace_id = workspace.id.as_str();
    let team_id = ownership::resolve_workspace_team_id(input.team_id.as_deref(), workspace_id).await?;
    let scope = input.scope.present().cloned().unwrap_or_else(|| "user".to_owned());
    let team_id = if scope == "team" { team_id } else { None };

    if scope == "team" {
        ensure_team(team_id.as_deref(), workspace_id).await?;
    }

    let owner_id =
        ownership::resolve_owner_id(&user, workspace_id, &user.id, input.user_id.as_deref(), "user_id").await?;
    if !assignment::owner_satisfies_scope(workspace_id, &owner_id, &scope, team_id.as_deref()).await? {
        return Ok(import_failure(json!({ "user_id": owner_scope_error(&scope) })));
    }

    let mut errors = Map::new();
    for (index, variable) in input.variables.iter().enumerate() {
        if STRUCTURED_TYPES.contains(&variable.kind.as_str())
            && !is_valid_structured_value(&variable.kind, variable.value.as_deref().unwrap_or_default())
        {
            errors.insert(
                format!("variables.{index}.value"),
                Value::String(format!(
                    "The value for {} must be a valid {}.",
                    variable.key, variable.kind
                )),
            );
        }
    }
    if !errors.is_empty() {
        return Ok(import_failure(Value::Object(errors)));
    }

    let count = input.variables.len();
    let group = input.group.filter(|group| !group.is_empty());
    db::transaction(async |_| {
        for variable in &input.variables {
            create!(UserVariable {
                id: ids::generate(UserVariable::ID_PREFIX),
                key: &variable.key,
                value: SafeEncrypted::new(variable.value.clone().unwrap_or_default())?,
                kind: &variable.kind,
                scope: &scope,
                team_id: team_id.clone(),
                group: group.clone(),
                user_id: &owner_id,
                workspace_id: workspace_id,
            })
            .await?;
        }

        Ok(())
    })
    .await?;

    Ok(Json(json!({
        "message": format!("{count} variable(s) imported."),
        "count": count,
    }))
    .into_response())
}

pub async fn update(
    CurrentContext { user, .. }: CurrentContext,
    mut variable: UserVariable,
    request: Request,
) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("variables_enabled").await?;
    feature_flags::abort_if_stale(variable.stale)?;
    user.authorize(UserVariablePolicy::update, &variable).await?;
    if variable.kind == MCP_CREDENTIALS {
        invalid!("type" => "MCP Credentials must be updated through their dedicated form.");
    }

    let mut input: UpdateVariable = request.validate().await?;
    if let Sometimes::Present(kind) = &input.kind
        && (kind == MCP_CREDENTIALS) != (variable.kind == MCP_CREDENTIALS)
    {
        invalid!("type" => "MCP credential variables can only be managed from an MCP Client Tool.");
    }

    let workspace_id = variable.workspace_id.clone();
    if let Sometimes::Present(team_id) = &input.team_id {
        input.team_id =
            Sometimes::Present(ownership::resolve_workspace_team_id(team_id.as_deref(), &workspace_id).await?);
    }

    let scope_changed = input.scope.present().is_some_and(|scope| *scope != variable.scope);
    let team_changed = input
        .team_id
        .present()
        .is_some_and(|team_id| *team_id != variable.team_id);
    if scope_changed || team_changed {
        user.authorize(UserVariablePolicy::manage_scope, &variable).await?;
    }

    match input.scope.present().map(String::as_str) {
        Some("team") => {
            let team_id = input.team_id.present().cloned().flatten();
            ensure_team(team_id.as_deref(), &workspace_id).await?;
        }
        Some(_) => input.team_id = Sometimes::Present(None),
        None => {}
    }

    let owner_id = ownership::resolve_owner_id(
        &user,
        &workspace_id,
        &variable.user_id,
        input.user_id.present().and_then(Option::as_deref),
        "user_id",
    )
    .await?;

    let kind = input.kind.present().cloned().unwrap_or_else(|| variable.kind.clone());
    if let Some(Some(value)) = input.value.present()
        && STRUCTURED_TYPES.contains(&kind.as_str())
        && !is_valid_structured_value(&kind, value)
    {
        return Ok(back_with_errors("value", format!("Value must be a valid {kind}.")));
    }

    if ["secret", MCP_CREDENTIALS, "otp"].contains(&kind.as_str())
        && matches!(input.value.present(), Some(Some(value)) if value.is_empty())
    {
        if kind != variable.kind {
            return Ok(back_with_errors(
                "value",
                "A value is required when changing to a protected variable type.",
            ));
        }

        input.value = Sometimes::Missing;
    }

    if kind == "vault" && filled(&input.vault_provider) {
        if filled(&input.vault_integration_id) {
            let requested = input
                .vault_integration_id
                .present()
                .cloned()
                .flatten()
                .unwrap_or_default();
            let integration_id = resolve_vault_integration_id(&user, &workspace_id, &requested).await?;
            input.vault_integration_id = Sometimes::Present(Some(integration_id));
        }
        let reference = VaultReferenceInput::from_validated(
            &update_vault_fields(&input),
            variable.vault_integration_id.as_deref(),
        )?;
        if !matches!(input.vault_integration_id.present(), Some(Some(_))) {
            ensure_vault_integration_available(&user, &workspace_id, &reference.integration_id).await?;
        }
        input.value = Sometimes::Present(Some(reference.to_reference()));
    } else if kind != "vault" {
        input.vault_provider = Sometimes::Present(None);
        input.vault_integration_id = Sometimes::Present(None);
        input.vault_vault_id = Sometimes::Present(None);
        input.vault_vault_name = Sometimes::Present(None);
        input.vault_item_id = Sometimes::Present(None);
        input.vault_item_name = Sometimes::Present(None);
        input.vault_field_label = Sometimes::Present(None);
        input.vault_field_type = Sometimes::Present(None);
    }

    let target_scope = input.scope.present().cloned().unwrap_or_else(|| variable.scope.clone());
    let target_team_id = (target_scope == "team")
        .then(|| match input.team_id.present() {
            Some(Some(team_id)) => Some(team_id.clone()),
            _ => variable.team_id.clone(),
        })
        .flatten();
    let reassigned = target_scope != variable.scope
        || owner_id != variable.user_id
        || (target_scope == "team" && target_team_id != variable.team_id);
    if reassigned
        && !assignment::owner_satisfies_scope(&workspace_id, &owner_id, &target_scope, target_team_id.as_deref())
            .await?
    {
        return Ok(back_with_errors("user_id", owner_scope_error(&target_scope)));
    }

    let mut update = variable.update();
    if let Sometimes::Present(key) = input.key {
        update = update.key(key);
    }
    if let Sometimes::Present(Some(value)) = input.value {
        update = update.value(SafeEncrypted::new(value)?);
    }
    if let Sometimes::Present(kind) = input.kind {
        update = update.kind(kind);
    }
    if let Sometimes::Present(group) = input.group {
        update = update.group(group.filter(|group| !group.is_empty()));
    }
    if let Sometimes::Present(scope) = input.scope {
        update = update.scope(scope);
    }
    if let Sometimes::Present(team_id) = input.team_id {
        update = update.team_id(team_id);
    }
    if !input.user_id.is_missing() {
        update = update.user_id(owner_id);
    }
    macro_rules! vault_columns {
        ($($column:ident),*) => {
            $(if let Sometimes::Present(value) = input.$column {
                update = update.$column(value);
            })*
        };
    }
    vault_columns!(
        vault_provider,
        vault_integration_id,
        vault_vault_id,
        vault_vault_name,
        vault_item_id,
        vault_item_name,
        vault_field_label,
        vault_field_type
    );
    update.await?;

    Ok(Redirect::back().with_success("Variable updated."))
}

fn import_failure(errors: Value) -> Response {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({
            "message": "Some variables could not be imported.",
            "errors": errors,
        })),
    )
        .into_response()
}

fn back_with_errors(field: &str, message: impl Into<String>) -> Redirect {
    Redirect::back().with_errors(InvalidInput::new().with(field, message.into()))
}

fn filled(value: &Sometimes<Option<String>>) -> bool {
    matches!(value.present(), Some(Some(value)) if !value.is_empty())
}

async fn ensure_team(team_id: Option<&str>, workspace_id: &str) -> laravel::Result<()> {
    let Some(team_id) = team_id.filter(|team_id| !team_id.is_empty()) else {
        return Err(laravel::abort_with(422, "A team must be selected."));
    };

    let exists = WorkspaceTeam::query()
        .filter(WorkspaceTeam::id.eq(team_id))
        .filter(WorkspaceTeam::workspace_id.eq(workspace_id))
        .exists()
        .await?;

    laravel::abort_if(!exists, 404)
}

pub(super) fn owner_scope_error(scope: &str) -> &'static str {
    if scope == "team" {
        "The owner must be a member of the selected team."
    } else {
        "The owner must be a member of this workspace."
    }
}

pub(super) fn is_valid_structured_value(kind: &str, value: &str) -> bool {
    let Ok(decoded) = serde_json::from_str::<Value>(value) else {
        return false;
    };

    match kind {
        "object" => decoded.is_object(),
        "array" => decoded.is_array(),
        "json" => decoded.is_object() || decoded.is_array(),
        _ => false,
    }
}

async fn available_vault_integration(workspace_id: &str, id: &str) -> laravel::Result<Option<Integration>> {
    feature_flags::abort_if_disabled("vaults_enabled").await?;

    Integration::query()
        .filter(Integration::workspace_id.eq(workspace_id))
        .filter(Integration::id.eq(id))
        .filter(Integration::category.eq(IntegrationCategoryEnum::Vault))
        .filter(Integration::is_active.eq(true))
        .filter(Integration::stale.eq(false))
        .first()
        .await
}

async fn ensure_vault_integration_available(user: &User, workspace_id: &str, id: &str) -> laravel::Result<()> {
    let integration = available_vault_integration(workspace_id, id).await?.or_abort(404)?;

    user.authorize(IntegrationPolicy::r#use, &integration).await
}

async fn resolve_vault_integration_id(user: &User, workspace_id: &str, id: &str) -> laravel::Result<String> {
    let Some(integration) = available_vault_integration(workspace_id, id).await? else {
        invalid!(vault_integration_id => "The selected vault integration is unavailable.");
    };
    user.authorize(IntegrationPolicy::r#use, &integration).await?;

    Ok(integration.id)
}

fn store_vault_fields(input: &StoreVariable) -> Map<String, Value> {
    let values = [
        &input.vault_provider,
        &input.vault_integration_id,
        &input.vault_vault_id,
        &input.vault_vault_name,
        &input.vault_item_id,
        &input.vault_item_name,
        &input.vault_field_label,
        &input.vault_field_type,
    ];

    VAULT_FIELDS
        .iter()
        .zip(values)
        .map(|(field, value)| ((*field).to_owned(), json!(value)))
        .collect()
}

fn update_vault_fields(input: &UpdateVariable) -> Map<String, Value> {
    let values = [
        &input.vault_provider,
        &input.vault_integration_id,
        &input.vault_vault_id,
        &input.vault_vault_name,
        &input.vault_item_id,
        &input.vault_item_name,
        &input.vault_field_label,
        &input.vault_field_type,
    ];

    VAULT_FIELDS
        .iter()
        .zip(values)
        .filter_map(|(field, value)| value.present().map(|value| ((*field).to_owned(), json!(value))))
        .collect()
}
