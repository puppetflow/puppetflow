use std::sync::LazyLock;

use indexmap::IndexMap;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use regex::Regex;
use regex::bytes::Regex as BytesRegex;
use serde_json::{Value, json};

use crate::dto::library::{LibraryNodalGraph, LibrarySnippetItem};
use crate::models::{Snippet, User};
use crate::proprietary::policies::SnippetPolicy;

/// Snippet IDs keyed by the `$$convention` that calls them.
pub type Rewrites = IndexMap<String, String>;

static CALL: LazyLock<BytesRegex> = LazyLock::new(|| {
    let gap = r"(?:\s+|/\*.*?\*/|//[^\r\n]*(?:\r\n?|\n|$))*";
    BytesRegex::new(&format!(
        r"(?s-u)^\$\$([a-zA-Z_$][a-zA-Z0-9_$]*)({gap}(?:\?\.{gap})?\()"
    ))
    .expect("valid regex")
});

static NAME_REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\$\$([a-zA-Z_$][a-zA-Z0-9_$]*)$").expect("valid regex"));

static NON_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-zA-Z0-9_]").expect("valid regex"));

const CONTROL_KEYWORDS: [&str; 6] = ["catch", "for", "if", "switch", "while", "with"];

const REGEX_PREFIX_KEYWORDS: [&str; 19] = [
    "await",
    "break",
    "case",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "extends",
    "in",
    "instanceof",
    "new",
    "of",
    "return",
    "throw",
    "typeof",
    "void",
    "yield",
];

/// Maps the conventions of the installed library snippets the actor may use to their IDs.
/// `namespaces` and `conventions` narrow the snippets considered.
pub async fn map_for_workspace(
    workspace_id: &str,
    actor: &User,
    namespaces: Option<&[String]>,
    conventions: Option<&[String]>,
) -> laravel::Result<Rewrites> {
    let mut map = Rewrites::new();
    if conventions.is_some_and(<[String]>::is_empty) || namespaces.is_some_and(<[String]>::is_empty) {
        return Ok(map);
    }

    let mut query = Snippet::query()
        .filter(Snippet::workspace_id.eq(workspace_id))
        .filter(Snippet::stale.eq(false))
        .filter(Snippet::is_active.eq(true))
        .filter(!Snippet::library_reference.is_null());
    query = match namespaces {
        Some(namespaces) => query.filter(Snippet::library_namespace.is_in(namespaces)),
        None => query.filter(!Snippet::library_namespace.is_null()),
    };

    for snippet in query.get().await? {
        if !actor.can(SnippetPolicy::r#use, &snippet).await? {
            continue;
        }
        let convention = convention(
            snippet.library_namespace.as_deref().unwrap_or_default(),
            snippet.library_reference.as_deref().unwrap_or_default(),
        );
        if conventions.is_some_and(|conventions| !conventions.contains(&convention)) {
            continue;
        }
        if map.get(&convention).is_some_and(|id| *id != snippet.id) {
            return Err(invalid(format!(
                "Multiple snippets resolve to the library reference \"{convention}\"."
            )));
        }
        map.insert(convention, snippet.id);
    }

    Ok(map)
}

/// Points the `$$convention(...)` calls of `code` at the snippet IDs in `rewrites`.
pub fn code(code: &str, rewrites: &Rewrites) -> String {
    scan_executable_calls(code, rewrites).0
}

pub fn graph(graph: Option<&Value>, rewrites: &Rewrites) -> Option<Value> {
    let graph = graph?;
    if rewrites.is_empty() {
        return Some(graph.clone());
    }

    match rewrite_graph_value(graph, rewrites) {
        rewritten @ (Value::Array(_) | Value::Object(_)) => Some(rewritten),
        _ => Some(graph.clone()),
    }
}

/// Fails when the code or graph still calls one of the blueprint's snippets by its convention.
pub fn assert_known_references_resolved(
    code: &str,
    graph: Option<&Value>,
    available_snippets: &[LibrarySnippetItem],
) -> laravel::Result<()> {
    let references = references(Some(code), graph);
    for snippet in available_snippets {
        let namespace = non_empty(&snippet.item.namespace).unwrap_or("library");
        if references.contains(&convention(namespace, &snippet.item.reference)) {
            return Err(invalid(format!(
                "Install the required snippet \"{}\" before updating this resource.",
                snippet.item.label
            )));
        }
    }

    Ok(())
}

