use std::sync::LazyLock;

use indexmap::{IndexMap, IndexSet};
use laravel::auth::Authorizable;
use laravel::validation::InvalidInput;
use regex::Regex;
use serde_json::{Map, Value};

use crate::enums::DataTableColumnType;
use crate::models::{DataTable, User};
use crate::proprietary::policies::DataTablePolicy;
use crate::services::data_table::schema::{self, NewDataTable};

static REFERENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\$\{dataTables\.([^}]+)\}$").expect("valid regex"));
static LITERAL_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"\b{}_[A-Za-z0-9]{{12}}\b", DataTable::ID_PREFIX)).expect("valid regex"));

/// Who owns the Data Tables an import creates.
pub struct Owner<'a> {
    pub workspace_id: &'a str,
    pub owner_id: &'a str,
    pub visibility: &'a str,
    pub team_id: Option<&'a str>,
}

pub struct ImportedContent {
    pub default_inputs: Option<Map<String, Value>>,
    pub code: String,
    pub nodal_graph: Option<Value>,
}

/// Recreates the Data Tables the imported inputs reference and points the inputs at the new tables.
pub async fn import(
    schemas: &[Value],
    default_inputs: Option<&Map<String, Value>>,
    owner: &Owner<'_>,
) -> laravel::Result<Option<Map<String, Value>>> {
    let Some(default_inputs) = default_inputs else {
        return Ok(None);
    };

    let new_ids = create_tables(&by_source_id(schemas), input_source_ids(Some(default_inputs)), owner).await?;

    Ok(Some(rewrite_inputs(default_inputs, &new_ids)))
}

/// Like [`import`], and also recreates Data Tables whose ids are written directly in the code or
/// the nodal graph. Tables the flow only looks up by name are created when no visible table
/// already has that name.
pub async fn import_with_content(
    schemas: &[Value],
    default_inputs: Option<&Map<String, Value>>,
    code: &str,
    graph: Option<&Value>,
    actor: &User,
    owner: &Owner<'_>,
) -> laravel::Result<ImportedContent> {
    let schemas = by_source_id(schemas);
    let mut referenced = input_source_ids(default_inputs);
    let graph_json = graph.map(Value::to_string).unwrap_or_default();
    for source_id in literal_ids(code).into_iter().chain(literal_ids(&graph_json)) {
        if schemas.contains_key(&source_id) {
            referenced.insert(source_id);
        }
    }

    let mut source_ids = referenced.clone();
    for (source_id, schema) in &schemas {
        if referenced.contains(source_id) {
            continue;
        }
        let name = schema.get("name").and_then(Value::as_str).unwrap_or_default();
        if !has_visible_table_named(owner.workspace_id, actor, name).await? {
            source_ids.insert(source_id.clone());
        }
    }
    let new_ids = create_tables(&schemas, source_ids, owner).await?;

    Ok(ImportedContent {
        default_inputs: default_inputs.map(|inputs| rewrite_inputs(inputs, &new_ids)),
        code: replace_all(code, &new_ids),
        nodal_graph: graph.map(|graph| rewrite_graph(graph, &new_ids)),
    })
}

fn by_source_id(schemas: &[Value]) -> IndexMap<String, &Map<String, Value>> {
    schemas
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|schema| Some((text(schema.get("source_id")?), schema)))
        .collect()
}

async fn create_tables(
    schemas: &IndexMap<String, &Map<String, Value>>,
    source_ids: IndexSet<String>,
    owner: &Owner<'_>,
) -> laravel::Result<IndexMap<String, String>> {
    let mut new_ids = IndexMap::new();
    for source_id in source_ids {
        let Some(definition) = schemas.get(&source_id) else {
            return Err(InvalidInput::new()
                .with(
                    "data_table_schemas",
                    format!("The referenced Data Table {source_id} is missing from the import."),
                )
                .into());
        };

        let table = schema::create_data_table(NewDataTable {
            workspace_id: owner.workspace_id.to_owned(),
            user_id: owner.owner_id.to_owned(),
            team_id: owner.team_id.map(str::to_owned),
            name: definition.get("name").map(text).unwrap_or_default(),
            description: definition.get("description").and_then(Value::as_str).map(str::to_owned),
            group: definition.get("group").and_then(Value::as_str).map(str::to_owned),
            visibility: owner.visibility.to_owned(),
        })
        .await?;
        let columns = definition
            .get("columns")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for (position, column) in columns.iter().enumerate() {
            let name = column.get("name").map(text).unwrap_or_default();
            let kind: DataTableColumnType = column
                .get("type")
                .map(text)
                .unwrap_or_default()
                .parse()
                .map_err(|error: crate::enums::UnknownCase| laravel::Error::msg(error.to_string()))?;
            schema::add_column(&table, &name, kind, Some(position as i64)).await?;
        }
        new_ids.insert(source_id, table.id);
    }

    Ok(new_ids)
}

fn input_source_ids(default_inputs: Option<&Map<String, Value>>) -> IndexSet<String> {
    default_inputs
        .into_iter()
        .flat_map(Map::values)
        .filter_map(reference_id)
        .collect()
}

fn rewrite_inputs(default_inputs: &Map<String, Value>, new_ids: &IndexMap<String, String>) -> Map<String, Value> {
    default_inputs
        .iter()
        .map(|(key, value)| {
            let rewritten = reference_id(value)
                .and_then(|source_id| new_ids.get(&source_id))
                .map(|new_id| Value::String(format!("${{dataTables.{new_id}}}")))
                .unwrap_or_else(|| value.clone());
            (key.clone(), rewritten)
        })
        .collect()
}

fn rewrite_graph(graph: &Value, new_ids: &IndexMap<String, String>) -> Value {
    if new_ids.is_empty() {
        return graph.clone();
    }

    match graph {
        Value::String(value) => Value::String(replace_all(value, new_ids)),
        Value::Array(items) => Value::Array(items.iter().map(|item| rewrite_graph(item, new_ids)).collect()),
        Value::Object(items) => Value::Object(
            items
                .iter()
                .map(|(key, item)| (key.clone(), rewrite_graph(item, new_ids)))
                .collect(),
        ),
        _ => graph.clone(),
    }
}

/// Every source id has the same length, so replacing them one by one can't overlap.
fn replace_all(content: &str, new_ids: &IndexMap<String, String>) -> String {
    new_ids.iter().fold(content.to_owned(), |content, (source_id, new_id)| {
        content.replace(source_id, new_id)
    })
}

async fn has_visible_table_named(workspace_id: &str, actor: &User, name: &str) -> laravel::Result<bool> {
    let tables = DataTable::query()
        .filter(DataTable::workspace_id.eq(workspace_id))
        .filter(DataTable::name.eq(name))
        .get()
        .await?;
    for table in &tables {
        if actor.can(DataTablePolicy::view, table).await? {
            return Ok(true);
        }
    }

    Ok(false)
}

fn literal_ids(content: &str) -> IndexSet<String> {
    LITERAL_ID
        .find_iter(content)
        .map(|found| found.as_str().to_owned())
        .collect()
}

fn reference_id(value: &Value) -> Option<String> {
    Some(REFERENCE.captures(value.as_str()?)?.get(1)?.as_str().to_owned())
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}
