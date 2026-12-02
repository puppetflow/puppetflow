//! MIME types as PHP's `finfo` (`FILEINFO_MIME_TYPE`, PHP's bundled libmagic) reports them for
//! common files.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The most bytes libmagic reads from a file (`MAGIC_PARAM_BYTES_MAX`).
const BYTES_MAX: usize = 7 * 1024 * 1024;

/// How far libmagic's `search/4096` text rules look.
const SEARCH_RANGE: usize = 4096;

/// How far libmagic's regex rules look (`MAGIC_PARAM_REGEX_MAX`).
const REGEX_MAX: usize = 8192;

const ZIP_HEADER: &[u8] = b"PK\x03\x04";

/// libmagic's HTML rules (`Magdir/sgml`), matched case-insensitively.
const HTML_MARKERS: [&str; 14] = [
    "<!doctype html",
    "<head>",
    "<head ",
    "<title>",
    "<title ",
    "<html>",
    "<html ",
    "<script>",
    "<script ",
    "<style>",
    "<style ",
    "<table>",
    "<table ",
    "<a href=",
];

/// `finfo->buffer($bytes)`.
pub fn detect(bytes: &[u8]) -> &'static str {
    let bytes = &bytes[..bytes.len().min(BYTES_MAX)];
    if bytes.is_empty() {
        return "application/x-empty";
    }

    let text = looks_text(bytes);
    if is_tar(bytes) {
        return "application/x-tar";
    }
    if let Some(mime_type) = json_type(bytes) {
        return mime_type;
    }
    if text && is_csv(bytes) {
        return "text/csv";
    }
    if let Some(mime_type) = binary(bytes) {
        return mime_type;
    }
    if !text {
        return "application/octet-stream";
    }
    if is_utf16(bytes) {
        return "text/plain";
    }

    text_type(bytes)
}

/// `finfo->file($path)`, `None` when the file can't be read.
pub fn detect_path(path: &Path) -> Option<&'static str> {
    let mut sample = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(BYTES_MAX as u64)
        .read_to_end(&mut sample)
        .ok()?;

    Some(detect(&sample))
}

/// [`detect_path`] off the async runtime.
pub async fn detect_file(path: PathBuf) -> Option<String> {
    tokio::task::spawn_blocking(move || detect_path(&path).map(str::to_owned))
        .await
        .ok()
        .flatten()
}

/// libmagic's `file_encoding`: ASCII, ISO-8859 or extended ASCII bytes only, or UTF-16 with a BOM.
fn looks_text(bytes: &[u8]) -> bool {
    is_utf16(bytes)
        || bytes
            .iter()
            .all(|byte| !matches!(byte, 0x00..=0x06 | 0x0E..=0x1A | 0x1C..=0x1F | 0x7F))
}

fn is_utf16(bytes: &[u8]) -> bool {
    bytes.len().is_multiple_of(2) && (bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]))
}

/// A tar header whose checksum adds up, as libmagic's `is_tar` checks.
fn is_tar(bytes: &[u8]) -> bool {
    let Some(header) = bytes.get(..512) else {
        return false;
    };
    let Some(expected) = from_octal(&header[148..156]) else {
        return false;
    };
    let sum: u32 = header
        .iter()
        .enumerate()
        .map(|(index, byte)| {
            if (148..156).contains(&index) {
                u32::from(b' ')
            } else {
                u32::from(*byte)
            }
        })
        .sum();

    sum == expected
}

/// libmagic's `from_oct`: octal digits after optional blanks, ended by a blank or `NUL`.
fn from_octal(field: &[u8]) -> Option<u32> {
    let start = field.iter().position(|byte| !byte.is_ascii_whitespace())?;
    let digits = field[start..]
        .iter()
        .take_while(|byte| (b'0'..=b'7').contains(*byte))
        .count();
    if field
        .get(start + digits)
        .is_some_and(|byte| *byte != 0 && !byte.is_ascii_whitespace())
    {
        return None;
    }

    field[start..start + digits].iter().try_fold(0_u32, |value, byte| {
        value.checked_mul(8)?.checked_add(u32::from(byte - b'0'))
    })
}

