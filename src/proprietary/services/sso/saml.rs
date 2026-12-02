// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::IpAddr;
use std::time::Duration;

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use laravel::cache;
use laravel::http::client;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::InvalidInput;
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::xml::{self, SignatureError};
use crate::proprietary::models::IdentityProvider;

const PROTOCOL: &str = "urn:oasis:names:tc:SAML:2.0:protocol";
const ASSERTION: &str = "urn:oasis:names:tc:SAML:2.0:assertion";
const METADATA: &str = "urn:oasis:names:tc:SAML:2.0:metadata";
const HTTP_POST: &str = "urn:oasis:names:tc:SAML:2.0:bindings:HTTP-POST";
const HTTP_REDIRECT: &str = "urn:oasis:names:tc:SAML:2.0:bindings:HTTP-REDIRECT";
const NAME_ID_UNSPECIFIED: &str = "urn:oasis:names:tc:SAML:1.1:nameid-format:unspecified";
const SUCCESS: &str = "urn:oasis:names:tc:SAML:2.0:status:Success";
const BEARER: &str = "urn:oasis:names:tc:SAML:2.0:cm:bearer";
const RSA_SHA256: &str = "http://www.w3.org/2001/04/xmldsig-more#rsa-sha256";
const ALLOWED_CLOCK_DRIFT: i64 = 180;
const METADATA_VALID_SECONDS: i64 = 172_800;

pub struct SamlIdentity {
    pub subject: String,
    pub email: String,
    pub name: String,
    pub linking_user_id: Option<String>,
}

