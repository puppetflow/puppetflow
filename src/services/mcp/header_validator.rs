const RESERVED_NAMES: [&str; 6] = [
    "accept",
    "content-length",
    "content-type",
    "host",
    "mcp-protocol-version",
    "mcp-session-id",
];

/// Whether a custom header for an MCP server is a valid HTTP token that doesn't override the protocol's headers.
pub fn valid_name(name: &serde_json::Value) -> bool {
    let Some(name) = name.as_str() else {
        return false;
    };
    let normalized = normalized_name(name);

    !normalized.is_empty()
        && normalized
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
        && !RESERVED_NAMES.contains(&normalized.as_str())
}

pub fn normalized_name(name: &str) -> String {
    name.trim().to_lowercase()
}