/// libmagic's `is_json`: the whole buffer is a JSON object or array, or several of them (NDJSON).
fn json_type(bytes: &[u8]) -> Option<&'static str> {
    let mut count = 0;
    for value in serde_json::Deserializer::from_slice(bytes).into_iter::<Value>() {
        let value = value.ok()?;
        if !value.is_object() && !value.is_array() {
            return None;
        }
        count += 1;
    }

    match count {
        0 => None,
        1 => Some("application/json"),
        _ => Some("application/x-ndjson"),
    }
}

/// libmagic's `is_csv`: the same non-zero number of commas on each of the first ten lines, or on
/// more than two lines of a shorter file.
fn is_csv(bytes: &[u8]) -> bool {
    const CSV_LINES: usize = 10;

    let (mut fields, mut expected, mut lines) = (0_usize, 0_usize, 0_usize);
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        index += 1;
        match byte {
            b'"' => index = skip_quoted(bytes, index),
            b',' => fields += 1,
            b'\n' => {
                lines += 1;
                if lines == CSV_LINES {
                    return expected != 0 && expected == fields;
                }
                if expected == 0 {
                    if fields == 0 {
                        return false;
                    }
                    expected = fields;
                } else if expected != fields {
                    return false;
                }
                fields = 0;
            }
            _ => {}
        }
    }

    expected != 0 && lines >= 2
}

/// The index after a quoted CSV field opened just before `index`, `""` being an escaped quote.
fn skip_quoted(bytes: &[u8], mut index: usize) -> usize {
    let mut quote = false;
    while index < bytes.len() {
        let byte = bytes[index];
        index += 1;
        if byte != b'"' {
            if quote {
                return index - 1;
            }
            continue;
        }
        quote = !quote;
    }

    bytes.len()
}

/// Binary signatures, with libmagic's names where `infer` names a type differently.
fn binary(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"GIF8") {
        return Some("image/gif");
    }
    if let Some(mime_type) = compound_document(bytes).or_else(|| ooxml(bytes)) {
        return Some(mime_type);
    }

    let kind = infer::get(bytes)?;
    if kind.matcher_type() == infer::MatcherType::Text {
        return None;
    }

    Some(match kind.mime_type() {
        "application/octet-stream" => return None,
        "application/vnd.sqlite3" if bytes.get(16..18).is_none_or(|page_size| page_size == [0, 0]) => return None,
        "image/heif" if is_heic(bytes) => "image/heic",
        "audio/m4a" => "audio/x-m4a",
        "audio/x-flac" => "audio/flac",
        "audio/opus" => "audio/ogg",
        "audio/aac" => "audio/x-hx-aac-adts",
        "video/x-ms-wmv" => "video/x-ms-asf",
        "application/font-woff" if bytes.starts_with(b"wOF2") => "font/woff2",
        "application/font-woff" => "font/woff",
        "application/font-sfnt" => "font/sfnt",
        "application/java" => "application/x-java-applet",
        "application/vnd.rar" => "application/x-rar",
        "application/rtf" => "text/rtf",
        "application/x-unix-archive" => "application/x-archive",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        | "application/vnd.openxmlformats-officedocument.presentationml.presentation" => "application/zip",
        other => other,
    })
}

/// libmagic's `Magdir/msooxml` rules, with their offset arithmetic. A match without a MIME type
/// ("Microsoft OOXML") reports `application/octet-stream`; no match leaves the file to the zip rule.
fn ooxml(bytes: &[u8]) -> Option<&'static str> {
    const PACKAGE: [&[u8]; 4] = [b"[Content_Types].xml", b"_rels/.rels", b"docProps", b"customXml"];

    if !bytes.starts_with(ZIP_HEADER) {
        return None;
    }
    if let Some(mime_type) = bytes.get(30..).and_then(ooxml_kind) {
        return Some(mime_type);
    }
    let window = bytes.get(30..bytes.len().min(30 + REGEX_MAX))?;

    let mut described = false;
    if PACKAGE.iter().any(|name| find(window, name).is_some()) {
        let start = u32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]) as usize + 49;
        match package_entries(bytes, start) {
            Ooxml::Typed(mime_type) => return Some(mime_type),
            Ooxml::Described => described = true,
            Ooxml::Unmatched => {}
        }
    }
    if let Some(position) = find(window, b"[trash]") {
        match trash_entries(bytes, 30 + position + b"[trash]".len() + 26) {
            Ooxml::Typed(mime_type) => return Some(mime_type),
            Ooxml::Described => described = true,
            Ooxml::Unmatched => {}
        }
    }

    described.then_some("application/octet-stream")
}

