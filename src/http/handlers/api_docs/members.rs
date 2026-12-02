use serde_json::{Value, json};

use super::openapi::{Spread, json_request_body_schema, json_response, json_response_ref, json_response_schema};

pub fn schemas() -> Value {
    json!({
        "WorkspaceMember": {
            "type": "object",
            "required": ["id", "workspace_id", "name", "email", "role"],
            "properties": {
                "id": { "type": "string" },
                "workspace_id": { "type": "string" },
                "name": { "type": "string" },
                "email": { "type": "string", "format": "email" },
                "role": { "type": "string", "enum": ["admin", "manager", "member"] },
                "teams": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": { "id": { "type": "string" }, "name": { "type": "string" } },
                    },
                },
                "created_at": { "type": "string", "format": "date-time", "nullable": true },
                "updated_at": { "type": "string", "format": "date-time", "nullable": true },
            },
        },
        "WorkspaceInvitation": {
            "type": "object",
            "required": ["id", "workspace_id", "email", "role", "status", "expires_at"],
            "properties": {
                "id": { "type": "integer" },
                "workspace_id": { "type": "string" },
                "email": { "type": "string", "format": "email" },
                "role": { "type": "string", "enum": ["admin", "manager", "member"] },
                "status": { "type": "string", "enum": ["pending"] },
                "expires_at": { "type": "string", "format": "date-time" },
            },
        },
    })
}

pub fn paths() -> Value {
    let workspace = json!({ "$ref": "#/components/parameters/workspace" });
    let member = json!({ "$ref": "#/components/parameters/member" });
    let errors = json!({
        "401": json_response_ref("API key missing or invalid.", "#/components/schemas/Error"),
        "403": json_response_ref("Forbidden.", "#/components/schemas/Error"),
        "404": json_response_ref("Workspace or member not found.", "#/components/schemas/Error"),
        "422": json_response_ref("Validation failed.", "#/components/schemas/Error"),
    });
    let membership_payload = json!({
        "type": "object",
        "required": ["role"],
        "properties": { "role": { "type": "string", "enum": ["admin", "manager", "member"] } },
    });
    let update = json!({
        "tags": ["Members"],
        "summary": "Update a workspace member",
        "description": "Updates the member role within this workspace.",
        "requestBody": json_request_body_schema(membership_payload.clone()),
        "responses": json!({ "200": json_response_ref("Updated workspace member.", "#/components/schemas/WorkspaceMember") })
            .spread(&errors),
    });

    json!({
        "/workspaces/{workspace}/members": {
            "get": {
                "tags": ["Members"],
                "summary": "List workspace members",
                "operationId": "listWorkspaceMembers",
                "parameters": [
                    workspace,
                    { "name": "search", "in": "query", "schema": { "type": "string" } },
                    {
                        "name": "limit",
                        "in": "query",
                        "schema": { "type": "integer", "default": 50, "maximum": 100 },
                    },
                ],
                "responses": json!({
                    "200": json_response_schema("Workspace members.", json!({ "type": "array", "items": { "$ref": "#/components/schemas/WorkspaceMember" } })),
                })
                    .spread(&errors),
            },
            "post": {
                "tags": ["Members"],
                "summary": "Add or invite a workspace member",
                "description": "Attaches an existing account or emails an invitation when the account does not exist.",
                "operationId": "addWorkspaceMember",
                "parameters": [workspace],
                "requestBody": json_request_body_schema(json!({
                    "type": "object",
                    "required": ["email", "role"],
                    "properties": json!({ "email": { "type": "string", "format": "email" } })
                        .spread(&membership_payload["properties"]),
                })),
                "responses": json!({
                    "201": json_response_ref("Existing account attached.", "#/components/schemas/WorkspaceMember"),
                    "202": json_response_ref("Invitation sent.", "#/components/schemas/WorkspaceInvitation"),
                })
                    .spread(&errors),
            },
        },
        "/workspaces/{workspace}/members/{member}": {
            "get": {
                "tags": ["Members"],
                "summary": "Get a workspace member",
                "operationId": "getWorkspaceMember",
                "parameters": [workspace, member],
                "responses": json!({ "200": json_response_ref("Workspace member.", "#/components/schemas/WorkspaceMember") })
                    .spread(&errors),
            },
            "patch": json!({ "operationId": "updateWorkspaceMember", "parameters": [workspace, member] })
                .spread(&update),
            "put": json!({ "operationId": "replaceWorkspaceMember", "parameters": [workspace, member] })
                .spread(&update),
            "delete": {
                "tags": ["Members"],
                "summary": "Remove a workspace member",
                "operationId": "removeWorkspaceMember",
                "parameters": [workspace, member],
                "responses": json!({ "200": json_response("Workspace member removed.") })
                    .spread(&errors),
            },
        },
    })
}
