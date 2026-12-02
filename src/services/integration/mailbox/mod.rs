pub mod managed;
pub mod rules;

use hickory_resolver::TokioResolver;
use hickory_resolver::proto::rr::RData;
use laravel::http::client;
use serde::Serialize;

use crate::models::{Integration, MailboxDomain};
use crate::services::mailbox;

const SPF_RECORD: &str = "v=spf1 mx ~all";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DnsRecord {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub name: String,
    pub value: String,
    pub priority: Option<i64>,
    pub ttl: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DomainVerification {
    pub mx: RecordCheck,
    pub txt: RecordCheck,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RecordCheck {
    pub expected: String,
    pub found: Vec<String>,
    pub valid: bool,
    pub error: Option<String>,
}

impl RecordCheck {
    fn new(expected: String) -> Self {
        Self {
            expected,
            found: Vec::new(),
            valid: false,
            error: None,
        }
    }
}

/// Adds a domain to the mailbox integration, or explains why it can't.
pub async fn store_domain(
    integration: &Integration,
    workspace_id: &str,
    name: &str,
) -> laravel::Result<Result<MailboxDomain, String>> {
    let exists = MailboxDomain::query()
        .filter(MailboxDomain::workspace_id.eq(workspace_id))
        .filter(MailboxDomain::name.eq(name))
        .exists()
        .await?;
    if exists {
        return Ok(Err("This domain is already configured.".to_owned()));
    }

    let domain = MailboxDomain::create()
        .workspace_id(workspace_id)
        .integration_id(&integration.id)
        .name(name)
        .await?;

    Ok(Ok(domain))
}

pub async fn destroy_domain(domain: MailboxDomain) -> laravel::Result<()> {
    mailbox::delete_domain(domain).await
}

/// Checks the domain's MX and SPF records, and marks it verified once both match.
pub async fn verify_domain(domain: &mut MailboxDomain) -> laravel::Result<DomainVerification> {
    let result = verify(domain).await;
    if result.mx.valid && result.txt.valid && !domain.is_verified {
        domain.update().is_verified(true).await?;
    }

    Ok(result)
}

pub fn generate_records(domain: &MailboxDomain) -> Vec<DnsRecord> {
    let smtp_host = format!("mail.{}", domain.name);

    vec![
        DnsRecord {
            kind: "A",
            name: smtp_host.clone(),
            value: "X.X.X.X".to_owned(),
            priority: None,
            ttl: 3600,
        },
        DnsRecord {
            kind: "MX",
            name: domain.name.clone(),
            value: smtp_host,
            priority: Some(10),
            ttl: 3600,
        },
        DnsRecord {
            kind: "TXT",
            name: domain.name.clone(),
            value: SPF_RECORD.to_owned(),
            priority: None,
            ttl: 3600,
        },
    ]
}

pub async fn verify(domain: &MailboxDomain) -> DomainVerification {
    DomainVerification {
        mx: check_mx(&domain.name, format!("mail.{}", domain.name)).await,
        txt: check_txt(&domain.name, SPF_RECORD.to_owned()).await,
    }
}

pub async fn public_ip() -> String {
    match client::get("https://api.ipify.org").await {
        Ok(response) if response.successful() && !response.text().is_empty() => response.text().into_owned(),
        _ => "0.0.0.0".to_owned(),
    }
}

/// Deletes the domains, and with them the mailboxes, of a mailbox integration that is being deleted.
pub async fn cleanup(integration: &Integration) -> laravel::Result<()> {
    let domains = MailboxDomain::query()
        .filter(MailboxDomain::integration_id.eq(&integration.id))
        .get()
        .await?;
    for domain in domains {
        mailbox::delete_domain(domain).await?;
    }

    Ok(())
}

async fn check_mx(domain_name: &str, expected: String) -> RecordCheck {
    let mut result = RecordCheck::new(expected);
    let records: Vec<String> = match resolver() {
        Some(resolver) => match resolver.mx_lookup(domain_name).await {
            Ok(lookup) => lookup
                .answers()
                .iter()
                .filter_map(|record| match &record.data {
                    RData::MX(mx) => Some(mx.exchange.to_ascii()),
                    _ => None,
                })
                .collect(),
            Err(_) => Vec::new(),
        },
        None => Vec::new(),
    };
    if records.is_empty() {
        result.error = Some("No MX records found".to_owned());
        return result;
    }

    for host in records {
        let host = host.trim_end_matches('.').to_owned();
        if host.eq_ignore_ascii_case(&result.expected) {
            result.valid = true;
        }
        result.found.push(host);
    }

    result
}

async fn check_txt(domain_name: &str, expected: String) -> RecordCheck {
    let mut result = RecordCheck::new(expected);
    let records: Vec<String> = match resolver() {
        Some(resolver) => match resolver.txt_lookup(domain_name).await {
            Ok(lookup) => lookup
                .answers()
                .iter()
                .filter_map(|record| match &record.data {
                    RData::TXT(txt) => Some(
                        txt.txt_data
                            .iter()
                            .map(|part| String::from_utf8_lossy(part).into_owned())
                            .collect(),
                    ),
                    _ => None,
                })
                .collect(),
            Err(_) => Vec::new(),
        },
        None => Vec::new(),
    };
    if records.is_empty() {
        result.error = Some("No TXT records found".to_owned());
        return result;
    }

    for txt in records {
        if txt.trim().eq_ignore_ascii_case(&result.expected) {
            result.valid = true;
        }
        result.found.push(txt);
    }

    result
}

fn resolver() -> Option<TokioResolver> {
    TokioResolver::builder_tokio().ok()?.build().ok()
}
