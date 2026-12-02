// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::http::FlashMessage;
use crate::models::{RegistrationRequest, Workspace};
use crate::proprietary::models::{IdentityProvider, SsoRegistrationRequest};
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::sso::{ldap, provider, saml};
use crate::support::crypt::SafeEncrypted;

const SECRETS: [&str; 4] = ["bind_password", "idp_certificate", "sp_certificate", "sp_private_key"];

#[laravel::input]
#[validate(authenticated)]
pub struct SamlProviderForm {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required)]
    jit_enabled: bool,
    config: SamlConfig,
}

#[laravel::input]
#[derive(Serialize)]
pub struct SamlConfig {
    #[validate(required, one_of("auto_join", "approval"))]
    provisioning_mode: String,
    #[validate(distinct, each(exists(Workspace::id)))]
    workspace_ids: Option<Vec<String>>,
    #[validate(url("https"), max_length(2048))]
    metadata_url: Option<String>,
    #[validate(max_length(2000000))]
    metadata_xml: Option<String>,
    #[validate(max_length(2048))]
    idp_entity_id: Option<String>,
    #[validate(url("https"), max_length(2048))]
    idp_sso_url: Option<String>,
    #[validate(max_length(20000))]
    idp_certificate: Option<String>,
    #[validate(max_length(20000))]
    sp_certificate: Option<String>,
    #[validate(max_length(20000))]
    sp_private_key: Option<String>,
    #[validate(required, max_length(255))]
    email_attribute: String,
    #[validate(max_length(255))]
    first_name_attribute: Option<String>,
    #[validate(max_length(255))]
    last_name_attribute: Option<String>,
    #[validate(max_length(255))]
    subject_attribute: Option<String>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct LdapProviderForm {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required)]
    jit_enabled: bool,
    config: LdapConfig,
}