/// What `consume` needs from the request that reached the assertion consumer service.
pub struct AcsInput {
    pub state: Option<String>,
    pub relay_state: Option<String>,
    pub saml_response: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Correlation {
    request_id: String,
    linking_user_id: Option<String>,
}

/// Fills the identity provider's entity ID, sign-in URL and certificate from its metadata, given
/// as XML or fetched from its URL.
pub async fn import_metadata(mut config: Map<String, Value>) -> laravel::Result<Map<String, Value>> {
    let mut metadata = string(&config, "metadata_xml").trim().to_owned();
    let url = string(&config, "metadata_url").trim().to_owned();

    if metadata.is_empty() && !url.is_empty() {
        assert_safe_metadata_url(&url).await?;
        let response = client::get(&url)
            .timeout(8.seconds())
            .accept("application/xml")
            .configure_transport(|transport| {
                transport
                    .redirect(client::reqwest::redirect::Policy::none())
                    .connect_timeout(Duration::from_secs(3))
            })
            .await;
        let response = match response {
            Ok(response) if response.successful() => response,
            _ => laravel::abort!(422, "Unable to fetch SAML metadata."),
        };
        if response.bytes().len() > 2_000_000 {
            laravel::abort!(422, "SAML metadata is too large.");
        }
        metadata = response.text().to_string();
    }

    if metadata.is_empty() {
        return Ok(config);
    }

    let Some(idp) = parse_idp_metadata(&metadata) else {
        return Err(InvalidInput::new()
            .with("metadata_xml", "Invalid SAML metadata.")
            .into());
    };
    config.insert("idp_entity_id".into(), idp.entity_id.into());
    config.insert("idp_sso_url".into(), idp.sso_url.into());
    config.insert("idp_certificate".into(), idp.certificate.into());

    Ok(config)
}

/// The identity provider's sign-in URL for a new authentication request, which `consume` later
/// pairs with the response.
pub async fn redirect_url(provider: &IdentityProvider, linking_user_id: Option<&str>) -> laravel::Result<String> {
    let state = laravel::str::random(64);
    let return_to = laravel::url::to(&format!("/sso/saml/acs?state={state}"));
    let request_id = format!("ONELOGIN_{}", hex::encode(random_bytes::<20>()));
    let destination = provider.config_string("idp_sso_url", "").trim().to_owned();

    let authn_request = format!(
        concat!(
            r#"<samlp:AuthnRequest xmlns:samlp="{protocol}" xmlns:saml="{assertion}" ID="{id}" Version="2.0" "#,
            r#"IssueInstant="{instant}" Destination="{destination}" ProtocolBinding="{binding}" "#,
            r#"AssertionConsumerServiceURL="{acs}"><saml:Issuer>{issuer}</saml:Issuer>"#,
            r#"<samlp:NameIDPolicy Format="{format}" AllowCreate="true" /></samlp:AuthnRequest>"#,
        ),
        protocol = PROTOCOL,
        assertion = ASSERTION,
        id = request_id,
        instant = saml_time(&laravel::now().timestamp()),
        destination = xml::escape(&destination),
        binding = HTTP_POST,
        acs = xml::escape(&acs_url()),
        issuer = xml::escape(&entity_id()),
        format = NAME_ID_UNSPECIFIED,
    );

    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(authn_request.as_bytes())?;
    let encoded = STANDARD.encode(encoder.finish()?);

    let mut query = format!(
        "SAMLRequest={}&RelayState={}",
        urlencoding::encode(&encoded),
        urlencoding::encode(&return_to)
    );
    if let Some(key) = signing_key(provider)? {
        query.push_str(&format!("&SigAlg={}", urlencoding::encode(RSA_SHA256)));
        let mut signature = vec![0; key.public_modulus_len()];
        key.sign(
            &RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            query.as_bytes(),
            &mut signature,
        )
        .map_err(|_| laravel::Error::msg("Unable to sign the SAML authentication request."))?;
        query.push_str(&format!(
            "&Signature={}",
            urlencoding::encode(&STANDARD.encode(signature))
        ));
    }

    cache::put(
        &format!("saml-request:{}", sha256_hex(&state)),
        serde_json::to_value(Correlation {
            request_id,
            linking_user_id: linking_user_id.map(str::to_owned),
        })?,
        10.minutes(),
    )
    .await?;

    let separator = if destination.contains('?') { '&' } else { '?' };

    Ok(format!("{destination}{separator}{query}"))
}

/// Validates the identity provider's response to a request from `redirect_url` and returns the
/// identity it asserts.
pub async fn consume(provider: &IdentityProvider, input: AcsInput) -> laravel::Result<SamlIdentity> {
    let state = state_from(&input)?;
    let correlation: Option<Value> = cache::pull(&format!("saml-request:{}", sha256_hex(&state))).await?;
    let Some(correlation) = correlation.and_then(|value| serde_json::from_value::<Correlation>(value).ok()) else {
        laravel::abort!(400, "Missing or expired SAML request correlation.");
    };
    if correlation.request_id.is_empty() {
        laravel::abort!(400, "Missing SAML request correlation.");
    }

    let assertion = match validate_response(provider, input.saml_response.as_deref(), &correlation.request_id) {
        Ok(assertion) => assertion,
        Err(error) => return Err(sso_error(error.0)),
    };

    if !assertion.response_id.is_empty()
        && !cache::add(
            &format!("saml-response:{}", sha256_hex(&assertion.response_id)),
            true,
            10.minutes(),
        )
        .await?
    {
        laravel::abort!(409, "SAML response replay detected.");
    }

    let email = attribute(
        &assertion.attributes,
        &provider.config_string("email_attribute", "email"),
        true,
    )?;
    let first_name = attribute(
        &assertion.attributes,
        &provider.config_string("first_name_attribute", "firstName"),
        false,
    )?;
    let last_name = attribute(
        &assertion.attributes,
        &provider.config_string("last_name_attribute", "lastName"),
        false,
    )?;
    let immutable_attribute = provider.config_string("subject_attribute", "").trim().to_owned();
    let external_id = if immutable_attribute.is_empty() {
        assertion.name_id
    } else {
        attribute(&assertion.attributes, &immutable_attribute, true)?
    };

    Ok(SamlIdentity {
        subject: format!("{}|{external_id}", provider.config_string("idp_entity_id", "").trim()),
        email,
        name: format!("{first_name} {last_name}").trim().to_owned(),
        linking_user_id: correlation.linking_user_id,
    })
}

/// The service provider metadata to register with the identity provider.
pub fn metadata(provider: &IdentityProvider) -> String {
    let certificate = provider.config_string("sp_certificate", "");
    let signs_requests = signs_requests(provider);
    let valid_until = saml_time(&(laravel::now().timestamp() + METADATA_VALID_SECONDS.seconds()));

    let key_descriptor = if certificate.trim().is_empty() {
        String::new()
    } else {
        let body: String = certificate
            .lines()
            .filter(|line| !line.starts_with("-----"))
            .map(str::trim)
            .collect();
        format!(
            concat!(
                "        <md:KeyDescriptor use=\"signing\">\n",
                "            <ds:KeyInfo xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\">\n",
                "                <ds:X509Data>\n",
                "                    <ds:X509Certificate>{}</ds:X509Certificate>\n",
                "                </ds:X509Data>\n",
                "            </ds:KeyInfo>\n",
                "        </md:KeyDescriptor>\n",
            ),
            body
        )
    };

    format!(
        concat!(
            "<?xml version=\"1.0\"?>\n",
            "<md:EntityDescriptor xmlns:md=\"{metadata}\"\n",
            "                     validUntil=\"{valid_until}\"\n",
            "                     cacheDuration=\"PT604800S\"\n",
            "                     entityID=\"{entity_id}\">\n",
            "    <md:SPSSODescriptor AuthnRequestsSigned=\"{signed}\" WantAssertionsSigned=\"true\" ",
            "protocolSupportEnumeration=\"{protocol}\">\n",
            "{key_descriptor}",
            "        <md:NameIDFormat>{format}</md:NameIDFormat>\n",
            "        <md:AssertionConsumerService Binding=\"{binding}\"\n",
            "                                     Location=\"{acs}\"\n",
            "                                     index=\"1\" />\n",
            "    </md:SPSSODescriptor>\n",
            "</md:EntityDescriptor>\n",
        ),
        metadata = METADATA,
        valid_until = valid_until,
        entity_id = xml::escape(&entity_id()),
        signed = signs_requests,
        protocol = PROTOCOL,
        key_descriptor = key_descriptor,
        format = NAME_ID_UNSPECIFIED,
        binding = HTTP_POST,
        acs = xml::escape(&acs_url()),
    )
}

/// Checks that the provider's configuration could sign users in: a parseable certificate and a
/// sign-in URL.
pub fn validate_configuration(provider: &IdentityProvider) -> Result<(), String> {
    let sso_url = provider.config_string("idp_sso_url", "");
    if !sso_url.trim().starts_with("https://") && !sso_url.trim().starts_with("http://") {
        return Err("The identity provider sign-in URL is invalid.".to_owned());
    }
    let certificate = xml::certificate_der(&provider.config_string("idp_certificate", "")).map_err(|error| error.0)?;
    if x509_parser::parse_x509_certificate(&certificate).is_err() {
        return Err("The identity provider certificate is invalid.".to_owned());
    }
    if signs_requests(provider) {
        signing_key(provider).map_err(|error| error.to_string())?;
    }

    Ok(())
}

pub fn entity_id() -> String {
    laravel::url::to("/sso/saml/metadata")
}

pub fn acs_url() -> String {
    laravel::url::to("/sso/saml/acs")
}

struct IdpMetadata {
    entity_id: String,
    sso_url: String,
    certificate: String,
}

fn parse_idp_metadata(metadata: &str) -> Option<IdpMetadata> {
    let document = Document::parse(metadata).ok()?;
    let descriptor = document
        .descendants()
        .find(|node| node.has_tag_name((METADATA, "IDPSSODescriptor")))?;
    let entity = descriptor
        .ancestors()
        .find(|node| node.has_tag_name((METADATA, "EntityDescriptor")))?;
    let services: Vec<Node<'_, '_>> = descriptor
        .children()
        .filter(|node| node.has_tag_name((METADATA, "SingleSignOnService")))
        .collect();
    let service = services
        .iter()
        .find(|node| {
            node.attribute("Binding")
                .is_some_and(|binding| binding.eq_ignore_ascii_case(HTTP_REDIRECT))
        })
        .or_else(|| services.first());
    let certificate = descriptor
        .children()
        .filter(|node| node.has_tag_name((METADATA, "KeyDescriptor")))
        .filter(|node| node.attribute("use").is_none_or(|usage| usage == "signing"))
        .find_map(|node| {
            node.descendants()
                .find(|child| child.has_tag_name((xml::DSIG, "X509Certificate")))
                .and_then(|child| child.text())
        })
        .map(|text| text.split_whitespace().collect::<String>())
        .unwrap_or_default();

    Some(IdpMetadata {
        entity_id: entity.attribute("entityID").unwrap_or_default().to_owned(),
        sso_url: service
            .and_then(|service| service.attribute("Location"))
            .unwrap_or_default()
            .to_owned(),
        certificate,
    })
}

struct ValidAssertion {
    response_id: String,
    name_id: String,
    attributes: BTreeMap<String, Vec<String>>,
}

fn validate_response(
    provider: &IdentityProvider,
    saml_response: Option<&str>,
    request_id: &str,
) -> Result<ValidAssertion, SignatureError> {
    let Some(encoded) = saml_response.filter(|value| !value.is_empty()) else {
        return invalid("SAML Response not found, Only supported HTTP_POST Binding");
    };
    let compact: String = encoded.chars().filter(|character| !character.is_whitespace()).collect();
    let Ok(decoded) = STANDARD.decode(compact) else {
        return invalid("SAML Response could not be processed");
    };
    let text = match String::from_utf8(decoded.clone()) {
        Ok(text) if text.trim_start().starts_with('<') => text,
        _ => {
            let mut inflated = String::new();
            if DeflateDecoder::new(decoded.as_slice())
                .read_to_string(&mut inflated)
                .is_err()
            {
                return invalid("SAML Response could not be processed");
            }
            inflated
        }
    };
    let Ok(document) = Document::parse(&text) else {
        return invalid("SAML Response could not be processed");
    };

    let response = document.root_element();
    if !response.has_tag_name((PROTOCOL, "Response")) {
        return invalid("Invalid SAML Response. Not match the saml-schema-protocol-2.0.xsd");
    }
    if response.attribute("Version") != Some("2.0") {
        return invalid("Unsupported SAML version");
    }
    let response_id = response.attribute("ID").unwrap_or_default().to_owned();
    if response_id.is_empty() {
        return invalid("Missing ID attribute on SAML Response");
    }

    check_status(response)?;

    let idp_entity_id = provider.config_string("idp_entity_id", "").trim().to_owned();
    let certificate = xml::certificate_der(provider.config_string("idp_certificate", "").trim())?;
    let now = laravel::now().timestamp().as_second();
    let acs = acs_url();

    if response.attribute("InResponseTo") != Some(request_id) {
        return invalid(format!(
            "The InResponseTo of the Response: {}, does not match the ID of the AuthNRequest sent by the SP: {request_id}",
            response.attribute("InResponseTo").unwrap_or_default()
        ));
    }

    if document
        .descendants()
        .any(|node| node.has_tag_name((ASSERTION, "EncryptedAssertion")))
    {
        return invalid(
            "Encrypted SAML assertions are not supported. Disable assertion encryption at the identity provider.",
        );
    }
    let assertions: Vec<Node<'_, '_>> = document
        .descendants()
        .filter(|node| node.has_tag_name((ASSERTION, "Assertion")))
        .collect();
    let [assertion] = assertions.as_slice() else {
        return invalid("SAML Response must contain 1 assertion");
    };
    let assertion = *assertion;
    if assertion.parent_element() != Some(response) {
        return invalid("Invalid SAML Response. Not match the saml-schema-protocol-2.0.xsd");
    }

    if let Some(destination) = response.attribute("Destination").filter(|value| !value.is_empty())
        && destination != acs
    {
        return invalid(format!("The response was received at {acs} instead of {destination}"));
    }

    if xml::signature_of(response).is_some() {
        xml::verify_enveloped(response, &certificate)?;
    }
    if xml::signature_of(assertion).is_none() {
        return invalid("The Assertion of the Response is not signed and the SP requires it");
    }
    xml::verify_enveloped(assertion, &certificate)?;

    for issuer in [response, assertion]
        .iter()
        .filter_map(|node| node.children().find(|child| child.has_tag_name((ASSERTION, "Issuer"))))
    {
        let value = issuer.text().unwrap_or_default().trim();
        if value != idp_entity_id {
            return invalid(format!(
                "Invalid issuer in the Assertion/Response (expected '{idp_entity_id}', got '{value}')"
            ));
        }
    }

    if let Some(conditions) = element(assertion, ASSERTION, "Conditions") {
        if let Some(not_before) = time_attribute(conditions, "NotBefore")
            && not_before > now + ALLOWED_CLOCK_DRIFT
        {
            return invalid("Could not validate timestamp: not yet valid. Check system clock.");
        }
        if let Some(not_on_or_after) = time_attribute(conditions, "NotOnOrAfter")
            && not_on_or_after + ALLOWED_CLOCK_DRIFT <= now
        {
            return invalid("Could not validate timestamp: expired. Check system clock.");
        }

        let audiences: Vec<String> = conditions
            .descendants()
            .filter(|node| node.has_tag_name((ASSERTION, "Audience")))
            .filter_map(|node| node.text())
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
            .collect();
        let sp_entity_id = entity_id();
        if !audiences.is_empty() && !audiences.contains(&sp_entity_id) {
            return invalid(format!(
                "Invalid audience for this Response (expected '{sp_entity_id}', got '{}')",
                audiences.join(",")
            ));
        }
    }

    let Some(subject) = element(assertion, ASSERTION, "Subject") else {
        return invalid("NameID not found in the assertion of the Response");
    };
    let confirmed = subject
        .children()
        .filter(|node| node.has_tag_name((ASSERTION, "SubjectConfirmation")))
        .filter(|node| node.attribute("Method") == Some(BEARER))
        .filter_map(|node| element(node, ASSERTION, "SubjectConfirmationData"))
        .any(|data| {
            data.attribute("InResponseTo").is_none_or(|value| value == request_id)
                && data.attribute("Recipient").is_some_and(|value| value == acs)
                && time_attribute(data, "NotOnOrAfter").is_some_and(|value| value + ALLOWED_CLOCK_DRIFT > now)
                && time_attribute(data, "NotBefore").is_none_or(|value| value <= now + ALLOWED_CLOCK_DRIFT)
        });
    if !confirmed {
        return invalid("A valid SubjectConfirmation was not found on this Response");
    }

    let name_id = element(subject, ASSERTION, "NameID")
        .and_then(|node| node.text())
        .map(|text| text.trim().to_owned())
        .unwrap_or_default();
    if name_id.is_empty() {
        return invalid("NameID not found in the assertion of the Response");
    }

    if let Some(session_ends) = element(assertion, ASSERTION, "AuthnStatement")
        .and_then(|statement| time_attribute(statement, "SessionNotOnOrAfter"))
        && session_ends + ALLOWED_CLOCK_DRIFT <= now
    {
        return invalid(
            "The attributes have expired, based on the SessionNotOnOrAfter of the AttributeStatement of this Response",
        );
    }

    let mut attributes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for statement in assertion
        .children()
        .filter(|node| node.has_tag_name((ASSERTION, "AttributeStatement")))
    {
        for attribute in statement
            .children()
            .filter(|node| node.has_tag_name((ASSERTION, "Attribute")))
        {
            let name = attribute.attribute("Name").unwrap_or_default().to_owned();
            if attributes.contains_key(&name) {
                return invalid("Found an Attribute element with duplicated Name");
            }
            let values = attribute
                .children()
                .filter(|node| node.has_tag_name((ASSERTION, "AttributeValue")))
                .map(|node| {
                    node.descendants()
                        .filter(Node::is_text)
                        .filter_map(|text| text.text())
                        .collect::<String>()
                })
                .collect();
            attributes.insert(name, values);
        }
    }

    Ok(ValidAssertion {
        response_id,
        name_id,
        attributes,
    })
}

fn check_status(response: Node<'_, '_>) -> Result<(), SignatureError> {
    let Some(status) = element(response, PROTOCOL, "Status") else {
        return invalid("Missing Status on response");
    };
    let Some(code) = element(status, PROTOCOL, "StatusCode") else {
        return invalid("Missing Status Code on response");
    };
    let value = code.attribute("Value").unwrap_or_default();
    if value == SUCCESS {
        return Ok(());
    }

    let mut message = format!(
        "The status code of the Response was not Success, was {}",
        value.rsplit(':').next().unwrap_or_default()
    );
    if let Some(sub_code) = element(code, PROTOCOL, "StatusCode").and_then(|node| node.attribute("Value")) {
        message.push_str(&format!(" -> {}", sub_code.rsplit(':').next().unwrap_or_default()));
    }
    if let Some(status_message) = element(status, PROTOCOL, "StatusMessage").and_then(|node| node.text()) {
        message.push_str(&format!(" -> {status_message}"));
    }

    invalid(message)
}

fn element<'a, 'input>(node: Node<'a, 'input>, namespace: &str, name: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|child| child.has_tag_name((namespace, name)))
}

