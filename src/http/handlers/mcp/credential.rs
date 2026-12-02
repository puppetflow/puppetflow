use laravel::db;
use laravel::http::StatusCode;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::{Rule, Rules, Sometimes, ValidatesRequest, invalid};
use serde_json::{Map, Value, json};

use crate::http::CurrentContext;
use crate::models::{McpCredential, User, UserVariable};
use crate::proprietary::authorization::visibility::{self, SharedColumns};
use crate::proprietary::authorization::{AuthorizationContext, assignment};
use crate::proprietary::policies::{McpCredentialPolicy, UserVariablePolicy};
use crate::proprietary::services::feature_flags;
use crate::services::explorer::ownership;
use crate::services::mcp::{client, credential as credential_config, header_validator, oauth};
use crate::services::variable::resolver;
use crate::support::crypt::SafeEncrypted;
use crate::support::ids;

const MCP_CREDENTIALS: &str = "mcp_credentials";
const OAUTH_ONLY: &str = "This credential does not use MCP OAuth2.";

#[laravel::query]
pub struct VariableReference {
    credential_variable_id: Option<String>,
}

#[laravel::input]
pub struct CredentialInput {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required, one_of("bearer", "header", "multipleHeaders", "mcpOAuth2"))]
    authentication: String,
    scope: Option<String>,
    team_id: Option<String>,
    #[validate(exists(User::id))]
    user_id: Option<String>,
    is_active: Option<bool>,
    #[validate(max_length(255))]
    variable_key: Option<String>,
    #[validate(max_length(100))]
    variable_group: Sometimes<Option<String>>,
    config: CredentialConfig,
}

#[laravel::input]
pub struct CredentialConfig {
    #[validate(required, url("http", "https"), max_length(2048))]
    endpoint: String,
    #[validate(required, one_of("httpStreamable", "sse"))]
    transport: String,
    #[validate(max_length(16384))]
    token: Sometimes<Option<String>>,
    #[validate(max_length(255))]
    name: Sometimes<Option<String>>,
    #[validate(max_length(16384))]
    value: Sometimes<Option<String>>,
    #[validate(max_items(50))]
    headers: Sometimes<Option<Vec<CredentialHeader>>>,
    #[validate(max_length(2048))]
    client_id: Sometimes<Option<String>>,
    #[validate(max_length(16384))]
    client_secret: Sometimes<Option<String>>,
    scopes: Sometimes<Option<Value>>,
}

#[laravel::input]
pub struct CredentialHeader {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(present, max_length(16384))]
    value: Option<String>,
}

impl ValidatesRequest for CredentialInput {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("scope", [Rule::one_of(feature_flags::allowed_scopes("user").await?)]))
    }
}

impl CredentialConfig {
    /// The submitted config keys, as Laravel's `validated()` keeps them.
    fn into_map(self) -> Map<String, Value> {
        let mut config = Map::new();
        config.insert("endpoint".into(), Value::String(self.endpoint));
        config.insert("transport".into(), Value::String(self.transport));
        for (key, value) in [
            ("token", self.token),
            ("name", self.name),
            ("value", self.value),
            ("client_id", self.client_id),
            ("client_secret", self.client_secret),
        ] {
            if let Sometimes::Present(value) = value {
                config.insert(key.into(), value.map_or(Value::Null, Value::String));
            }
        }
        if let Sometimes::Present(headers) = self.headers {
            let headers = headers.map(|headers| {
                headers
                    .into_iter()
                    .map(|header| json!({ "name": header.name, "value": header.value }))
                    .collect()
            });
            config.insert("headers".into(), headers.map_or(Value::Null, Value::Array));
        }
        if let Sometimes::Present(scopes) = self.scopes {
            config.insert("scopes".into(), scopes.unwrap_or(Value::Null));
        }

        config
    }
}

