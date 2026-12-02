use laravel::prelude::*;

use crate::http::handlers::mcp::runtime as mcp;
use crate::http::handlers::runner::{ai, data_tables, mailbox, media, signals};
use crate::http::middleware::authenticate_runner_capability;
use crate::http::middleware::runner_capability::scope;

/// Under `/api/internal/runner`.
pub fn api(route: &mut Router) {
    route
        .post("/mailbox/claim", mailbox::claim)
        .middleware(authenticate_runner_capability(scope::MAILBOX_CLAIM));
    route
        .post("/mailbox/renew", mailbox::renew)
        .middleware(authenticate_runner_capability(scope::MAILBOX_RENEW));
    route
        .post("/ai/execute", ai::execute)
        .middleware(authenticate_runner_capability(scope::AI_EXECUTE));
    route
        .post("/mcp/tools", mcp::tools)
        .middleware(authenticate_runner_capability(scope::MCP_TOOLS));
    route
        .post("/mcp/call", mcp::call)
        .middleware(authenticate_runner_capability(scope::MCP_TOOLS));
    route
        .post("/data-table/read", data_tables::read)
        .middleware(authenticate_runner_capability(scope::DATA_TABLE_READ));
    route
        .post("/data-table/write", data_tables::write)
        .middleware(authenticate_runner_capability(scope::DATA_TABLE_WRITE));
    route
        .post("/data-table/schema", data_tables::schema)
        .middleware(authenticate_runner_capability(scope::DATA_TABLE_SCHEMA));
    route
        .post("/media/download", media::download)
        .middleware(authenticate_runner_capability(scope::MEDIA_READ));
    route
        .post("/waiting/declare", signals::declare_waiting)
        .middleware(authenticate_runner_capability(scope::WAITING_DECLARE));
    route
        .post("/waiting/consume", signals::consume_continuation)
        .middleware(authenticate_runner_capability(scope::WAITING_CONSUME));
    route
        .post("/waiting/clear", signals::clear_waiting)
        .middleware(authenticate_runner_capability(scope::WAITING_CLEAR));
}