enum Ooxml {
    Typed(&'static str),
    Described,
    Unmatched,
}

/// The `[Content_Types].xml` branch: up to three entries, each found 26 bytes past the previous
/// match, the last one described as "Microsoft OOXML" when it isn't an Office part.
fn package_entries(bytes: &[u8], start: usize) -> Ooxml {
    let Some(second) = search_zip_header(bytes, start) else {
        return Ooxml::Unmatched;
    };
    let Some(mut entry) = search_zip_header(bytes, second + 30) else {
        return Ooxml::Unmatched;
    };
    for remaining in (0..3).rev() {
        if let Some(mime_type) = bytes.get(entry + 30..).and_then(ooxml_kind) {
            return Ooxml::Typed(mime_type);
        }
        if remaining == 0 {
            return Ooxml::Described;
        }
        let Some(next) = search_zip_header(bytes, entry + 56) else {
            return Ooxml::Unmatched;
        };
        entry = next;
    }

    Ooxml::Unmatched
}

/// The `[trash]` branch: two entries, described as "Microsoft OOXML" when neither is an Office part.
fn trash_entries(bytes: &[u8], start: usize) -> Ooxml {
    let Some(first) = search_zip_header(bytes, start) else {
        return Ooxml::Unmatched;
    };
    let Some(entry) = search_zip_header(bytes, first + 30) else {
        return Ooxml::Unmatched;
    };
    if let Some(mime_type) = bytes.get(entry + 30..).and_then(ooxml_kind) {
        return Ooxml::Typed(mime_type);
    }
    match search_zip_header(bytes, entry + 56).and_then(|next| bytes.get(next + 30..)) {
        Some(name) => ooxml_kind(name).map_or(Ooxml::Described, Ooxml::Typed),
        None => Ooxml::Described,
    }
}

fn ooxml_kind(name: &[u8]) -> Option<&'static str> {
    if name.starts_with(b"word/") {
        Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
    } else if name.starts_with(b"ppt/") {
        Some("application/vnd.openxmlformats-officedocument.presentationml.presentation")
    } else if name.starts_with(b"xl/") {
        Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
    } else if name.starts_with(b"visio/") {
        Some("application/vnd.ms-visio.drawing.main+xml")
    } else if name.starts_with(b"AppManifest.xaml") {
        Some("application/x-silverlight-app")
    } else {
        None
    }
}

/// libmagic's `search/6000 PK\003\004`: the first local file header starting within 6,000 bytes.
fn search_zip_header(bytes: &[u8], offset: usize) -> Option<usize> {
    let window = bytes.get(offset..)?;
    let window = &window[..window.len().min(6000 + ZIP_HEADER.len() - 1)];

    find(window, ZIP_HEADER).map(|position| offset + position)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

/// libmagic's CDF reader, far enough to tell Word, Excel, PowerPoint and Outlook files by their
/// streams. A compound document it can't read falls back to the `x-ole-storage` signature.
fn compound_document(bytes: &[u8]) -> Option<&'static str> {
    if !bytes.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1") {
        return None;
    }

    Some(compound_document_kind(bytes).unwrap_or("application/x-ole-storage"))
}

