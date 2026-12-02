use std::sync::LazyLock;

use base64::Engine;
use base64::alphabet;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use indexmap::IndexMap;
use laravel::time::{Timestamp, fmt};
use regex::Regex;
use serde_json::{Map, Value};

static HEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\S+):\s*(.*)$").expect("valid regex"));
static CONTINUATION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s+(.*)$").expect("valid regex"));
static ENCODED_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"=\?[^?\s]+\?[bqBQ]\?[^?]*\?=").expect("valid regex"));
static BOUNDARY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)boundary="?([^";]+)"?"#).expect("valid regex"));

const BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

/// A MIME structure deeper or with more parts than the server accepts.
#[derive(Debug)]
pub struct MimeLimitExceeded;

pub struct Message {
    pub headers: Map<String, Value>,
    pub subject: Option<String>,
    pub message_id: Option<String>,
    pub date: Option<Timestamp>,
    pub text_body: String,
    pub html_body: String,
}

/// Parses the headers and the text and HTML bodies of a received message.
pub fn parse(raw: &[u8], max_depth: i64, max_parts: i64) -> Result<Message, MimeLimitExceeded> {
    let (header_block, body_block) = split_headers(raw).unwrap_or((raw, &[]));
    let headers = parse_headers(header_block);
    let subject = header(&headers, &["Subject", "subject"]).map(decode_header_value);
    let message_id = header(&headers, &["Message-ID", "Message-Id", "message-id"]).map(str::to_owned);
    let date = header(&headers, &["Date", "date"])
        .filter(|date| !date.is_empty() && *date != "0")
        .and_then(parse_date);
    let content_type = header(&headers, &["Content-Type", "content-type"]).unwrap_or("text/plain");

    let mut text_body = Vec::new();
    let mut html_body = Vec::new();
    if contains_ignore_case(content_type, "multipart/") {
        let mut part_count = 0;
        parse_multipart(
            content_type,
            body_block,
            &mut text_body,
            &mut html_body,
            1,
            &mut part_count,
            max_depth,
            max_parts,
        )?;
    } else if contains_ignore_case(content_type, "text/html") {
        html_body = decode_body(body_block, &headers);
    } else {
        text_body = decode_body(body_block, &headers);
    }

    Ok(Message {
        headers: headers
            .into_iter()
            .map(|(name, value)| (name, Value::String(value)))
            .collect(),
        subject,
        message_id,
        date,
        text_body: String::from_utf8_lossy(&text_body).into_owned(),
        html_body: String::from_utf8_lossy(&html_body).into_owned(),
    })
}

/// Removes the extra leading dot of each line that SMTP's transparency procedure added.
pub fn dot_unstuff(raw: &[u8]) -> Vec<u8> {
    let mut unstuffed = Vec::with_capacity(raw.len());
    let mut index = 0;
    if raw.starts_with(b"..") {
        unstuffed.push(b'.');
        index = 2;
    }
    while index < raw.len() {
        if raw[index..].starts_with(b"\r\n..") {
            unstuffed.extend_from_slice(b"\r\n.");
            index += 4;
        } else {
            unstuffed.push(raw[index]);
            index += 1;
        }
    }

    unstuffed
}

pub fn header_length(raw: &[u8]) -> usize {
    find(raw, b"\r\n\r\n")
        .or_else(|| find(raw, b"\n\n"))
        .unwrap_or(raw.len())
}

pub fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

fn split_headers(raw: &[u8]) -> Option<(&[u8], &[u8])> {
    if let Some(end) = find(raw, b"\r\n\r\n") {
        return Some((&raw[..end], &raw[end + 4..]));
    }

    find(raw, b"\n\n").map(|end| (&raw[..end], &raw[end + 2..]))
}

fn parse_headers(block: &[u8]) -> IndexMap<String, String> {
    let block = String::from_utf8_lossy(block);
    let mut headers: IndexMap<String, String> = IndexMap::new();
    let mut current: Option<String> = None;

    for line in block.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            break;
        }

        if let Some(captures) = HEADER.captures(line) {
            let name = captures[1].to_owned();
            headers.insert(name.clone(), captures[2].to_owned());
            current = Some(name);
        } else if let Some(name) = current.as_ref().filter(|name| *name != "0")
            && let Some(captures) = CONTINUATION.captures(line)
            && let Some(value) = headers.get_mut(name)
        {
            value.push(' ');
            value.push_str(&captures[1]);
        }
    }

    headers
}

fn header<'a>(headers: &'a IndexMap<String, String>, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|name| headers.get(*name)).map(String::as_str)
}

fn decode_header_value(value: &str) -> String {
    if !ENCODED_WORD.is_match(value) {
        return value.to_owned();
    }

    rfc2047_decoder::decode(value.as_bytes()).unwrap_or_else(|_| value.to_owned())
}

