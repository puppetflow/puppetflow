// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use laravel::validation::InvalidInput;
use ldap3::{Ldap, LdapConnAsync, LdapConnSettings, Scope, SearchEntry, SearchOptions, ldap_escape};

use crate::proprietary::models::IdentityProvider;

const TIMEOUT: Duration = Duration::from_secs(8);

pub struct DirectoryIdentity {
    pub subject: String,
    pub email: String,
    pub name: String,
}

enum Failure {
    Invalid(String),
    Unavailable(laravel::Error),
}

impl From<laravel::Error> for Failure {
    fn from(error: laravel::Error) -> Self {
        Self::Unavailable(error)
    }
}

impl From<ldap3::LdapError> for Failure {
    fn from(error: ldap3::LdapError) -> Self {
        Self::Unavailable(error.into())
    }
}

/// Finds the directory entry for `login` and binds as it with `password`.
pub async fn authenticate(
    provider: &IdentityProvider,
    login: &str,
    password: &str,
) -> laravel::Result<DirectoryIdentity> {
    if password.is_empty() {
        laravel::abort!(422, "LDAP password is required.");
    }

    let entry = match find_and_bind(provider, login, password).await {
        Ok(entry) => entry,
        Err(Failure::Invalid(message)) => return Err(login_error(message)),
        Err(Failure::Unavailable(error)) => {
            tracing::error!("LDAP authentication failed: {error}");
            return Err(login_error("Unable to authenticate with LDAP."));
        }
    };

    Ok(DirectoryIdentity {
        subject: value(&entry, &provider.config_string("id_attribute", "entryUUID"))?,
        email: value(&entry, &provider.config_string("email_attribute", "mail"))?,
        name: value(&entry, &provider.config_string("name_attribute", "cn"))?,
    })
}

/// Connects with the service account and reads one entry of the base DN.
pub async fn test(provider: &IdentityProvider) -> laravel::Result<()> {
    let mut ldap = connect(provider).await?;
    let result = async {
        bind_service_account(&mut ldap, provider).await?;
        ldap.with_search_options(SearchOptions::new().sizelimit(1))
            .search(
                provider.config_string("base_dn", "").trim(),
                Scope::Subtree,
                "(objectclass=*)",
                Vec::<&str>::new(),
            )
            .await?
            .success()?;

        Ok::<_, laravel::Error>(())
    }
    .await;
    let _ = ldap.unbind().await;

    result
}

async fn find_and_bind(provider: &IdentityProvider, login: &str, password: &str) -> Result<SearchEntry, Failure> {
    let mut ldap = connect(provider).await?;
    let result = async {
        bind_service_account(&mut ldap, provider).await?;
        let entry = find_user(&mut ldap, provider, login).await?;
        if entry.dn.is_empty() {
            return Err(Failure::Unavailable(laravel::Error::msg(
                "LDAP user has no distinguished name.",
            )));
        }
        if ldap.simple_bind(&entry.dn, password).await?.rc != 0 {
            return Err(Failure::Invalid("Invalid LDAP credentials.".to_owned()));
        }

        Ok(entry)
    }
    .await;
    let _ = ldap.unbind().await;

    result
}

async fn connect(provider: &IdentityProvider) -> laravel::Result<Ldap> {
    let mode = provider.config_string("tls_mode", "starttls");
    let port = provider.config_int("port", if mode == "ldaps" { 636 } else { 389 });
    let host = provider.config_string("host", "");
    let scheme = if mode == "ldaps" { "ldaps" } else { "ldap" };
    let settings = LdapConnSettings::new()
        .set_conn_timeout(TIMEOUT)
        .set_starttls(mode == "starttls");

    let (connection, mut ldap) =
        LdapConnAsync::with_settings(settings, &format!("{scheme}://{}:{port}", host.trim())).await?;
    ldap3::drive!(connection);
    ldap.with_timeout(TIMEOUT);

    Ok(ldap)
}

async fn bind_service_account(ldap: &mut Ldap, provider: &IdentityProvider) -> laravel::Result<()> {
    let bind_dn = provider.config_string("bind_dn", "");
    if !bind_dn.trim().is_empty() {
        ldap.simple_bind(bind_dn.trim(), &provider.config_string("bind_password", ""))
            .await?
            .success()?;
    }

    Ok(())
}

async fn find_user(ldap: &mut Ldap, provider: &IdentityProvider, login: &str) -> Result<SearchEntry, Failure> {
    let login_attribute = provider.config_string("login_attribute", "mail");
    if !is_attribute_name(&login_attribute) {
        return Err(Failure::Unavailable(laravel::Error::msg(
            "Invalid LDAP login attribute.",
        )));
    }

    let mut attributes = vec![
        login_attribute.clone(),
        provider.config_string("id_attribute", "entryUUID"),
        provider.config_string("email_attribute", "mail"),
        provider.config_string("name_attribute", "cn"),
    ];
    attributes.dedup();
    let condition = format!("({login_attribute}={})", ldap_escape(login));
    let filter = provider.config_string("user_filter", "");
    let filter = match filter.trim() {
        "" => condition,
        raw if raw.starts_with('(') => format!("(&{condition}{raw})"),
        raw => format!("(&{condition}({raw}))"),
    };

    let result = ldap
        .with_search_options(SearchOptions::new().sizelimit(2))
        .search(
            provider.config_string("base_dn", "").trim(),
            Scope::Subtree,
            &filter,
            attributes,
        )
        .await?;
    // A size limit of two that is exceeded still answers whether the login is ambiguous.
    if result.1.rc != 0 && result.1.rc != 4 {
        return Err(Failure::Unavailable(result.1.success().err().map_or_else(
            || laravel::Error::msg("LDAP search failed."),
            laravel::Error::from,
        )));
    }

    let mut entries = result.0;
    if entries.len() != 1 {
        return Err(Failure::Invalid("LDAP user was not found or is ambiguous.".to_owned()));
    }

    Ok(SearchEntry::construct(entries.remove(0)))
}

fn value(entry: &SearchEntry, attribute: &str) -> laravel::Result<String> {
    let text = entry
        .attrs
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(attribute))
        .and_then(|(_, values)| values.first())
        .map(|value| value.trim().to_owned());
    let binary = || {
        entry
            .bin_attrs
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(attribute))
            .and_then(|(_, values)| values.first())
            .filter(|value| !value.iter().all(u8::is_ascii_whitespace))
            .map(|value| STANDARD.encode(value))
    };

    match text.filter(|value| !value.is_empty()).or_else(binary) {
        Some(value) => Ok(value),
        None => Err(login_error(format!("LDAP attribute {attribute} is missing."))),
    }
}

fn is_attribute_name(name: &str) -> bool {
    let mut characters = name.chars();

    characters.next().is_some_and(|first| first.is_ascii_alphabetic())
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '.' || character == '-')
}

fn login_error(message: impl Into<String>) -> laravel::Error {
    InvalidInput::new().with("login", message.into()).into()
}
