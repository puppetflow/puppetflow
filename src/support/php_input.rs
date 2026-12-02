use serde_json::{Map, Value};

use crate::support::coerce;

/// Top-level fields that `TrimStrings` leaves untrimmed (`bootstrap/app.php`).
const UNTRIMMED: [&str; 2] = ["code", "default_flow_code"];

/// The query string as PHP decodes it (`a[]=1&b[k]=2`), after Laravel's `TrimStrings` and
/// `ConvertEmptyStringsToNull` middleware.
pub fn query(query: Option<&str>) -> Value {
    let pairs = query
        .unwrap_or_default()
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(key), Value::String(decode(value)))
        });

    normalize(form(pairs))
}

/// The URL as Laravel's `Request::fullUrl` reports it: no trailing slash on the path (the root is
/// `http://host`) and the query normalized like Symfony's `getQueryString`.
pub fn full_url(url: &str) -> String {
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let base = base.trim_end_matches('/');
    let query = normalized_query(query);
    if query.is_empty() {
        base.to_owned()
    } else {
        format!("{base}?{query}")
    }
}

/// The query string as Symfony's `Request::normalizeQueryString` rebuilds it: decoded like PHP, top-level
/// keys sorted (`ksort`) and re-encoded by `http_build_query` with RFC 3986 escaping.
pub fn normalized_query(query: &str) -> String {
    let pairs = query.split('&').filter(|pair| !pair.is_empty()).map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (decode(key), Value::String(decode(value)))
    });
    let Value::Object(map) = form(pairs) else {
        return String::new();
    };
    let mut entries: Vec<(String, Value)> = map.into_iter().collect();
    entries.sort_by(
        |(left, _), (right, _)| match (left.parse::<i64>(), right.parse::<i64>()) {
            (Ok(left), Ok(right)) => left.cmp(&right),
            _ => left.cmp(right),
        },
    );
    let mut parts = Vec::new();
    for (key, value) in &entries {
        build_query(&urlencoding::encode(key), value, &mut parts);
    }

    parts.join("&")
}

fn build_query(prefix: &str, value: &Value, parts: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, item) in map {
                build_query(&format!("{prefix}%5B{}%5D", urlencoding::encode(key)), item, parts);
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                build_query(&format!("{prefix}%5B{index}%5D"), item, parts);
            }
        }
        Value::String(text) => parts.push(format!("{prefix}={}", urlencoding::encode(text))),
        Value::Null => {}
        other => parts.push(format!("{prefix}={}", urlencoding::encode(&other.to_string()))),
    }
}

/// Named values nested as PHP registers request variables: `a[b][]` appends to `b` of `a`, and
/// `.` or spaces in a top-level name become `_`.
pub fn form(pairs: impl IntoIterator<Item = (String, Value)>) -> Value {
    let mut input = Value::Object(Map::new());
    for (key, value) in pairs {
        let (base, segments) = segments(&key);
        if base.is_empty() {
            continue;
        }
        let path: Vec<String> = std::iter::once(base).chain(segments).collect();
        insert(&mut input, &path, value);
    }

    input
}

/// Decoded input after Laravel's `TrimStrings` and `ConvertEmptyStringsToNull` middleware.
pub fn normalize(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, item)| {
                    let trim = !(item.is_string() && UNTRIMMED.contains(&key.as_str()));
                    (key, clean(item, trim))
                })
                .collect(),
        ),
        other => clean(other, true),
    }
}

fn clean(value: Value, trim: bool) -> Value {
    match value {
        Value::String(text) => {
            let text = if trim { coerce::trim(&text) } else { text.as_str() };
            if text.is_empty() {
                Value::Null
            } else {
                Value::String(text.to_owned())
            }
        }
        Value::Array(items) => Value::Array(items.into_iter().map(|item| clean(item, true)).collect()),
        Value::Object(map) => Value::Object(map.into_iter().map(|(key, item)| (key, clean(item, true))).collect()),
        other => other,
    }
}

fn decode(value: &str) -> String {
    let value = value.replace('+', " ");
    urlencoding::decode(&value).map_or(value.clone(), |decoded| decoded.into_owned())
}

/// `a[b][]` is `a` with the segments `b` and `` (an appended entry).
fn segments(key: &str) -> (String, Vec<String>) {
    let key = key.trim_start_matches(' ');
    let Some(open) = key.find('[') else {
        return (mangle(key), Vec::new());
    };
    if !key[open..].contains(']') {
        return (format!("{}_{}", mangle(&key[..open]), &key[open + 1..]), Vec::new());
    }
    let base = mangle(&key[..open]);
    let mut segments = Vec::new();
    let mut rest = &key[open..];
    while let Some(stripped) = rest.strip_prefix('[') {
        let Some(close) = stripped.find(']') else {
            break;
        };
        segments.push(stripped[..close].to_owned());
        rest = &stripped[close + 1..];
    }

    (base, segments)
}

fn mangle(name: &str) -> String {
    name.replace([' ', '.'], "_")
}

fn insert(target: &mut Value, path: &[String], value: Value) {
    let Some((segment, rest)) = path.split_first() else {
        *target = value;
        return;
    };
    if !coerce::is_array(target) {
        *target = if segment.is_empty() {
            Value::Array(Vec::new())
        } else {
            Value::Object(Map::new())
        };
    }
    if let Value::Array(items) = target
        && !segment.is_empty()
    {
        let map = std::mem::take(items)
            .into_iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item))
            .collect();
        *target = Value::Object(map);
    }

    let slot = match target {
        Value::Array(items) => {
            items.push(Value::Null);
            items.last_mut()
        }
        Value::Object(map) => {
            let key = if segment.is_empty() {
                map.keys()
                    .filter_map(|key| key.parse::<i64>().ok())
                    .max()
                    .map_or(0, |max| max + 1)
                    .to_string()
            } else {
                segment.clone()
            };
            Some(map.entry(key).or_insert(Value::Null))
        }
        _ => None,
    };
    if let Some(slot) = slot {
        insert(slot, rest, value);
    }
}
