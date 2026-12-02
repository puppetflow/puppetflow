mod write;

use fancy_regex::Regex;
use serde_json::Value;

pub use crate::services::library::snippet_arguments as arguments;
pub use crate::services::library::snippet_versions as versions;
pub use write::{Operation, Written, write};

use crate::models::{Flow, FlowVersion, Snippet, SnippetVersion};

/// Library snippets keep their source's content until they are duplicated.
pub fn is_library_locked(snippet: &Snippet) -> bool {
    snippet
        .library_reference
        .as_deref()
        .is_some_and(|reference| !reference.is_empty())
}

/// Whether the draft differs from the published version. A snippet without one has none.
pub fn has_unpublished_changes(snippet: &Snippet, published: Option<&SnippetVersion>) -> bool {
    let Some(published) = published else {
        return false;
    };

    snippet.args.as_deref().unwrap_or_default() != published.args.as_deref().unwrap_or_default()
        || snippet.code != published.code.as_deref().unwrap_or_default()
        || (snippet.snippet_type == "nodal" && snippet.nodal_graph != published.nodal_graph)
}

/// The patterns that find calls of the snippet in code and in encoded graphs.
pub fn reference_patterns(id: &str) -> laravel::Result<Vec<Regex>> {
    let call = format!("$${id}");
    let reference = fancy_regex::escape(&call);

    Ok(vec![
        Regex::new(&format!(r"{reference}\s*\("))?,
        Regex::new(&format!("\"{reference}\""))?,
    ])
}

pub fn contains_reference(code: Option<&str>, graph: Option<&Value>, patterns: &[Regex]) -> laravel::Result<bool> {
    let encoded = match graph {
        Some(graph @ (Value::Object(_) | Value::Array(_))) => serde_json::to_string(graph)?,
        _ => String::new(),
    };

    Ok(patterns.iter().any(|pattern| {
        pattern.is_match(code.unwrap_or_default()).unwrap_or(false) || pattern.is_match(&encoded).unwrap_or(false)
    }))
}

/// How many flows and other snippets of the workspace call the snippet in their draft or their
/// published version, ignoring the snippets in `excluded_ids`.
pub async fn usage_count(snippet: &Snippet, excluded_ids: &[String]) -> laravel::Result<usize> {
    let patterns = reference_patterns(&snippet.id)?;
    let mut count = 0;

    let flows = Flow::query()
        .filter(Flow::workspace_id.eq(&snippet.workspace_id))
        .filter(Flow::code.is_not_null() | Flow::nodal_graph.is_not_null())
        .with(Flow::published_version)
        .get()
        .await?;
    for flow in &flows {
        let published: Option<&FlowVersion> = flow.published_version.try_loaded().and_then(Option::as_ref);
        if contains_reference(flow.code.as_deref(), flow.nodal_graph.as_ref(), &patterns)?
            || match published {
                Some(version) => contains_reference(version.code.as_deref(), version.nodal_graph.as_ref(), &patterns)?,
                None => false,
            }
        {
            count += 1;
        }
    }

    let others = Snippet::query()
        .filter(Snippet::workspace_id.eq(&snippet.workspace_id))
        .filter(Snippet::id.ne(&snippet.id))
        .filter(Snippet::id.is_not_in(excluded_ids))
        .filter(Snippet::stale.eq(false))
        .with(Snippet::published_version)
        .get()
        .await?;
    for other in &others {
        let published = other.published_version.try_loaded().and_then(Option::as_ref);
        if contains_reference(Some(&other.code), other.nodal_graph.as_ref(), &patterns)?
            || match published {
                Some(version) => contains_reference(version.code.as_deref(), version.nodal_graph.as_ref(), &patterns)?,
                None => false,
            }
        {
            count += 1;
        }
    }

    Ok(count)
}
