use indexmap::IndexMap;
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};
use serde_json::{Map, Value, json};

use crate::enums::DataTableColumnType;
use crate::support::assoc::{self, Assoc};
use crate::support::coerce;

/// The input types a blueprint flow may declare.
pub const BLUEPRINT_INPUT_TYPES: [&str; 11] = [
    "string",
    "number",
    "boolean",
    "array",
    "object",
    "null",
    "channel",
    "mailbox-watcher",
    "ai-model",
    "datatable",
    "media",
];

#[derive(Clone, Debug, PartialEq)]
pub struct LibraryCatalog {
    pub items: Vec<LibraryBlueprint>,
    pub categories: Vec<String>,
    pub category_counts: IndexMap<String, i64>,
    pub total_count: i64,
    pub cached_at: Option<String>,
}

impl Serialize for LibraryCatalog {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct CategoryCounts<'a>(&'a IndexMap<String, i64>);

        impl Serialize for CategoryCounts<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                assoc::serialize(self.0, serializer)
            }
        }

        let mut map = serializer.serialize_map(Some(5))?;
        map.serialize_entry("items", &self.items)?;
        map.serialize_entry("categories", &self.categories)?;
        map.serialize_entry("category_counts", &CategoryCounts(&self.category_counts))?;
        map.serialize_entry("total_count", &self.total_count)?;
        map.serialize_entry("cached_at", &self.cached_at)?;
        map.end()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LibraryManifest {
    pub version: Option<i64>,
    pub external_version: Option<String>,
    pub cached_at: Option<String>,
    pub repo: Option<String>,
    pub branch: Option<String>,
    pub source_kind: Option<String>,
    pub private_library_id: Option<i64>,
    pub items: Vec<LibraryBlueprint>,
}

impl LibraryManifest {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_array(values: &Value) -> Self {
        Self {
            version: coerce::get_int(values, "version"),
            external_version: optional_string(values, "external_version"),
            cached_at: optional_string(values, "cached_at"),
            repo: optional_string(values, "repo"),
            branch: optional_string(values, "branch"),
            source_kind: optional_string(values, "source_kind"),
            private_library_id: coerce::get_int(values, "private_library_id"),
            items: arrays(values, "items").map(LibraryBlueprint::from_array).collect(),
        }
    }

    pub fn with_items(self, items: Vec<LibraryBlueprint>) -> Self {
        Self { items, ..self }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LibraryBlueprint {
    pub key: String,
    pub namespace: String,
    pub reference: String,
    pub title: String,
    pub label: String,
    pub description: Option<String>,
    pub category: Option<String>,
    pub color: String,
    pub icon_url: Option<String>,
    pub source_path: String,
    pub source_sha: Option<String>,
    pub source_url: String,
    pub source_kind: String,
    pub private_library_id: Option<i64>,
    pub private_library_label: Option<String>,
    pub metadata: LibraryMetadata,
    pub flows: Vec<LibraryFlowItem>,
    pub snippets: Vec<LibrarySnippetItem>,
    pub stats: LibraryStats,
}

impl LibraryBlueprint {
    pub fn from_array(values: &Value) -> Self {
        let mut metadata = coerce::get(values, "metadata")
            .filter(|metadata| coerce::is_array(metadata))
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()));
        if coerce::array_get(&metadata, "author").is_none()
            && let Some(author_name) = coerce::get_str(values, "author_name")
        {
            metadata = with_entry(
                metadata,
                "author",
                json!({
                    "name": author_name,
                    "homepage": coerce::get_str(values, "author_url"),
                }),
            );
        }

        let namespace = string(values, "namespace", "");
        let title = string(values, "title", &string(values, "label", &namespace));

        Self {
            key: string(values, "key", &format!("blueprint:{namespace}")),
            reference: string(values, "reference", &namespace),
            label: string(values, "label", &title),
            title,
            namespace,
            description: optional_string(values, "description"),
            category: optional_string(values, "category"),
            color: string(values, "color", "green"),
            icon_url: optional_string(values, "icon_url"),
            source_path: string(values, "source_path", ""),
            source_sha: optional_string(values, "source_sha"),
            source_url: string(values, "source_url", ""),
            source_kind: string(values, "source_kind", "public"),
            private_library_id: coerce::get_int(values, "private_library_id"),
            private_library_label: optional_string(values, "private_library_label"),
            metadata: LibraryMetadata::from_array(metadata),
            flows: arrays(values, "flows").map(LibraryFlowItem::from_array).collect(),
            snippets: arrays(values, "snippets").map(LibrarySnippetItem::from_array).collect(),
            stats: LibraryStats::from_value(coerce::array_get(values, "stats").unwrap_or(&Value::Null)),
        }
    }