/// A credential form after validation, with the defaults PHP fills in.
struct ValidatedCredential {
    name: String,
    authentication: String,
    scope: String,
    team_id: Option<String>,
    user_id: Option<String>,
    is_active: bool,
    variable_key: Option<String>,
    variable_group: Sometimes<Option<String>>,
    config: Map<String, Value>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct DiscoverTools {
    #[validate(required, exists(UserVariable::id))]
    credential_variable_id: String,
    #[validate(min_value(1), max_value(900000))]
    timeout: Option<i64>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct BeginOAuth {
    dynamic_registration: Option<bool>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct BeginOAuthFromVariable {
    #[validate(required)]
    credential_variable_id: String,
    dynamic_registration: Option<bool>,
}

#[laravel::query]
pub struct OAuthCallback {
    #[validate(required, max_length(255))]
    state: String,
    #[validate(required_without(error), max_length(4096))]
    code: Option<String>,
    #[validate(required_without(code), max_length(255))]
    error: Option<String>,
    #[validate(max_length(2048))]
    error_description: Option<String>,
}

pub async fn show_from_variable(
    context: CurrentContext,
    Query(query): Query<VariableReference>,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;
    let Some(credential_variable_id) = query.credential_variable_id else {
        invalid!(credential_variable_id => "The credential variable id field is required.");
    };
    let variable = UserVariable::query()
        .filter(UserVariable::id.eq(&credential_variable_id))
        .filter(UserVariable::workspace_id.eq(&context.workspace.id))
        .filter(UserVariable::kind.eq(MCP_CREDENTIALS))
        .filter(UserVariable::stale.eq(false))
        .first()
        .await?
        .or_abort(404)?;
    context.user.authorize(UserVariablePolicy::update, &variable).await?;
    let credential = credential_from_variable(&context, &credential_variable_id).await?;
    context.user.authorize(McpCredentialPolicy::update, &credential).await?;

    let mut public = public_credential(&credential);
    public.insert("config".into(), editable_config(&credential).await?);

    Ok(Json(json!({
        "credential": public,
        "variable": public_variable(&variable),
    }))
    .into_response())
}

pub async fn store(context: CurrentContext, request: Request) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;
    let CurrentContext { user, workspace, .. } = &context;
    let validated = validate_credential(request.validate().await?, None).await?;
    let workspace_id = workspace.id.as_str();
    let owner_id =
        ownership::resolve_owner_id(user, workspace_id, &user.id, validated.user_id.as_deref(), "user_id").await?;
    let team_id = if validated.scope == "team" {
        ownership::resolve_workspace_team_id(validated.team_id.as_deref(), workspace_id).await?
    } else {
        None
    };
    assignment::validate(
        workspace_id,
        &owner_id,
        &validated.scope,
        team_id.as_deref(),
        None,
        None,
    )
    .await?;
    if validated.variable_key.is_some() {
        feature_flags::abort_if_disabled("variables_enabled").await?;
    }

    let (credential, variable) = db::transaction(async |_| {
        let credential = create!(McpCredential {
            id: ids::generate(McpCredential::ID_PREFIX),
            workspace_id: workspace_id,
            user_id: &owner_id,
            team_id: team_id.clone(),
            name: &validated.name,
            authentication: &validated.authentication,
            scope: &validated.scope,
            is_active: validated.is_active,
        })
        .await?;
        credential_config::store_config(&credential, validated.config.clone()).await?;

        let variable = match &validated.variable_key {
            Some(key) => Some(
                create!(UserVariable {
                    id: ids::generate(UserVariable::ID_PREFIX),
                    workspace_id: workspace_id,
                    user_id: &owner_id,
                    team_id: team_id.clone(),
                    key: key,
                    value: SafeEncrypted::new(credential.id.clone())?,
                    kind: MCP_CREDENTIALS,
                    scope: &validated.scope,
                    group: validated.variable_group.present().cloned().flatten(),
                })
                .await?,
            ),
            None => None,
        };

        Ok((credential, variable))
    })
    .await?;

    let mut body = Map::new();
    body.insert("credential".into(), Value::Object(public_credential(&credential)));
    if let Some(variable) = &variable {
        body.insert("variable".into(), public_variable(variable));
    }

    Ok((StatusCode::CREATED, Json(Value::Object(body))).into_response())
}

pub async fn update_from_variable(
    context: CurrentContext,
    mut variable: UserVariable,
    request: Request,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;
    feature_flags::abort_if_disabled("variables_enabled").await?;
    feature_flags::abort_if_stale(variable.stale)?;
    laravel::abort_unless(
        variable.workspace_id == context.workspace.id && variable.kind == MCP_CREDENTIALS,
        404,
    )?;
    let user = &context.user;
    user.authorize(UserVariablePolicy::update, &variable).await?;
    let mut credential = credential_from_variable(&context, &variable.id).await?;
    user.authorize(McpCredentialPolicy::update, &credential).await?;
    if credential.user_id != variable.user_id {
        return Err(laravel::abort_with(
            409,
            "The credential owner does not match its variable.",
        ));
    }

    let existing_config = credential_config::config(&credential).await?;
    let validated = validate_credential(request.validate().await?, Some((&credential, &existing_config))).await?;
    let workspace_id = credential.workspace_id.clone();
    let owner_id = ownership::resolve_owner_id(
        user,
        &workspace_id,
        &credential.user_id,
        validated.user_id.as_deref(),
        "user_id",
    )
    .await?;
    let team_id = if validated.scope == "team" {
        ownership::resolve_workspace_team_id(validated.team_id.as_deref(), &workspace_id).await?
    } else {
        None
    };
    if validated.scope != credential.scope
        || validated.scope != variable.scope
        || team_id != credential.team_id
        || team_id != variable.team_id
    {
        user.authorize(McpCredentialPolicy::manage_scope, &credential).await?;
        user.authorize(UserVariablePolicy::manage_scope, &variable).await?;
    }
    assignment::validate(
        &workspace_id,
        &owner_id,
        &validated.scope,
        team_id.as_deref(),
        None,
        None,
    )
    .await?;
    let config = merged_config(
        &credential,
        &existing_config,
        &validated.authentication,
        validated.config.clone(),
    );

    db::transaction(async |_| {
        update!(credential {
            user_id: &owner_id,
            name: &validated.name,
            authentication: &validated.authentication,
            scope: &validated.scope,
            team_id: team_id.clone(),
            is_active: validated.is_active,
        })
        .await?;
        credential_config::store_config(&credential, config.clone()).await?;

        let key = validated.variable_key.clone().unwrap_or_else(|| variable.key.clone());
        match validated.variable_group.present() {
            Some(group) => {
                update!(variable {
                    user_id: &owner_id,
                    key: key,
                    group: group.clone(),
                    scope: &validated.scope,
                    team_id: team_id.clone(),
                })
                .await?
            }
            None => {
                update!(variable {
                    user_id: &owner_id,
                    key: key,
                    scope: &validated.scope,
                    team_id: team_id.clone(),
                })
                .await?
            }
        };

        Ok(())
    })
    .await?;

    Ok(Json(json!({
        "credential": public_credential(&credential),
        "variable": public_variable(&variable),
    }))
    .into_response())
}

pub async fn discover_tools(context: CurrentContext, Valid(input): Valid<DiscoverTools>) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;
    let credential = credential_from_variable(&context, &input.credential_variable_id).await?;
    let config = credential_config::config(&credential).await?;
    let endpoint = credential_config::required_endpoint(&config)?;
    let tools = client::list_tools(
        &endpoint,
        credential_config::transport(&config),
        Some(&credential),
        input.timeout.unwrap_or(60000),
        None,
    )
    .await?;

    Ok(Json(json!({ "tools": tools })).into_response())
}

pub async fn begin_oauth(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mcp_credential: McpCredential,
    Valid(input): Valid<BeginOAuth>,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;
    feature_flags::abort_if_stale(mcp_credential.stale)?;
    laravel::abort_unless(mcp_credential.workspace_id == workspace.id, 404)?;
    user.authorize(McpCredentialPolicy::update, &mcp_credential).await?;
    if mcp_credential.authentication != "mcpOAuth2" {
        return Err(laravel::abort_with(422, OAUTH_ONLY));
    }

    begin(&mcp_credential, input.dynamic_registration).await
}

pub async fn begin_oauth_from_variable(
    context: CurrentContext,
    Valid(input): Valid<BeginOAuthFromVariable>,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;
    let credential = credential_from_variable(&context, &input.credential_variable_id).await?;
    if credential.authentication != "mcpOAuth2" {
        return Err(laravel::abort_with(422, OAUTH_ONLY));
    }
    context.user.authorize(McpCredentialPolicy::update, &credential).await?;

    begin(&credential, input.dynamic_registration).await
}

pub async fn complete_oauth(
    CurrentContext { user, workspace, .. }: CurrentContext,
    Query(query): Query<OAuthCallback>,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;
    let credential = oauth::pending_credential(&query.state).await?;
    feature_flags::abort_if_stale(credential.stale)?;
    laravel::abort_unless(credential.workspace_id == workspace.id, 404)?;
    user.authorize(McpCredentialPolicy::update, &credential).await?;

    if query.error.is_some() {
        oauth::cancel(&query.state, &credential.id).await?;
        let message = query
            .error_description
            .filter(|description| !description.is_empty())
            .unwrap_or_else(|| "Authorization was declined or cancelled.".to_owned());

        return Ok(view("mcp.oauth-complete", data! { authorized => false, message }).into_response());
    }
    oauth::complete(&query.state, query.code.as_deref().unwrap_or_default(), &credential.id).await?;

    Ok(view("mcp.oauth-complete", data! { authorized => true }).into_response())
}

async fn begin(credential: &McpCredential, dynamic_registration: Option<bool>) -> laravel::Result<Response> {
    let config = credential_config::config(credential).await?;
    let endpoint = credential_config::required_endpoint(&config)?;
    let authorization_url = oauth::begin(credential, &endpoint, dynamic_registration.unwrap_or(true)).await?;

    Ok(Json(json!({ "authorization_url": authorization_url })).into_response())
}

/// Applies the defaults and the per-authentication checks that the rules can't express.
async fn validate_credential(
    input: CredentialInput,
    existing: Option<(&McpCredential, &Map<String, Value>)>,
) -> laravel::Result<ValidatedCredential> {
    let validated = ValidatedCredential {
        name: input.name,
        authentication: input.authentication,
        scope: input.scope.unwrap_or_else(|| "user".to_owned()),
        team_id: input.team_id,
        user_id: input.user_id,
        is_active: input
            .is_active
            .unwrap_or_else(|| existing.is_none_or(|(credential, _)| credential.is_active)),
        variable_key: input.variable_key,
        variable_group: input.variable_group,
        config: input.config.into_map(),
    };
    if validated.scope == "team" && validated.team_id.as_deref().is_none_or(str::is_empty) {
        invalid!(team_id => "A team is required for a team credential.");
    }

    let effective = match existing {
        Some((credential, config)) => {
            merged_config(credential, config, &validated.authentication, validated.config.clone())
        }
        None => validated.config.clone(),
    };
    let filled = |key: &str| {
        effective
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
    };
    match validated.authentication.as_str() {
        "bearer" if !filled("token") => invalid!("config.token" => "A bearer token is required."),
        "header" if !header_validator::valid_name(effective.get("name").unwrap_or(&Value::Null)) => {
            invalid!("config.name" => "Enter a valid, non-reserved header name.")
        }
        "header" if !filled("value") => invalid!("config.value" => "A header value is required."),
        "multipleHeaders" if !valid_headers(effective.get("headers")) => {
            invalid!("config.headers" => "At least one header with a name and value is required.")
        }
        _ => {}
    }

    Ok(validated)
}

fn valid_headers(headers: Option<&Value>) -> bool {
    let headers: Vec<&Value> = match headers {
        Some(Value::Array(headers)) => headers.iter().collect(),
        Some(Value::Object(headers)) => headers.values().collect(),
        _ => return false,
    };
    if headers.is_empty() {
        return false;
    }

    let mut names: Vec<String> = Vec::new();
    for header in headers {
        let Some(header) = header.as_object() else {
            return false;
        };
        let name = header.get("name").unwrap_or(&Value::Null);
        let value_filled = header
            .get("value")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty());
        if !header_validator::valid_name(name) || !value_filled {
            return false;
        }
        let name = header_validator::normalized_name(name.as_str().unwrap_or_default());
        if names.contains(&name) {
            return false;
        }
        names.push(name);
    }