/// The snippet conventions that the code and graph call, in order of first appearance.
pub fn references(code: Option<&str>, graph: Option<&Value>) -> Vec<String> {
    let mut references = executable_calls(code.unwrap_or_default());
    if let Some(graph) = graph {
        collect_graph_references(graph, &mut references);
    }

    let mut unique: Vec<String> = Vec::with_capacity(references.len());
    for reference in references {
        if !unique.contains(&reference) {
            unique.push(reference);
        }
    }

    unique
}

/// The name a library snippet is called by in code, such as `$$stripe_create_invoice`.
pub fn convention(namespace: &str, reference: &str) -> String {
    let base = NON_WORD
        .replace_all(&format!("{namespace}_{reference}"), "_")
        .into_owned();
    let base = if base.is_empty() {
        "library_snippet".to_owned()
    } else {
        base
    };

    if base.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_') {
        base
    } else {
        format!("_{base}")
    }
}

/// A catalog graph as the JSON value stored on flows and snippets.
pub fn graph_value(graph: &LibraryNodalGraph) -> Value {
    json!({ "nodes": graph.nodes, "edges": graph.edges })
}

pub fn item_graph(graph: Option<&LibraryNodalGraph>) -> Option<Value> {
    graph.map(graph_value)
}

fn rewrite_graph_value(value: &Value, rewrites: &Rewrites) -> Value {
    match value {
        Value::String(text) => {
            for (convention, id) in rewrites {
                if text.strip_prefix("$$") == Some(convention.as_str()) {
                    return Value::String(format!("$${id}"));
                }
            }

            Value::String(code(text, rewrites))
        }
        Value::Array(items) => Value::Array(items.iter().map(|item| rewrite_graph_value(item, rewrites)).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), rewrite_graph_value(item, rewrites)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn collect_graph_references(graph: &Value, references: &mut Vec<String>) {
    let entries: Vec<(Option<&str>, &Value)> = match graph {
        Value::Object(map) => map.iter().map(|(key, value)| (Some(key.as_str()), value)).collect(),
        Value::Array(items) => items.iter().map(|value| (None, value)).collect(),
        _ => return,
    };

    for (key, value) in entries {
        match value {
            Value::String(text) => {
                if key == Some("name")
                    && let Some(captures) = NAME_REFERENCE.captures(text)
                {
                    references.push(captures[1].to_owned());
                }
                references.extend(executable_calls(text));
            }
            Value::Array(_) | Value::Object(_) => collect_graph_references(value, references),
            _ => {}
        }
    }
}

fn executable_calls(code: &str) -> Vec<String> {
    scan_executable_calls(code, &Rewrites::new()).1
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Code,
    LineComment,
    BlockComment,
    Single,
    Double,
    Regex,
    Template,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Paren {
    Control,
    Expression,
}

/// Walks JavaScript source, skipping strings, comments and regex literals, to find and rewrite
/// the `$$convention(...)` calls in executable code.
fn scan_executable_calls(code: &str, rewrites: &Rewrites) -> (String, Vec<String>) {
    let bytes = code.as_bytes();
    let length = bytes.len();
    let mut references = Vec::new();
    let mut output: Vec<u8> = Vec::with_capacity(length);
    let mut state = State::Code;
    let mut can_start_regex = true;
    let mut regex_in_character_class = false;
    let mut paren_contexts: Vec<Paren> = Vec::new();
    let mut pending_control_paren = false;
    let mut template_expression_depths: Vec<usize> = Vec::new();

    let mut index = 0;
    while index < length {
        let char = bytes[index];
        let next = bytes.get(index + 1).copied();

        match state {
            State::LineComment => {
                output.push(char);
                if char == b'\n' {
                    state = State::Code;
                }
                index += 1;
                continue;
            }
            State::BlockComment => {
                output.push(char);
                if char == b'*' && next == Some(b'/') {
                    output.push(b'/');
                    state = State::Code;
                    index += 1;
                }
                index += 1;
                continue;
            }
            State::Single | State::Double => {
                output.push(char);
                if char == b'\\' {
                    if let Some(next) = next {
                        output.push(next);
                        index += 1;
                    }
                } else if (state == State::Single && char == b'\'') || (state == State::Double && char == b'"') {
                    state = State::Code;
                    can_start_regex = false;
                }
                index += 1;
                continue;
            }
            State::Regex => {
                output.push(char);
                if char == b'\\' {
                    if let Some(next) = next {
                        output.push(next);
                        index += 1;
                    }
                } else if char == b'[' {
                    regex_in_character_class = true;
                } else if char == b']' {
                    regex_in_character_class = false;
                } else if char == b'/' && !regex_in_character_class {
                    state = State::Code;
                    can_start_regex = false;
                }
                index += 1;
                continue;
            }
            State::Template => {
                output.push(char);
                if char == b'\\' {
                    if let Some(next) = next {
                        output.push(next);
                        index += 1;
                    }
                } else if char == b'`' {
                    state = State::Code;
                    can_start_regex = false;
                } else if char == b'$' && next == Some(b'{') {
                    output.push(b'{');
                    template_expression_depths.push(1);
                    state = State::Code;
                    can_start_regex = true;
                    index += 1;
                }
                index += 1;
                continue;
            }
            State::Code => {}
        }

        if char == b'/' && next == Some(b'/') {
            output.extend_from_slice(b"//");
            state = State::LineComment;
            index += 2;
            continue;
        }
        if char == b'/' && next == Some(b'*') {
            output.extend_from_slice(b"/*");
            state = State::BlockComment;
            index += 2;
            continue;
        }
        if char == b'/' && can_start_regex {
            output.push(char);
            state = State::Regex;
            regex_in_character_class = false;
            pending_control_paren = false;
            index += 1;
            continue;
        }
        if matches!(char, b'\'' | b'"' | b'`') {
            output.push(char);
            state = match char {
                b'\'' => State::Single,
                b'"' => State::Double,
                _ => State::Template,
            };
            pending_control_paren = false;
            index += 1;
            continue;
        }
        if char == b'{'
            && let Some(depth) = template_expression_depths.last_mut()
        {
            *depth += 1;
            output.push(char);
            pending_control_paren = false;
            can_start_regex = true;
            index += 1;
            continue;
        }
        if char == b'}'
            && let Some(depth) = template_expression_depths.last_mut()
        {
            *depth -= 1;
            output.push(char);
            if *depth == 0 {
                template_expression_depths.pop();
                state = State::Template;
            } else {
                can_start_regex = false;
            }
            index += 1;
            continue;
        }

        let remaining = &bytes[index..];
        if char == b'$'
            && next == Some(b'$')
            && let Some(captures) = CALL.captures(remaining)
        {
            let name = String::from_utf8_lossy(&captures[1]).into_owned();
            output.extend_from_slice(b"$$");
            output.extend_from_slice(rewrites.get(&name).unwrap_or(&name).as_bytes());
            output.extend_from_slice(&captures[2]);
            index += captures[0].len();
            references.push(name);
            paren_contexts.push(Paren::Expression);
            pending_control_paren = false;
            can_start_regex = true;
            continue;
        }
        if is_identifier_start(char) {
            let token_length = remaining
                .iter()
                .skip(1)
                .take_while(|byte| is_identifier_start(**byte) || byte.is_ascii_digit())
                .count()
                + 1;
            let token = &remaining[..token_length];
            output.extend_from_slice(token);
            index += token_length;
            pending_control_paren = CONTROL_KEYWORDS.iter().any(|keyword| keyword.as_bytes() == token);
            can_start_regex = REGEX_PREFIX_KEYWORDS.iter().any(|keyword| keyword.as_bytes() == token);
            continue;
        }
        if (char == b'+' && next == Some(b'+')) || (char == b'-' && next == Some(b'-')) {
            output.push(char);
            output.push(char);
            index += 2;
            can_start_regex = false;
            continue;
        }
        if char == b'(' {
            output.push(char);
            paren_contexts.push(if pending_control_paren {
                Paren::Control
            } else {
                Paren::Expression
            });
            pending_control_paren = false;
            can_start_regex = true;
            index += 1;
            continue;
        }
        if char == b')' {
            output.push(char);
            can_start_regex = paren_contexts.pop() == Some(Paren::Control);
            pending_control_paren = false;
            index += 1;
            continue;
        }

        output.push(char);
        if !matches!(char, b' ' | b'\t' | b'\n' | b'\x0B' | b'\x0C' | b'\r') {
            pending_control_paren = false;
            can_start_regex = !(char.is_ascii_digit() || matches!(char, b')' | b']' | b'.'));
        }
        index += 1;
    }

    let output =
        String::from_utf8(output).unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned());

    (output, references)
}

fn is_identifier_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$'
}

fn non_empty(value: &str) -> Option<&str> {
    (!value.is_empty() && value != "0").then_some(value)
}

fn invalid(message: String) -> laravel::Error {
    InvalidInput::new().with("library", message).into()
}