    pub fn with_stats(self, stats: LibraryStats) -> Self {
        Self { stats, ..self }
    }

    pub fn with_children(
        self,
        flows: Vec<LibraryFlowItem>,
        snippets: Vec<LibrarySnippetItem>,
        source_sha: Option<String>,
    ) -> Self {
        Self {
            source_sha: source_sha.or(self.source_sha),
            flows,
            snippets,
            ..self
        }
    }
}

impl Serialize for LibraryBlueprint {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let author = self.metadata.author.as_ref();

        let mut map = serializer.serialize_map(Some(23))?;
        map.serialize_entry("key", &self.key)?;
        map.serialize_entry("type", "blueprint")?;
        map.serialize_entry("namespace", &self.namespace)?;
        map.serialize_entry("reference", &self.reference)?;
        map.serialize_entry("title", &self.title)?;
        map.serialize_entry("label", &self.label)?;
        map.serialize_entry("description", &self.description)?;
        map.serialize_entry("category", &self.category)?;
        map.serialize_entry("color", &self.color)?;
        map.serialize_entry("author_name", &author.and_then(|author| author.name.as_ref()))?;
        map.serialize_entry("author_url", &author.and_then(|author| author.homepage.as_ref()))?;
        map.serialize_entry("icon_url", &self.icon_url)?;
        map.serialize_entry("source_path", &self.source_path)?;
        map.serialize_entry("source_sha", &self.source_sha)?;
        map.serialize_entry("source_url", &self.source_url)?;
        map.serialize_entry("source_kind", &self.source_kind)?;
        map.serialize_entry("private_library_id", &self.private_library_id)?;
        map.serialize_entry("private_library_label", &self.private_library_label)?;
        map.serialize_entry("metadata", &self.metadata)?;
        map.serialize_entry("flows", &self.flows)?;
        map.serialize_entry("snippets", &self.snippets)?;
        map.serialize_entry("stats", &self.stats)?;
        map.end()
    }
}

/// A blueprint's raw metadata, with typed readers for the well-known keys.
#[derive(Clone, Debug, PartialEq)]
pub struct LibraryMetadata {
    pub values: Value,
    pub namespace: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub category: Option<String>,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub author: Option<LibraryAuthor>,
}

impl LibraryMetadata {
    pub fn from_array(values: Value) -> Self {
        Self {
            namespace: optional_string(&values, "namespace"),
            title: optional_string(&values, "title"),
            description: optional_string(&values, "description"),
            category: optional_string(&values, "category"),
            color: optional_string(&values, "color"),
            icon: optional_string(&values, "icon"),
            author: coerce::get(&values, "author").and_then(LibraryAuthor::from_value),
            values,
        }
    }

    pub fn to_array(&self) -> &Value {
        &self.values
    }
}

