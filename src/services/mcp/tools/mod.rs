//! The MCP tool registry. Each family file registers its tools with [`McpTools::add`]:
//!
//! ```ignore
//! pub async fn register(tools: &mut McpTools) -> laravel::Result<()> {
//!     tools.add(
//!         "get_current_workspace",
//!         "Get the workspace connected to this MCP endpoint.",
//!         json!({ "type": "object", "properties": {} }),
//!         current_workspace,
//!     );
//!
//!     Ok(())
//! }
//!
//! async fn current_workspace(call: McpToolCall) -> laravel::Result<McpToolOutput> {
//!     let mut output = McpToolOutput::new();
//!     output.insert("workspace".to_owned(), serialize(&call.context.workspace));
//!
//!     Ok(output)
//! }
//! ```

pub mod ai_model;
pub mod arguments;
pub mod artifact;
pub mod context;
pub mod data_table;
pub mod flow;
pub mod flow_automation;
pub mod mailbox;
pub mod media_library;
pub mod nodal_schema;
pub mod notification_channel;
pub mod resolver;
pub mod run;
pub mod snippet;
pub mod team;
pub mod workspace;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::{Map, Value};

pub use arguments::McpArguments;
pub use context::McpToolContext;
pub use resolver::invalid;

/// The structured result of a tool call, sent as `structuredContent` and as JSON text.
pub type McpToolOutput = Map<String, Value>;

type BoxedHandler =
    Arc<dyn Fn(McpToolCall) -> Pin<Box<dyn Future<Output = laravel::Result<McpToolOutput>> + Send>> + Send + Sync>;

/// One `tools/call` request, as a tool handler receives it.
#[derive(Debug, Clone)]
pub struct McpToolCall {
    pub name: String,
    pub arguments: McpArguments,
    pub context: Arc<McpToolContext>,
}

/// A registered tool: its `tools/list` definition, when listed, and its handler.
#[derive(Clone)]
pub struct McpTool {
    pub name: &'static str,
    /// `name`, `description` and `inputSchema`, in that order, or `None` for a tool that answers
    /// calls without being listed.
    pub definition: Option<Map<String, Value>>,
    handler: BoxedHandler,
}

impl McpTool {
    pub async fn call(&self, call: McpToolCall) -> laravel::Result<McpToolOutput> {
        (self.handler)(call).await
    }
}

/// The tools of every family, in the order `tools/list` presents them.
#[derive(Clone, Default)]
pub struct McpTools {
    tools: Vec<McpTool>,
}

impl McpTools {
    /// Lists a tool and routes its calls to `handler`. Errors from the handler that carry an
    /// `InvalidInput` (see [`invalid`]) reach the client as the tool's error text; any other
    /// error is reported and answered with a generic failure.
    pub fn add<F, Fut>(&mut self, name: &'static str, description: impl Into<String>, input_schema: Value, handler: F)
    where
        F: Fn(McpToolCall) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<McpToolOutput>> + Send + 'static,
    {
        let mut definition = Map::new();
        definition.insert("name".to_owned(), Value::String(name.to_owned()));
        definition.insert("description".to_owned(), Value::String(description.into()));
        definition.insert("inputSchema".to_owned(), input_schema);
        self.push(name, Some(definition), handler);
    }

    /// Routes calls to a tool that `tools/list` doesn't show, such as a tool whose feature is off.
    pub fn add_unlisted<F, Fut>(&mut self, name: &'static str, handler: F)
    where
        F: Fn(McpToolCall) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<McpToolOutput>> + Send + 'static,
    {
        self.push(name, None, handler);
    }

    pub fn find(&self, name: &str) -> Option<&McpTool> {
        self.tools.iter().find(|tool| tool.name == name)
    }

    /// The definitions of the listed tools.
    pub fn definitions(&self) -> impl Iterator<Item = &Map<String, Value>> {
        self.tools.iter().filter_map(|tool| tool.definition.as_ref())
    }

    /// The names of every tool with a handler, listed or not.
    pub fn handled_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.tools.iter().map(|tool| tool.name)
    }

    fn push<F, Fut>(&mut self, name: &'static str, definition: Option<Map<String, Value>>, handler: F)
    where
        F: Fn(McpToolCall) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<McpToolOutput>> + Send + 'static,
    {
        let handler: BoxedHandler = Arc::new(move |call| Box::pin(handler(call)));
        self.tools.push(McpTool {
            name,
            definition,
            handler,
        });
    }
}

/// Every family's tools.
pub async fn all() -> laravel::Result<McpTools> {
    let mut tools = McpTools::default();
    flow::register(&mut tools).await?;
    data_table::register(&mut tools).await?;
    mailbox::register(&mut tools).await?;
    notification_channel::register(&mut tools).await?;
    media_library::register(&mut tools).await?;
    ai_model::register(&mut tools).await?;
    flow_automation::register(&mut tools).await?;
    snippet::register(&mut tools).await?;
    run::register(&mut tools).await?;
    artifact::register(&mut tools).await?;
    workspace::register(&mut tools).await?;
    team::register(&mut tools).await?;

    Ok(tools)
}
