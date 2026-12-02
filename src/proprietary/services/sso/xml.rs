// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::collections::BTreeMap;

use aws_lc_rs::signature::{self, UnparsedPublicKey};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use roxmltree::{Node, NodeId};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

pub const DSIG: &str = "http://www.w3.org/2000/09/xmldsig#";
const EXC_C14N: &str = "http://www.w3.org/2001/10/xml-exc-c14n#";
const EXC_C14N_WITH_COMMENTS: &str = "http://www.w3.org/2001/10/xml-exc-c14n#WithComments";
const ENVELOPED: &str = "http://www.w3.org/2000/09/xmldsig#enveloped-signature";

/// Why a signature didn't verify, worded for the person setting up the identity provider.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct SignatureError(pub String);

fn fail<T>(message: impl Into<String>) -> Result<T, SignatureError> {
    Err(SignatureError(message.into()))
}

/// The `ds:Signature` child of the element, if it has one.
pub fn signature_of<'a, 'input>(element: Node<'a, 'input>) -> Option<Node<'a, 'input>> {
    element.children().find(|child| child.has_tag_name((DSIG, "Signature")))
}

/// Verifies the enveloped signature of `element` against the certificate (base64 DER).
pub fn verify_enveloped(element: Node<'_, '_>, certificate: &[u8]) -> Result<(), SignatureError> {
    let Some(signature) = signature_of(element) else {
        return fail("No Signature found.");
    };
    let signed_info = child(signature, "SignedInfo")?;
    let canonicalization = child(signed_info, "CanonicalizationMethod")?
        .attribute("Algorithm")
        .unwrap_or_default();
    if canonicalization != EXC_C14N && canonicalization != EXC_C14N_WITH_COMMENTS {
        return fail(format!("Unsupported canonicalization method {canonicalization}."));
    }
    let method = child(signed_info, "SignatureMethod")?
        .attribute("Algorithm")
        .unwrap_or_default();

    let references: Vec<_> = signed_info
        .children()
        .filter(|node| node.has_tag_name((DSIG, "Reference")))
        .collect();
    let [reference] = references.as_slice() else {
        return fail("The signature must reference exactly one element.");
    };
    let id = element.attribute("ID").unwrap_or_default();
    if id.is_empty() || reference.attribute("URI") != Some(format!("#{id}").as_str()) {
        return fail("Found an invalid Signed Element. SAML Response rejected");
    }

    let mut inclusive = Vec::new();
    if let Some(transforms) = reference
        .children()
        .find(|node| node.has_tag_name((DSIG, "Transforms")))
    {
        for transform in transforms.children().filter(Node::is_element) {
            match transform.attribute("Algorithm").unwrap_or_default() {
                ENVELOPED => {}
                EXC_C14N | EXC_C14N_WITH_COMMENTS => inclusive = inclusive_prefixes(transform),
                other => return fail(format!("Unsupported transform {other}.")),
            }
        }
    }

    let canonical = canonicalize(element, Some(signature.id()), &inclusive);
    let digest_method = child(*reference, "DigestMethod")?
        .attribute("Algorithm")
        .unwrap_or_default();
    let digest = match digest_method {
        "http://www.w3.org/2000/09/xmldsig#sha1" => Sha1::digest(canonical.as_bytes()).to_vec(),
        "http://www.w3.org/2001/04/xmlenc#sha256" => Sha256::digest(canonical.as_bytes()).to_vec(),
        "http://www.w3.org/2001/04/xmldsig-more#sha384" => Sha384::digest(canonical.as_bytes()).to_vec(),
        "http://www.w3.org/2001/04/xmlenc#sha512" => Sha512::digest(canonical.as_bytes()).to_vec(),
        other => return fail(format!("Unsupported digest method {other}.")),
    };
    let expected = decode_base64(child(*reference, "DigestValue")?.text().unwrap_or_default())?;
    if digest != expected {
        return fail("Reference validation failed");
    }

    let algorithm: &'static signature::RsaParameters = match method {
        "http://www.w3.org/2000/09/xmldsig#rsa-sha1" => &signature::RSA_PKCS1_2048_8192_SHA1_FOR_LEGACY_USE_ONLY,
        "http://www.w3.org/2001/04/xmldsig-more#rsa-sha256" => &signature::RSA_PKCS1_2048_8192_SHA256,
        "http://www.w3.org/2001/04/xmldsig-more#rsa-sha384" => &signature::RSA_PKCS1_2048_8192_SHA384,
        "http://www.w3.org/2001/04/xmldsig-more#rsa-sha512" => &signature::RSA_PKCS1_2048_8192_SHA512,
        other => return fail(format!("Unsupported signature method {other}.")),
    };
    let signature_value = decode_base64(child(signature, "SignatureValue")?.text().unwrap_or_default())?;
    let signed = canonicalize(signed_info, None, &inclusive_prefixes_of_method(signed_info));
    let public_key = rsa_public_key(certificate)?;

    UnparsedPublicKey::new(algorithm, public_key)
        .verify(signed.as_bytes(), &signature_value)
        .or_else(|_| fail("Signature validation failed. SAML Response rejected"))
}

/// The certificate's DER bytes from base64 text, with or without PEM armor.
pub fn certificate_der(certificate: &str) -> Result<Vec<u8>, SignatureError> {
    let body: String = certificate.lines().filter(|line| !line.starts_with("-----")).collect();

    decode_base64(&body)
}

/// Exclusive XML canonicalization (without comments) of the element, leaving out `excluded`.
pub fn canonicalize(element: Node<'_, '_>, excluded: Option<NodeId>, inclusive: &[String]) -> String {
    let mut output = String::new();
    write_element(element, excluded, inclusive, &BTreeMap::new(), &mut output);

    output
}