impl Serialize for LibraryMetadata {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Assoc(&self.values).serialize(serializer)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LibraryAuthor {
    pub name: Option<String>,
    pub homepage: Option<String>,
}

impl LibraryAuthor {
    pub fn from_value(value: &Value) -> Option<Self> {
        if let Value::String(name) = value {
            return Some(Self {
                name: Some(name.clone()),
                homepage: None,
            });
        }
        if !coerce::is_array(value) {
            return None;
        }

        Some(Self {
            name: optional_string(value, "name"),
            homepage: optional_string(value, "homepage"),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LibraryStats {
    pub id: Option<i64>,
    pub downloads_count: i64,
    pub upvotes_count: i64,
}

impl LibraryStats {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_value(value: &Value) -> Self {
        if !coerce::is_array(value) {
            return Self::empty();
        }

        Self {
            id: coerce::get_int(value, "id"),
            downloads_count: coerce::get_int(value, "downloads_count").unwrap_or(0),
            upvotes_count: coerce::get_int(value, "upvotes_count").unwrap_or(0),
        }
    }
}

/// The fields shared by a blueprint's flows and snippets.
#[derive(Clone, Debug, PartialEq)]
pub struct LibraryChildItem {
    pub key: String,
    pub namespace: String,
    pub reference: String,
    pub label: String,
    pub description: Option<String>,
    pub category: Option<String>,
    pub source_path: String,
    pub source_sha: String,
    pub source_url: String,
    pub cache_path: String,
    pub source_kind: String,
    pub private_library_id: Option<i64>,
    pub code: Option<String>,
}

impl LibraryChildItem {
    fn from_array(values: &Value) -> Self {
        Self {
            key: string(values, "key", ""),
            namespace: string(values, "namespace", ""),
            reference: string(values, "reference", ""),
            label: string(values, "label", &string(values, "reference", "")),
            description: optional_string(values, "description"),
            category: optional_string(values, "category"),
            source_path: string(values, "source_path", ""),
            source_sha: string(values, "source_sha", ""),
            source_url: string(values, "source_url", ""),
            cache_path: string(values, "cache_path", ""),
            source_kind: string(values, "source_kind", "public"),
            private_library_id: coerce::get_int(values, "private_library_id"),
            code: optional_string(values, "code"),
        }
    }

    fn serialize_entries<M: SerializeMap>(&self, kind: &str, map: &mut M) -> Result<(), M::Error> {
        map.serialize_entry("key", &self.key)?;
        map.serialize_entry("type", kind)?;
        map.serialize_entry("namespace", &self.namespace)?;
        map.serialize_entry("reference", &self.reference)?;
        map.serialize_entry("label", &self.label)?;
        map.serialize_entry("description", &self.description)?;
        map.serialize_entry("category", &self.category)?;
        map.serialize_entry("source_path", &self.source_path)?;
        map.serialize_entry("source_sha", &self.source_sha)?;
        map.serialize_entry("source_url", &self.source_url)?;
        map.serialize_entry("cache_path", &self.cache_path)?;
        map.serialize_entry("source_kind", &self.source_kind)?;
        map.serialize_entry("private_library_id", &self.private_library_id)?;
        map.serialize_entry("code", &self.code)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LibraryFlowItem {
    pub item: LibraryChildItem,
    pub flow_type: String,
    pub nodal_graph: Option<LibraryNodalGraph>,
    pub default_inputs: Value,
    pub input_definitions: Vec<LibraryInputDefinition>,
    pub data_tables: Vec<LibraryDataTable>,
}

impl LibraryFlowItem {
    pub const TYPE: &str = "flow";

    pub fn from_array(values: &Value) -> Self {
        Self {
            item: LibraryChildItem::from_array(values),
            flow_type: string(values, "flow_type", "code"),
            nodal_graph: coerce::array_get(values, "nodal_graph").and_then(LibraryNodalGraph::from_value),
            default_inputs: coerce::get(values, "default_inputs")
                .filter(|inputs| coerce::is_array(inputs))
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new())),
            input_definitions: coerce::array_get(values, "input_definitions")
                .map(LibraryInputDefinition::normalize)
                .unwrap_or_default(),
            data_tables: coerce::array_get(values, "data_tables")
                .map(LibraryDataTable::normalize)
                .unwrap_or_default(),
        }
    }

    pub fn with_code(
        self,
        code: String,
        nodal_graph: Option<LibraryNodalGraph>,
        default_inputs: Option<Value>,
        input_definitions: Option<Vec<LibraryInputDefinition>>,
        data_tables: Option<Vec<LibraryDataTable>>,
    ) -> Self {
        Self {
            item: LibraryChildItem {
                code: Some(code),
                ..self.item
            },
            flow_type: self.flow_type,
            nodal_graph,
            default_inputs: default_inputs.unwrap_or(self.default_inputs),
            input_definitions: input_definitions.unwrap_or(self.input_definitions),
            data_tables: data_tables.unwrap_or(self.data_tables),
        }
    }
}

impl Serialize for LibraryFlowItem {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(19))?;
        self.item.serialize_entries(Self::TYPE, &mut map)?;
        map.serialize_entry("flow_type", &self.flow_type)?;
        map.serialize_entry("nodal_graph", &self.nodal_graph)?;
        map.serialize_entry("default_inputs", &Assoc(&self.default_inputs))?;
        map.serialize_entry("input_definitions", &self.input_definitions)?;
        map.serialize_entry("data_tables", &self.data_tables)?;
        map.end()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LibrarySnippetItem {
    pub item: LibraryChildItem,
    pub args: String,
    pub snippet_type: String,
    pub nodal_graph: Option<LibraryNodalGraph>,
}

impl LibrarySnippetItem {
    pub const TYPE: &str = "snippet";

    pub fn from_array(values: &Value) -> Self {
        Self {
            item: LibraryChildItem::from_array(values),
            args: string(values, "args", ""),
            snippet_type: string(values, "snippet_type", "code"),
            nodal_graph: coerce::array_get(values, "nodal_graph").and_then(LibraryNodalGraph::from_value),
        }
    }

    pub fn with_code(self, code: String, nodal_graph: Option<LibraryNodalGraph>) -> Self {
        Self {
            item: LibraryChildItem {
                code: Some(code),
                ..self.item
            },
            nodal_graph,
            ..self
        }
    }
}

impl Serialize for LibrarySnippetItem {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(17))?;
        self.item.serialize_entries(Self::TYPE, &mut map)?;
        map.serialize_entry("args", &self.args)?;
        map.serialize_entry("snippet_type", &self.snippet_type)?;
        map.serialize_entry("nodal_graph", &self.nodal_graph)?;
        map.end()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibraryNodalGraph {
    pub nodes: Vec<Value>,
    pub edges: Vec<Value>,
}

impl LibraryNodalGraph {
    /// Reads a graph with `nodes` and `edges` arrays, or `None` when either is missing.
    pub fn from_value(value: &Value) -> Option<Self> {
        if !coerce::is_array(value) {
            return None;
        }
        let nodes = coerce::get(value, "nodes").and_then(coerce::array_values)?;
        let edges = coerce::get(value, "edges").and_then(coerce::array_values)?;

        Some(Self {
            nodes: nodes.into_iter().cloned().collect(),
            edges: edges.into_iter().cloned().collect(),
        })
    }
}

impl Serialize for LibraryNodalGraph {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let nodes: Vec<Assoc<'_>> = self.nodes.iter().map(Assoc).collect();
        let edges: Vec<Assoc<'_>> = self.edges.iter().map(Assoc).collect();

        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry("nodes", &nodes)?;
        map.serialize_entry("edges", &edges)?;
        map.end()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LibraryInputDefinition {
    pub name: String,
    pub kind: String,
    pub default: Value,
}

impl LibraryInputDefinition {
    /// Keeps the well-formed definitions: an identifier name, a known type and a default.
    pub fn normalize(value: &Value) -> Vec<Self> {
        let Some(definitions) = coerce::array_values(value) else {
            return Vec::new();
        };

        definitions
            .into_iter()
            .filter(|definition| coerce::is_array(definition))
            .filter_map(|definition| {
                let name = coerce::get_str(definition, "name").filter(|name| is_identifier(name))?;
                let kind = coerce::get_str(definition, "type").filter(|kind| BLUEPRINT_INPUT_TYPES.contains(kind))?;
                let default = coerce::array_get(definition, "default")?;

                Some(Self {
                    name: name.to_owned(),
                    kind: kind.to_owned(),
                    default: default.clone(),
                })
            })
            .collect()
    }
}

impl Serialize for LibraryInputDefinition {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(3))?;
        map.serialize_entry("name", &self.name)?;
        map.serialize_entry("type", &self.kind)?;
        map.serialize_entry("default", &Assoc(&self.default))?;
        map.end()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LibraryDataTable {
    pub source_id: String,
    pub name: String,
    pub description: Option<String>,
    pub group: Option<String>,
    pub columns: Vec<LibraryDataTableColumn>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LibraryDataTableColumn {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
}

impl LibraryDataTable {
    /// Keeps the data tables with a source ID, a name and only well-typed columns.
    pub fn normalize(value: &Value) -> Vec<Self> {
        let Some(data_tables) = coerce::array_values(value) else {
            return Vec::new();
        };

        data_tables.into_iter().filter_map(Self::from_value).collect()
    }

    fn from_value(data_table: &Value) -> Option<Self> {
        if !coerce::is_array(data_table) {
            return None;
        }
        let source_id = coerce::get_str(data_table, "source_id").filter(|id| !coerce::trim(id).is_empty())?;
        let name = coerce::get_str(data_table, "name").filter(|name| !coerce::trim(name).is_empty())?;
        let columns = coerce::get(data_table, "columns").and_then(coerce::array_values)?;

        let columns = columns
            .into_iter()
            .map(|column| {
                let name = coerce::get_str(column, "name")?;
                let kind = coerce::get_str(column, "type")
                    .filter(|kind| DataTableColumnType::try_from_value(kind).is_some())?;

                Some(LibraryDataTableColumn {
                    name: name.to_owned(),
                    kind: kind.to_owned(),
                })
            })
            .collect::<Option<Vec<_>>>()?;

        Some(Self {
            source_id: source_id.to_owned(),
            name: name.to_owned(),
            description: optional_string(data_table, "description"),
            group: optional_string(data_table, "group"),
            columns,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LibraryImportOverrides {
    pub name: Option<String>,
    pub label: Option<String>,
    pub description: Option<String>,
    pub group: Option<String>,
    pub visibility: Option<String>,
    pub scope: Option<String>,
    pub team_id: Option<String>,
    pub owner_id: Option<String>,
    pub folder_id: Option<String>,
    pub workspace_folder_id: Option<String>,
    pub has_description: bool,
    pub has_group: bool,
}

impl LibraryImportOverrides {
    pub fn from_validated(values: &Map<String, Value>) -> Self {
        let text = |key: &str| values.get(key).and_then(Value::as_str).map(str::to_owned);

        Self {
            name: text("name"),
            label: text("label"),
            description: text("description"),
            group: text("group"),
            visibility: text("visibility"),
            scope: text("scope"),
            team_id: text("team_id"),
            owner_id: text("owner_id"),
            folder_id: text("folder_id"),
            workspace_folder_id: text("workspace_folder_id"),
            has_description: values.contains_key("description"),
            has_group: values.contains_key("group"),
        }
    }

    pub fn owner_id<'a>(&'a self, default: &'a str) -> &'a str {
        self.owner_id.as_deref().unwrap_or(default)
    }

    pub fn flow_visibility(&self) -> &str {
        self.visibility.as_deref().unwrap_or("owner")
    }

    pub fn flow_team_id(&self) -> Option<&str> {
        if self.flow_visibility() == "team" {
            self.team_id.as_deref()
        } else {
            None
        }
    }

    /// The personal folder, only meaningful for owner visibility.
    pub fn flow_folder_id(&self) -> Option<&str> {
        if self.flow_visibility() == "owner" {
            self.folder_id.as_deref()
        } else {
            None
        }
    }

    /// The workspace or team folder, only meaningful for shared visibilities.
    pub fn flow_workspace_folder_id(&self) -> Option<&str> {
        if self.flow_visibility() == "owner" {
            None
        } else {
            self.workspace_folder_id.as_deref()
        }
    }

    pub fn snippet_scope<'a>(&'a self, default: &'a str) -> &'a str {
        self.scope.as_deref().unwrap_or(default)
    }

    pub fn snippet_team_id<'a>(&'a self, scope: &str, default: Option<&'a str>) -> Option<&'a str> {
        if scope == "team" {
            self.team_id.as_deref().or(default)
        } else {
            None
        }
    }
}

fn string(values: &Value, key: &str, default: &str) -> String {
    coerce::get_str(values, key).unwrap_or(default).to_owned()
}

fn optional_string(values: &Value, key: &str) -> Option<String> {
    coerce::get_str(values, key).map(str::to_owned)
}

fn arrays<'a>(values: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    coerce::get(values, key)
        .and_then(coerce::array_values)
        .unwrap_or_default()
        .into_iter()
        .filter(|item| coerce::is_array(item))
}

fn with_entry(values: Value, key: &str, entry: Value) -> Value {
    let mut map: Map<String, Value> = match values {
        Value::Object(map) => map,
        other => coerce::array_entries(&other)
            .into_iter()
            .map(|(index, item)| (index, item.clone()))
            .collect(),
    };
    map.insert(key.to_owned(), entry);

    Value::Object(map)
}

fn is_identifier(name: &str) -> bool {
    let name = name.strip_suffix('\n').unwrap_or(name);
    let mut chars = name.chars();

    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_' || first == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}