fn compound_document_kind(bytes: &[u8]) -> Option<&'static str> {
    const END_OF_CHAIN: u32 = 0xFFFF_FFFA;

    let u32_at = |offset: usize| {
        bytes
            .get(offset..offset + 4)
            .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
    };
    let shift = u32::from(u16::from_le_bytes([*bytes.get(0x1E)?, *bytes.get(0x1F)?]));
    if !(7..=20).contains(&shift) {
        return None;
    }
    let sector_size = 1_usize << shift;
    let sector = |id: u32| {
        let start = (id as usize).checked_add(1)?.checked_mul(sector_size)?;
        bytes.get(start..start.checked_add(sector_size)?)
    };

    let mut fat = Vec::new();
    for index in 0..(u32_at(0x2C)? as usize).min(109) {
        fat.extend(
            sector(u32_at(0x4C + index * 4)?)?
                .as_chunks::<4>()
                .0
                .iter()
                .map(|word| u32::from_le_bytes(*word)),
        );
    }
    let chain = |start: u32| {
        let mut ids = Vec::new();
        let mut id = start;
        while id < END_OF_CHAIN {
            if ids.len() > fat.len() {
                return None;
            }
            ids.push(id);
            id = *fat.get(id as usize)?;
        }
        Some(ids)
    };

    let mut streams = Vec::new();
    let mut root = None;
    for id in chain(u32_at(0x30)?)? {
        for entry in sector(id)?.as_chunks::<128>().0 {
            let length = usize::from(u16::from_le_bytes([entry[64], entry[65]])).min(64);
            let name: Vec<u16> = entry[..length]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|unit| u16::from_le_bytes(*unit))
                .take_while(|unit| *unit != 0)
                .collect();
            if entry[66] == 5 && root.is_none() {
                root = Some(u32::from_le_bytes([entry[116], entry[117], entry[118], entry[119]]));
            }
            streams.push(String::from_utf16_lossy(&name));
        }
    }
    for id in chain(root?)? {
        sector(id)?;
    }

    let has = |names: &[&str]| streams.iter().any(|stream| names.contains(&stream.as_str()));
    if has(&["EncryptedPackage"]) {
        None
    } else if has(&["Book", "Workbook"]) {
        Some("application/vnd.ms-excel")
    } else if has(&["WordDocument"]) {
        Some("application/msword")
    } else if has(&["PowerPoint Document"]) {
        Some("application/vnd.ms-powerpoint")
    } else if has(&["__properties_version1.0"]) {
        Some("application/vnd.ms-outlook")
    } else {
        None
    }
}

fn is_heic(bytes: &[u8]) -> bool {
    bytes
        .get(8..12)
        .is_some_and(|brand| [b"heic", b"heix", b"heim", b"heis"].iter().any(|heic| brand == *heic))
}

/// libmagic's text rules for the formats a browser or a flow commonly uploads.
fn text_type(bytes: &[u8]) -> &'static str {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(SEARCH_RANGE + 32)]).to_lowercase();
    let squeezed = squeeze_whitespace(&head);

    if let Some(interpreter) = head.strip_prefix("#!") {
        return script_type(interpreter);
    }
    if head.starts_with("<?php") {
        return "text/x-php";
    }
    if bytes.starts_with(b"<?xml") {
        let body = bytes.get(19..bytes.len().min(19 + SEARCH_RANGE)).unwrap_or_default();
        return if find(body, b"<svg").is_some() {
            "image/svg+xml"
        } else {
            "text/xml"
        };
    }
    if bytes.starts_with(b"<svg") || squeezed.contains("<!doctype svg") {
        return "image/svg+xml";
    }
    if HTML_MARKERS.iter().any(|marker| squeezed.contains(marker)) {
        return "text/html";
    }
    if head.starts_with("begin:vcard") {
        return "text/vcard";
    }
    if head.starts_with("begin:vcalendar") {
        return "text/calendar";
    }

    "text/plain"
}

fn squeeze_whitespace(text: &str) -> String {
    let mut squeezed = String::with_capacity(text.len());
    let mut blank = false;
    for character in text.chars() {
        if character.is_ascii_whitespace() {
            if !blank {
                squeezed.push(' ');
            }
            blank = true;
        } else {
            squeezed.push(character);
            blank = false;
        }
    }

    squeezed
}

fn script_type(shebang: &str) -> &'static str {
    let line = shebang.lines().next().unwrap_or_default();
    let mut words = line.split_whitespace();
    let program = words.next().unwrap_or_default();
    let mut name = program.rsplit('/').next().unwrap_or_default();
    if name == "env" {
        name = words.find(|word| !word.starts_with('-')).unwrap_or_default();
    }

    match name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.') {
        "sh" | "bash" | "dash" | "zsh" | "ksh" | "ash" => "text/x-shellscript",
        "python" => "text/x-script.python",
        "perl" => "text/x-perl",
        "ruby" => "text/x-ruby",
        "node" | "nodejs" => "application/javascript",
        _ => "text/plain",
    }
}