    true
}

fn public_credential(credential: &McpCredential) -> Map<String, Value> {
    let Value::Object(public) = json!({
        "id": credential.id,
        "name": credential.name,
        "authentication": credential.authentication,
        "scope": credential.scope,
        "team_id": credential.team_id,
        "is_active": credential.is_active,
    }) else {
        unreachable!()
    };

    public
}

fn public_variable(variable: &UserVariable) -> Value {
    json!({
        "id": variable.id,
        "key": variable.key,
        "type": variable.kind,
        "scope": variable.scope,
    })
}

/// The stored config without its secrets, for the edit form.
async fn editable_config(credential: &McpCredential) -> laravel::Result<Value> {
    let config = credential_config::config(credential).await?;
    let text = |key: &str| config.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    let transport = match config.get("transport").and_then(Value::as_str) {
        Some(transport @ ("httpStreamable" | "sse")) => transport,
        _ => "",
    };

    let mut editable = json!({
        "endpoint": text("endpoint"),
        "transport": transport,
    });
    let extra = match credential.authentication.as_str() {
        "bearer" => json!({ "token": "" }),
        "header" => json!({ "name": text("name"), "value": "" }),
        "multipleHeaders" => {
            let headers: Vec<Value> = match config.get("headers") {
                Some(Value::Array(headers)) => headers.iter().collect::<Vec<_>>(),
                Some(Value::Object(headers)) => headers.values().collect(),
                _ => Vec::new(),
            }
            .into_iter()
            .filter_map(|header| header.get("name").and_then(Value::as_str))
            .map(|name| json!({ "name": name, "value": "" }))
            .collect();
            json!({ "headers": headers })
        }
        "mcpOAuth2" => json!({
            "client_id": text("client_id"),
            "client_secret": "",
            "scopes": text("scopes"),
        }),
        _ => json!({}),
    };
    if let (Value::Object(editable), Value::Object(extra)) = (&mut editable, extra) {
        editable.extend(extra);
    }

    Ok(editable)
}