fn time_attribute(node: Node<'_, '_>, name: &str) -> Option<i64> {
    node.attribute(name)?
        .trim()
        .parse::<Timestamp>()
        .ok()
        .map(|timestamp| timestamp.as_second())
}

fn attribute(attributes: &BTreeMap<String, Vec<String>>, name: &str, required: bool) -> laravel::Result<String> {
    let value = attributes
        .get(name)
        .and_then(|values| values.first())
        .map(|value| value.trim().to_owned())
        .unwrap_or_default();
    if required && value.is_empty() {
        return Err(sso_error(format!("SAML attribute {name} is missing.")));
    }

    Ok(value)
}

fn state_from(input: &AcsInput) -> laravel::Result<String> {
    let mut state = input.state.clone().filter(|state| !state.is_empty());
    if state.is_none()
        && let Some(relay_state) = &input.relay_state
    {
        let query = relay_state
            .split_once('?')
            .map(|(_, query)| query.split('#').next().unwrap_or_default())
            .unwrap_or_default();
        state = query.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == "state").then(|| {
                urlencoding::decode(value)
                    .map(|value| value.into_owned())
                    .unwrap_or_default()
            })
        });
    }

    match state {
        Some(state) if state.len() == 64 => Ok(state),
        _ => laravel::abort!(400, "Invalid SAML relay state."),
    }
}

