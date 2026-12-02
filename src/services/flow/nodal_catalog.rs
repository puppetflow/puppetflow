use std::sync::OnceLock;

use serde_json::Value;

const CATALOG_PATH: &str = "bootstrap/nodal-compiler/catalog.json";

struct Catalog {
    flow: Vec<Value>,
    code: Vec<Value>,
}

/// The node definitions of the generated nodal catalog, for flows (`flow`) or for code mode (`code`).
pub fn entries(context: &str) -> laravel::Result<&'static [Value]> {
    let catalog = catalog()?;

    Ok(if context == "code" {
        &catalog.code
    } else {
        &catalog.flow
    })
}

pub fn names() -> laravel::Result<Vec<String>> {
    Ok(entries("flow")?
        .iter()
        .map(|entry| entry.get("name").and_then(Value::as_str).unwrap_or_default().to_owned())
        .collect())
}

fn catalog() -> laravel::Result<&'static Catalog> {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();

    if let Some(catalog) = CATALOG.get() {
        return Ok(catalog);
    }

    let path = laravel::config().app.base_path.join(CATALOG_PATH);
    if !path.exists() {
        return Err(laravel::Error::msg(
            "The generated nodal catalog is missing. Run npm run build:nodal-compiler.",
        ));
    }

    let decoded: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    let list = |key: &str| -> Option<Vec<Value>> {
        match decoded.get(key)? {
            Value::Array(items) => Some(items.clone()),
            Value::Object(items) => Some(items.values().cloned().collect()),
            _ => None,
        }
    };
    let (Some(flow), Some(code)) = (list("flow"), list("code")) else {
        return Err(laravel::Error::msg(
            "The generated nodal catalog has an invalid structure.",
        ));
    };

    Ok(CATALOG.get_or_init(|| Catalog { flow, code }))
}