fn parse_date(value: &str) -> Option<Timestamp> {
    let value = value.trim();
    let without_comment = match value.rfind('(') {
        Some(start) if value.ends_with(')') => value[..start].trim_end(),
        _ => value,
    };

    fmt::rfc2822::parse(without_comment)
        .map(|date| date.timestamp())
        .ok()
        .or_else(|| without_comment.parse::<Timestamp>().ok())
}

fn decode_body(body: &[u8], headers: &IndexMap<String, String>) -> Vec<u8> {
    let encoding = header(headers, &["Content-Transfer-Encoding", "content-transfer-encoding"]).unwrap_or("7bit");

    match encoding.trim().to_ascii_lowercase().as_str() {
        "base64" => decode_base64(body).unwrap_or_default(),
        "quoted-printable" => decode_quoted_printable(body),
        _ => body.to_vec(),
    }
}

fn decode_base64(body: &[u8]) -> Option<Vec<u8>> {
    let compact: Vec<u8> = body
        .iter()
        .copied()
        .filter(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
        .collect();

    BASE64.decode(compact).ok()
}

fn decode_quoted_printable(body: &[u8]) -> Vec<u8> {
    let mut decoded = Vec::with_capacity(body.len());
    let mut index = 0;
    while index < body.len() && body[index] != 0 {
        if body[index] != b'=' {
            decoded.push(body[index]);
            index += 1;
            continue;
        }

        if let (Some(high), Some(low)) = (
            body.get(index + 1).and_then(|byte| hex_value(*byte)),
            body.get(index + 2).and_then(|byte| hex_value(*byte)),
        ) {
            decoded.push(high << 4 | low);
            index += 3;
            continue;
        }

        let mut offset = 1;
        while matches!(body.get(index + offset), Some(b' ' | b'\t')) {
            offset += 1;
        }
        match (body.get(index + offset), body.get(index + offset + 1)) {
            (None | Some(0), _) => index += offset,
            (Some(b'\r'), Some(b'\n')) => index += offset + 2,
            (Some(b'\r' | b'\n'), _) => index += offset + 1,
            _ => {
                decoded.push(b'=');
                index += 1;
            }
        }
    }

    decoded
}

fn hex_value(byte: u8) -> Option<u8> {
    (byte as char).to_digit(16).map(|digit| digit as u8)
}

#[allow(clippy::too_many_arguments)]
fn parse_multipart(
    content_type: &str,
    body: &[u8],
    text_body: &mut Vec<u8>,
    html_body: &mut Vec<u8>,
    depth: i64,
    part_count: &mut i64,
    max_depth: i64,
    max_parts: i64,
) -> Result<(), MimeLimitExceeded> {
    if depth > max_depth {
        return Err(MimeLimitExceeded);
    }
    let Some(boundary) = BOUNDARY.captures(content_type).map(|captures| captures[1].to_owned()) else {
        *text_body = body.to_vec();

        return Ok(());
    };

    let remaining_parts = max_parts - *part_count;
    if remaining_parts < 1 {
        return Err(MimeLimitExceeded);
    }

    for part in multipart_parts(body, &boundary, remaining_parts)? {
        if part.is_empty() {
            continue;
        }
        *part_count += 1;
        if *part_count > max_parts {
            return Err(MimeLimitExceeded);
        }

        let Some((part_header_block, part_body)) = split_headers(part) else {
            continue;
        };
        let part_headers = parse_headers(part_header_block);
        let part_content_type = header(&part_headers, &["Content-Type", "content-type"]).unwrap_or("text/plain");

        if contains_ignore_case(part_content_type, "multipart/") {
            parse_multipart(
                part_content_type,
                part_body,
                text_body,
                html_body,
                depth + 1,
                part_count,
                max_depth,
                max_parts,
            )?;
        } else if contains_ignore_case(part_content_type, "text/html") {
            *html_body = decode_body(part_body, &part_headers);
        } else if contains_ignore_case(part_content_type, "text/plain") {
            *text_body = decode_body(part_body, &part_headers);
        }
    }

    Ok(())
}

fn multipart_parts<'a>(body: &'a [u8], boundary: &str, maximum: i64) -> Result<Vec<&'a [u8]>, MimeLimitExceeded> {
    let pattern = format!(r"(?:\A|\r\n|\n)--{}(--)?[ \t]*(?:\r\n|\n|\z)", regex::escape(boundary));
    let Ok(delimiter) = regex::bytes::Regex::new(&pattern) else {
        return Ok(Vec::new());
    };

    let mut parts = Vec::new();
    let mut part_start = None;
    let mut started_parts = 0;
    for captures in delimiter.captures_iter(body) {
        let whole = captures.get(0).expect("the whole match");
        if let Some(start) = part_start {
            parts.push(&body[start..whole.start()]);
        }
        if captures.get(1).is_some() {
            return Ok(parts);
        }

        started_parts += 1;
        if started_parts > maximum {
            return Err(MimeLimitExceeded);
        }
        part_start = Some(whole.end());
    }

    if let Some(start) = part_start {
        parts.push(&body[start..]);
    }

    Ok(parts)
}

fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    haystack.to_ascii_lowercase().contains(needle)
}