async fn assert_safe_metadata_url(url: &str) -> laravel::Result<()> {
    let invalid_url = |message: &str| -> laravel::Error { InvalidInput::new().with("metadata_url", message).into() };
    let Some(rest) = url.strip_prefix("https://") else {
        return Err(invalid_url("Metadata URL must use HTTPS."));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = match authority.strip_prefix('[') {
        Some(bracketed) => bracketed.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    if host.is_empty() {
        return Err(invalid_url("Metadata URL must use HTTPS."));
    }

    let addresses: Vec<IpAddr> = match tokio::net::lookup_host((host, 443)).await {
        Ok(addresses) => addresses.map(|address| address.ip()).filter(IpAddr::is_ipv4).collect(),
        Err(_) => Vec::new(),
    };
    if addresses.is_empty() {
        return Err(invalid_url("Metadata host could not be resolved."));
    }
    if addresses.iter().any(|address| !is_public(address)) {
        return Err(invalid_url("Metadata URL resolves to a private address."));
    }

    Ok(())
}

fn is_public(address: &IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            let [first, second, ..] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || first == 0
                || first >= 240
                || (first == 100 && (64..128).contains(&second)))
        }
        IpAddr::V6(ip) => !(ip.is_loopback() || ip.is_unspecified() || (ip.segments()[0] & 0xfe00) == 0xfc00),
    }
}

