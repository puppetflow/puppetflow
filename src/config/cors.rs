use laravel::config::cors::{Allowed, Cors, OriginPattern};
use laravel::config::{self, Env};
use laravel::time::ToSpan;

const DEFAULT_METHODS: &str = "GET,HEAD,POST,PUT,PATCH,DELETE,OPTIONS";

const DEFAULT_ORIGIN_PATTERNS: &str = r"~^https://([a-zA-Z0-9-]+\.)*puppetflow\.com$~,~^https?://localhost(:[0-9]+)?$~,~^https?://127\.0\.0\.1(:[0-9]+)?$~,~^https?://\[::1\](:[0-9]+)?$~";

const DEFAULT_HEADERS: &str = "Accept,Authorization,Content-Type,Origin,X-CSRF-TOKEN,X-Requested-With";

#[config::section]
fn cors(env: &Env) -> Cors {
    Cors {
        paths: vec!["api/*".to_owned()],
        methods: allowed(&list(env, "CORS_ALLOWED_METHODS", DEFAULT_METHODS)),
        origins: allowed(&list(env, "CORS_ALLOWED_ORIGINS", "")),
        origin_patterns: list(env, "CORS_ALLOWED_ORIGINS_PATTERNS", DEFAULT_ORIGIN_PATTERNS)
            .iter()
            .map(|pattern| origin_pattern(pattern))
            .collect(),
        headers: allowed(&list(env, "CORS_ALLOWED_HEADERS", DEFAULT_HEADERS)),
        exposed_headers: Vec::new(),
        max_age: Some(0.seconds().into()),
        credentials: false,
    }
}

fn list(env: &Env, key: &str, default: &str) -> Vec<String> {
    env.get::<String>(key)
        .unwrap_or_else(|| default.to_owned())
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A `*` among the values allows any value, as in PHP's CORS middleware.
fn allowed<T>(values: &[String]) -> Allowed<T>
where
    for<'a> &'a str: TryInto<T>,
    for<'a> <&'a str as TryInto<T>>::Error: std::fmt::Debug,
{
    if values.iter().any(|value| value == "*") {
        Allowed::Any
    } else {
        Allowed::only(values.iter().map(String::as_str))
    }
}

/// Converts a delimited PCRE pattern such as `~^https://example\.com$~i` to the regex syntax.
fn origin_pattern(pattern: &str) -> OriginPattern {
    let Some(delimiter) = pattern.chars().next().filter(|c| !c.is_alphanumeric() && *c != '\\') else {
        return OriginPattern::new(pattern);
    };
    let closing = match delimiter {
        '(' => ')',
        '{' => '}',
        '[' => ']',
        '<' => '>',
        other => other,
    };
    let rest = &pattern[delimiter.len_utf8()..];
    let Some(end) = rest.rfind(closing) else {
        return OriginPattern::new(pattern);
    };
    let flags: String = rest[end + closing.len_utf8()..]
        .chars()
        .filter(|flag| matches!(flag, 'i' | 'm' | 's' | 'x'))
        .collect();
    let body = &rest[..end];

    if flags.is_empty() {
        OriginPattern::new(body)
    } else {
        OriginPattern::new(&format!("(?{flags}){body}"))
    }
}