fn write_element(
    element: Node<'_, '_>,
    excluded: Option<NodeId>,
    inclusive: &[String],
    rendered: &BTreeMap<String, String>,
    output: &mut String,
) {
    let qname = element_qname(element);
    let prefix = qname.split_once(':').map_or("", |(prefix, _)| prefix);

    let mut used: Vec<String> = vec![prefix.to_owned()];
    for attribute in element.attributes() {
        let name = attribute_qname(element, &attribute);
        if let Some((attribute_prefix, _)) = name.split_once(':') {
            used.push(attribute_prefix.to_owned());
        }
    }
    used.extend(inclusive.iter().cloned());

    let mut declarations: BTreeMap<String, String> = BTreeMap::new();
    for used_prefix in used {
        if used_prefix == "xml" || declarations.contains_key(&used_prefix) {
            continue;
        }
        let uri = if used_prefix.is_empty() {
            element.default_namespace().unwrap_or_default().to_owned()
        } else {
            match element
                .namespaces()
                .find(|namespace| namespace.name() == Some(used_prefix.as_str()))
            {
                Some(namespace) => namespace.uri().to_owned(),
                None => continue,
            }
        };
        let already = rendered
            .get(&used_prefix)
            .map_or(used_prefix.is_empty() && uri.is_empty(), |current| *current == uri);
        if !already {
            declarations.insert(used_prefix, uri);
        }
    }

    output.push('<');
    output.push_str(qname);
    for (declared_prefix, uri) in &declarations {
        if declared_prefix.is_empty() {
            output.push_str(" xmlns=\"");
        } else {
            output.push_str(" xmlns:");
            output.push_str(declared_prefix);
            output.push_str("=\"");
        }
        escape_attribute(uri, output);
        output.push('"');
    }

    let mut attributes: Vec<(&str, &str, &str, &str)> = element
        .attributes()
        .map(|attribute| {
            (
                attribute.namespace().unwrap_or_default(),
                attribute.name(),
                attribute_qname(element, &attribute),
                attribute.value(),
            )
        })
        .collect();
    attributes.sort_by(|left, right| (left.0, left.1).cmp(&(right.0, right.1)));
    for (_, _, name, value) in attributes {
        output.push(' ');
        output.push_str(name);
        output.push_str("=\"");
        escape_attribute(value, output);
        output.push('"');
    }
    output.push('>');

    let mut scope = rendered.clone();
    scope.extend(declarations);
    for node in element.children() {
        if Some(node.id()) == excluded {
            continue;
        }
        if node.is_element() {
            write_element(node, excluded, inclusive, &scope, output);
        } else if node.is_text() {
            escape_text(node.text().unwrap_or_default(), output);
        } else if let Some(pi) = node.pi() {
            output.push_str("<?");
            output.push_str(pi.target);
            if let Some(value) = pi.value {
                output.push(' ');
                output.push_str(value);
            }
            output.push_str("?>");
        }
    }

    output.push_str("</");
    output.push_str(qname);
    output.push('>');
}

fn element_qname<'input>(element: Node<'_, 'input>) -> &'input str {
    let input = element.document().input_text();
    let start = element.range().start + 1;
    let rest = &input[start..];
    let end = rest
        .find(|character: char| character.is_whitespace() || character == '>' || character == '/')
        .unwrap_or(rest.len());

    &rest[..end]
}

fn attribute_qname<'input>(element: Node<'_, 'input>, attribute: &roxmltree::Attribute<'_, 'input>) -> &'input str {
    &element.document().input_text()[attribute.range_qname()]
}

fn inclusive_prefixes(transform: Node<'_, '_>) -> Vec<String> {
    transform
        .children()
        .find(|node| node.has_tag_name((EXC_C14N, "InclusiveNamespaces")))
        .and_then(|node| node.attribute("PrefixList"))
        .map(|list| {
            list.split_whitespace()
                .map(|prefix| {
                    if prefix == "#default" {
                        String::new()
                    } else {
                        prefix.to_owned()
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn inclusive_prefixes_of_method(signed_info: Node<'_, '_>) -> Vec<String> {
    signed_info
        .children()
        .find(|node| node.has_tag_name((DSIG, "CanonicalizationMethod")))
        .map(inclusive_prefixes)
        .unwrap_or_default()
}

fn escape_text(text: &str, output: &mut String) {
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '\r' => output.push_str("&#xD;"),
            other => output.push(other),
        }
    }
}

fn escape_attribute(text: &str, output: &mut String) {
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '"' => output.push_str("&quot;"),
            '\t' => output.push_str("&#x9;"),
            '\n' => output.push_str("&#xA;"),
            '\r' => output.push_str("&#xD;"),
            other => output.push(other),
        }
    }
}

/// Escapes text for an XML attribute value or element content.
pub fn escape(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            other => output.push(other),
        }
    }

    output
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Result<Node<'a, 'input>, SignatureError> {
    match node.children().find(|child| child.has_tag_name((DSIG, name))) {
        Some(child) => Ok(child),
        None => fail(format!("The signature has no {name}.")),
    }
}

fn decode_base64(text: &str) -> Result<Vec<u8>, SignatureError> {
    let compact: String = text.chars().filter(|character| !character.is_whitespace()).collect();

    STANDARD
        .decode(compact)
        .or_else(|_| fail("Invalid base64 in the signature."))
}

fn rsa_public_key(certificate: &[u8]) -> Result<Vec<u8>, SignatureError> {
    match x509_parser::parse_x509_certificate(certificate) {
        Ok((_, parsed)) => Ok(parsed.public_key().subject_public_key.data.to_vec()),
        Err(_) => fail("The identity provider certificate is invalid."),
    }
}
