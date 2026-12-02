use laravel::prelude::*;

/// Under `/api/internal/runner`. Each route takes `.middleware(authenticate_runner_capability(scope::X))` with
/// `crate::http::middleware::{authenticate_runner_capability, runner_capability::scope}`; handlers read the run
/// through the `RunnerCapability` extractor.
pub fn api(_route: &mut Router) {
    // POST   /mailbox/claim         internal.runner.mailbox.claim        Internal\MailboxRunMessageController@claim                [scope::MAILBOX_CLAIM]
    // POST   /mailbox/renew         internal.runner.mailbox.renew        Internal\MailboxRunMessageController@renew                [scope::MAILBOX_RENEW]
    // POST   /ai/execute            internal.runner.ai.execute           Internal\RuntimeAiController@execute                      [scope::AI_EXECUTE]
    // POST   /mcp/tools             internal.runner.mcp.tools            Internal\RuntimeMcpController@tools                       [scope::MCP_TOOLS]
    // POST   /mcp/call              internal.runner.mcp.call             Internal\RuntimeMcpController@call                        [scope::MCP_TOOLS]
    // POST   /data-table/read       internal.runner.data-table.read      Internal\RuntimeDataTableController@read                  [scope::DATA_TABLE_READ]
    // POST   /data-table/write      internal.runner.data-table.write     Internal\RuntimeDataTableController@write                 [scope::DATA_TABLE_WRITE]
    // POST   /data-table/schema     internal.runner.data-table.schema    Internal\RuntimeDataTableController@schema                [scope::DATA_TABLE_SCHEMA]
    // POST   /media/download        internal.runner.media.download       Internal\RuntimeMediaController@download                  [scope::MEDIA_READ]
    // POST   /waiting/declare       internal.runner.waiting.declare      Internal\RunnerSignalController@declareWaiting            [scope::WAITING_DECLARE]
    // POST   /waiting/consume       internal.runner.waiting.consume      Internal\RunnerSignalController@consumeContinuation       [scope::WAITING_CONSUME]
    // POST   /waiting/clear         internal.runner.waiting.clear        Internal\RunnerSignalController@clearWaiting              [scope::WAITING_CLEAR]
}