/// The MCP credential a usable `mcp_credentials` variable of the current workspace points to.
async fn credential_from_variable(context: &CurrentContext, variable_id: &str) -> laravel::Result<McpCredential> {
    feature_flags::abort_if_disabled("variables_enabled").await?;
    let user = &context.user;
    let workspace_id = context.workspace.id.as_str();
    let authorization = AuthorizationContext::for_workspace(user, workspace_id).await?;
    let variable = UserVariable::query()
        .filter(UserVariable::id.eq(variable_id))
        .filter(UserVariable::workspace_id.eq(workspace_id))
        .filter(UserVariable::kind.eq(MCP_CREDENTIALS))
        .filter(UserVariable::stale.eq(false))
        .filter(visibility::shared_use(
            &authorization,
            &SharedColumns::of("user_variables"),
        ))
        .first()
        .await?;
    let Some(variable) = variable else {
        return Err(laravel::abort_with(
            404,
            "Stored Credential variable not found or not available.",
        ));
    };
    user.authorize(UserVariablePolicy::r#use, &variable).await?;

    let credential_id = match variable.vault_integration_id {
        None => Some(variable.value.clone().into_inner()),
        Some(_) => resolver::resolve_variable(&variable, workspace_id).await?,
    };
    let Some(credential_id) = credential_id.filter(|id| !id.is_empty()) else {
        return Err(laravel::abort_with(
            422,
            "The variable does not reference a Stored Credential.",
        ));
    };
    let credential = McpCredential::query()
        .filter(McpCredential::id.eq(&credential_id))
        .filter(McpCredential::workspace_id.eq(workspace_id))
        .filter(McpCredential::is_active.eq(true))
        .filter(McpCredential::stale.eq(false))
        .first()
        .await?;
    let Some(credential) = credential else {
        return Err(laravel::abort_with(
            404,
            "Stored Credential not found or not available.",
        ));
    };
    user.authorize(McpCredentialPolicy::r#use, &credential).await?;

    Ok(credential)
}

/// The incoming config over the stored one; blank secrets keep their stored values, and changing
/// the OAuth identity drops the stored tokens.
fn merged_config(
    credential: &McpCredential,
    existing: &Map<String, Value>,
    authentication: &str,
    incoming: Map<String, Value>,
) -> Map<String, Value> {
    if credential.authentication != authentication {
        return incoming;
    }

    let blank = |value: &Value| value.is_null() || value.as_str() == Some("");
    let mut merged = existing.clone();
    merged.extend(incoming.clone());
    for key in ["token", "value", "client_secret"] {
        if incoming.get(key).is_some_and(blank) && existing.contains_key(key) {
            merged.insert(key.into(), existing[key].clone());
        }
    }

    if let Some(Value::Array(headers)) = incoming.get("headers") {
        let existing_headers: Vec<&Map<String, Value>> = match existing.get("headers") {
            Some(Value::Array(headers)) => headers.iter().filter_map(Value::as_object).collect(),
            Some(Value::Object(headers)) => headers.values().filter_map(Value::as_object).collect(),
            _ => Vec::new(),
        };
        let previous = |name: &str| {
            let name = header_validator::normalized_name(name);
            existing_headers
                .iter()
                .rev()
                .find(|header| {
                    header
                        .get("name")
                        .and_then(Value::as_str)
                        .is_some_and(|existing| header_validator::normalized_name(existing) == name)
                })
                .copied()
        };
        let headers = headers
            .iter()
            .map(|header| {
                let Some(name) = header.get("name").and_then(Value::as_str) else {
                    return header.clone();
                };
                let mut header = header.clone();
                if header.get("value").is_none_or(blank)
                    && let Some(value) = previous(name).and_then(|previous| previous.get("value"))
                {
                    header["value"] = value.clone();
                }
                header
            })
            .collect();
        merged.insert("headers".into(), Value::Array(headers));
    }

    if authentication == "mcpOAuth2" && oauth_identity_changed(existing, &incoming) {
        for key in ["access_token", "refresh_token", "token_type", "expires_at"] {
            merged.remove(key);
        }
    }

    merged
}

fn oauth_identity_changed(existing: &Map<String, Value>, incoming: &Map<String, Value>) -> bool {
    let trimmed = |config: &Map<String, Value>, key: &str| {
        config
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    for key in ["endpoint", "client_id", "scopes"] {
        if incoming.contains_key(key) && trimmed(incoming, key) != trimmed(existing, key) {
            return true;
        }
    }

    incoming
        .get("client_secret")
        .and_then(Value::as_str)
        .is_some_and(|secret| {
            !secret.is_empty() && existing.get("client_secret").and_then(Value::as_str) != Some(secret)
        })
}