fn signs_requests(provider: &IdentityProvider) -> bool {
    !provider.config_string("sp_private_key", "").trim().is_empty()
        && !provider.config_string("sp_certificate", "").trim().is_empty()
}

fn signing_key(provider: &IdentityProvider) -> laravel::Result<Option<RsaKeyPair>> {
    if !signs_requests(provider) {
        return Ok(None);
    }
    let pem = provider.config_string("sp_private_key", "");
    let body: String = pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .flat_map(str::split_whitespace)
        .collect();
    let der = STANDARD
        .decode(body)
        .map_err(|_| laravel::Error::msg("The service provider private key is invalid."))?;

    RsaKeyPair::from_pkcs8(&der)
        .or_else(|_| RsaKeyPair::from_der(&der))
        .map(Some)
        .map_err(|_| laravel::Error::msg("The service provider private key is invalid."))
}

fn saml_time(timestamp: &Timestamp) -> String {
    timestamp.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).expect("the operating system's random number generator failed");

    bytes
}

fn sha256_hex(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

fn string(config: &Map<String, Value>, key: &str) -> String {
    match config.get(key) {
        Some(Value::String(value)) => value.clone(),
        Some(Value::Number(value)) => value.to_string(),
        Some(Value::Bool(true)) => "1".to_owned(),
        _ => String::new(),
    }
}

fn invalid<T>(message: impl Into<String>) -> Result<T, SignatureError> {
    Err(SignatureError(message.into()))
}

fn sso_error(message: impl Into<String>) -> laravel::Error {
    InvalidInput::new().with("sso", message.into()).into()
}