#[laravel::input]
#[derive(Serialize)]
pub struct LdapConfig {
    #[validate(required, one_of("auto_join", "approval"))]
    provisioning_mode: String,
    #[validate(distinct, each(exists(Workspace::id)))]
    workspace_ids: Option<Vec<String>>,
    #[validate(required, max_length(255))]
    host: String,
    #[validate(required, between(1, 65535))]
    port: i64,
    #[validate(required, one_of("ldaps", "starttls", "plain"))]
    tls_mode: String,
    #[validate(required, max_length(2048))]
    base_dn: String,
    #[validate(required, max_length(2048))]
    bind_dn: String,
    #[validate(max_length(10000))]
    bind_password: Option<String>,
    #[validate(required, regex(r"^[a-zA-Z][a-zA-Z0-9.-]*$"))]
    login_attribute: String,
    #[validate(max_length(2048))]
    user_filter: Option<String>,
    #[validate(required, regex(r"^[a-zA-Z][a-zA-Z0-9.-]*$"))]
    id_attribute: String,
    #[validate(required, regex(r"^[a-zA-Z][a-zA-Z0-9.-]*$"))]
    email_attribute: String,
    #[validate(required, regex(r"^[a-zA-Z][a-zA-Z0-9.-]*$"))]
    name_attribute: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct ToggleForm {
    #[validate(required)]
    is_enabled: bool,
}

pub async fn update(Params(kind): Params<String>, request: Request) -> laravel::Result<Redirect> {
    save(&kind, &request).await?;

    Ok(Redirect::back().with_success("SSO provider saved. Test it before enabling."))
}

pub async fn test(Params(kind): Params<String>, request: Request) -> laravel::Result<Redirect> {
    save(&kind, &request).await?;
    let mut provider = IdentityProvider::first_where(IdentityProvider::kind.eq(&kind))
        .await?
        .or_abort(404)?;

    let validated = if kind == provider::SAML {
        saml::validate_configuration(&provider).map_err(laravel::Error::msg)
    } else {
        ldap::test(&provider).await
    };
    if let Err(error) = validated {
        tracing::error!("{} validation failed: {error}", kind.to_uppercase());
        return Err(InvalidInput::new()
            .with(
                "provider",
                format!(
                    "{} validation failed. Check the provider configuration.",
                    kind.to_uppercase()
                ),
            )
            .into());
    }

    update!(provider {
        validated_at: Some(laravel::now().timestamp())
    })
    .await?;

    Ok(Redirect::back().with_success(format!("{} configuration validated.", kind.to_uppercase())))
}

pub async fn toggle(Params(kind): Params<String>, Valid(form): Valid<ToggleForm>) -> laravel::Result<Redirect> {
    guard(&kind).await?;
    let mut provider = IdentityProvider::first_where(IdentityProvider::kind.eq(&kind))
        .await?
        .or_abort(404)?;
    if form.is_enabled && provider.validated_at.is_none() {
        return Err(InvalidInput::new()
            .with("is_enabled", "Test the provider before enabling it.")
            .into());
    }
    update!(provider {
        is_enabled: form.is_enabled
    })
    .await?;

    Ok(Redirect::back().with_success(format!("{} provider updated.", kind.to_uppercase())))
}

pub async fn destroy(Params(kind): Params<String>) -> laravel::Result<Redirect> {
    guard(&kind).await?;
    db::transaction_with_attempts(3, async |_| {
        let Some(provider) = IdentityProvider::query()
            .filter(IdentityProvider::kind.eq(&kind))
            .lock_for_update()
            .first()
            .await?
        else {
            return Ok(());
        };

        let registration_ids: Vec<i64> = SsoRegistrationRequest::query()
            .filter(SsoRegistrationRequest::identity_provider_id.eq(provider.id))
            .pluck(SsoRegistrationRequest::registration_request_id)
            .await?;
        if !registration_ids.is_empty() {
            RegistrationRequest::query()
                .filter(RegistrationRequest::id.is_in(registration_ids))
                .delete()
                .await?;
        }
        provider.delete().await?;

        Ok(())
    })
    .await?;

    Ok(Redirect::back().with_success(format!("{} provider removed.", kind.to_uppercase())))
}

/// Validates and stores the provider's settings. A changed configuration must be tested again
/// before it can be enabled.
async fn save(kind: &str, request: &Request) -> laravel::Result<()> {
    guard(kind).await?;
    let existing = IdentityProvider::first_where(IdentityProvider::kind.eq(kind)).await?;

    let (name, jit_enabled, config) = if kind == provider::SAML {
        let form: SamlProviderForm = request.validate().await?;
        require_workspaces(
            form.jit_enabled,
            &form.config.provisioning_mode,
            &form.config.workspace_ids,
        )?;
        (form.name, form.jit_enabled, to_map(&form.config)?)
    } else {
        let form: LdapProviderForm = request.validate().await?;
        require_workspaces(
            form.jit_enabled,
            &form.config.provisioning_mode,
            &form.config.workspace_ids,
        )?;
        (form.name, form.jit_enabled, to_map(&form.config)?)
    };

    let mut config = merge_secrets(existing.as_ref(), config);
    if kind == provider::SAML {
        config = saml::import_metadata(config).await?;
    }
    let config = Value::Object(config);

    match existing {
        Some(mut provider) => {
            let changed = *provider.config != config;
            let is_enabled = !changed && provider.is_enabled;
            let validated_at = if changed { None } else { provider.validated_at };
            update!(provider {
                name,
                config: SafeEncrypted::new(config)?,
                jit_enabled,
                is_enabled,
                validated_at,
            })
            .await?;
        }
        None => {
            create!(IdentityProvider {
                kind,
                name,
                config: SafeEncrypted::new(config)?,
                jit_enabled,
                is_enabled: false,
                validated_at: None,
            })
            .await?;
        }
    }

    Ok(())
}

fn require_workspaces(jit_enabled: bool, mode: &str, workspace_ids: &Option<Vec<String>>) -> laravel::Result<()> {
    if jit_enabled && mode == "auto_join" && workspace_ids.as_ref().is_none_or(Vec::is_empty) {
        return Err(InvalidInput::new()
            .with("config.workspace_ids", "The config.workspace ids field is required.")
            .into());
    }

    Ok(())
}

fn to_map(config: &impl Serialize) -> laravel::Result<Map<String, Value>> {
    match serde_json::to_value(config)? {
        Value::Object(map) => Ok(map),
        _ => Ok(Map::new()),
    }
}

/// Keeps the stored secrets the form leaves blank, since the admin page never shows them.
fn merge_secrets(existing: Option<&IdentityProvider>, mut incoming: Map<String, Value>) -> Map<String, Value> {
    let Some(existing) = existing.map(IdentityProvider::config_map) else {
        return incoming;
    };
    for secret in SECRETS {
        let blank = matches!(incoming.get(secret), None | Some(Value::Null))
            || incoming.get(secret).and_then(Value::as_str) == Some("");
        if let Some(stored) = existing.get(secret).filter(|stored| !stored.is_null())
            && blank
        {
            incoming.insert(secret.to_owned(), stored.clone());
        }
    }

    incoming
}

async fn guard(kind: &str) -> laravel::Result<()> {
    feature_flags::abort_if_disabled("sso_enabled").await?;
    if !provider::TYPES.contains(&kind) {
        laravel::abort!(404);
    }

    Ok(())
}
