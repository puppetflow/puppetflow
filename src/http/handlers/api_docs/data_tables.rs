use serde_json::{Value, json};

use super::openapi::{
    Spread, json_request_body, json_request_body_schema, json_response, json_response_ref, json_response_schema,
};

pub fn schemas() -> Value {
    let nullable_value =
        json!({ "nullable": true, "oneOf": [{ "type": "string" }, { "type": "number" }, { "type": "boolean" }] });

    json!({
        "DataTableColumn": {
            "type": "object",
            "required": ["id", "data_table_id", "name", "type", "position"],
            "properties": {
                "id": { "type": "string", "example": "dcol_k8Zt3xQ9mA2f" },
                "data_table_id": { "type": "string" },
                "name": { "type": "string" },
                "type": { "type": "string", "enum": ["string", "number", "boolean", "datetime"] },
                "position": { "type": "integer" },
                "created_at": { "type": "string", "format": "date-time", "nullable": true },
                "updated_at": { "type": "string", "format": "date-time", "nullable": true },
            },
        },
        "DataTable": {
            "type": "object",
            "required": ["id", "workspace_id", "user_id", "name", "visibility"],
            "properties": {
                "id": { "type": "string", "example": "dtbl_k8Zt3xQ9mA2f" },
                "workspace_id": { "type": "string" },
                "user_id": { "type": "string" },
                "user_name": { "type": "string", "nullable": true },
                "team_id": { "type": "string", "nullable": true },
                "team_name": { "type": "string", "nullable": true },
                "name": { "type": "string" },
                "description": { "type": "string", "nullable": true },
                "group": { "type": "string", "nullable": true },
                "visibility": { "type": "string", "enum": ["owner", "team", "workspace"] },
                "columns_count": { "type": "integer" },
                "rows_count": { "type": "integer", "nullable": true },
                "can_manage": { "type": "boolean" },
                "columns": { "type": "array", "items": { "$ref": "#/components/schemas/DataTableColumn" } },
                "created_at": { "type": "string", "format": "date-time", "nullable": true },
                "updated_at": { "type": "string", "format": "date-time", "nullable": true },
            },
        },
        "DataTablePayload": {
            "type": "object",
            "properties": {
                "name": { "type": "string", "maxLength": 128 },
                "description": { "type": "string", "nullable": true },
                "group": { "type": "string", "maxLength": 100, "nullable": true },
                "visibility": { "type": "string", "enum": ["owner", "team", "workspace"] },
                "team_id": { "type": "string", "nullable": true },
                "user_id": { "type": "string" },
            },
        },
        "DataTableCreatePayload": {
            "allOf": [{ "$ref": "#/components/schemas/DataTablePayload" }, { "type": "object", "required": ["name"] }],
        },
        "DataTableColumnPayload": {
            "type": "object",
            "required": ["name", "type"],
            "properties": {
                "name": { "type": "string", "maxLength": 63 },
                "type": { "type": "string", "enum": ["string", "number", "boolean", "datetime"] },
                "position": { "type": "integer", "minimum": 0 },
            },
        },
        "DataTableColumnUpdatePayload": {
            "type": "object",
            "properties": {
                "name": { "type": "string", "maxLength": 63 },
                "position": { "type": "integer", "minimum": 0 },
            },
        },
        "DataTableRowValues": {
            "type": "object",
            "description": "Values keyed by column name. Column names are matched case-insensitively.",
            "additionalProperties": nullable_value,
            "example": { "email": "person@example.com", "active": true },
        },
        "DataTableRow": {
            "type": "object",
            "description": "System fields plus one property per Data Table column.",
            "required": ["id", "created_at", "updated_at"],
            "properties": {
                "id": { "type": "integer", "nullable": true },
                "created_at": { "type": "string", "format": "date-time", "nullable": true },
                "updated_at": { "type": "string", "format": "date-time", "nullable": true },
                "dry_run_state": { "type": "string", "enum": ["before", "after"] },
            },
            "additionalProperties": nullable_value,
        },
        "DataTableFilter": {
            "type": "object",
            "required": ["column", "operator"],
            "properties": {
                "column": {
                    "type": "string",
                    "description": "Column name or a system column: id, created_at, updated_at.",
                },
                "operator": {
                    "type": "string",
                    "enum": [
                        "eq",
                        "neq",
                        "gt",
                        "gte",
                        "lt",
                        "lte",
                        "like",
                        "ilike",
                        "is_empty",
                        "is_not_empty",
                        "is_true",
                        "is_false",
                    ],
                },
                "value": nullable_value,
            },
        },
        "DataTableRowsPage": {
            "type": "object",
            "properties": {
                "current_page": { "type": "integer" },
                "data": { "type": "array", "items": { "$ref": "#/components/schemas/DataTableRow" } },
                "per_page": { "type": "integer" },
                "total": { "type": "integer" },
                "last_page": { "type": "integer" },
            },
        },
        "DataTablesPage": {
            "type": "object",
            "properties": {
                "current_page": { "type": "integer" },
                "data": { "type": "array", "items": { "$ref": "#/components/schemas/DataTable" } },
                "per_page": { "type": "integer" },
                "total": { "type": "integer" },
                "last_page": { "type": "integer" },
            },
        },
        "DataTableAffectedRows": {
            "type": "object",
            "properties": {
                "affected": { "type": "integer" },
                "updated": { "type": "integer" },
                "deleted": { "type": "integer" },
                "rows": { "type": "array", "items": { "$ref": "#/components/schemas/DataTableRow" } },
            },
        },
    })
}

pub fn parameters() -> Value {
    json!({
        "dataTable": {
            "name": "dataTable",
            "in": "path",
            "required": true,
            "description": "Data Table ID.",
            "schema": { "type": "string" },
        },
        "dataTableColumn": {
            "name": "column",
            "in": "path",
            "required": true,
            "description": "Data Table column ID.",
            "schema": { "type": "string" },
        },
        "dataTableRow": {
            "name": "row",
            "in": "path",
            "required": true,
            "description": "Data Table row ID.",
            "schema": { "type": "integer", "minimum": 1 },
        },
    })
}

pub fn paths() -> Value {
    let workspace = json!({ "$ref": "#/components/parameters/workspace" });
    let table = json!({ "$ref": "#/components/parameters/dataTable" });
    let column = json!({ "$ref": "#/components/parameters/dataTableColumn" });
    let row = json!({ "$ref": "#/components/parameters/dataTableRow" });
    let standard_errors = json!({
        "401": json_response_ref("API key missing or invalid.", "#/components/schemas/Error"),
        "403": json_response_ref("The API key user cannot mutate this resource.", "#/components/schemas/Error"),
        "404": json_response_ref("Workspace or Data Table resource not found.", "#/components/schemas/Error"),
        "422": json_response_ref("Validation failed.", "#/components/schemas/Error"),
    });
    let table_update = json!({
        "tags": ["Data Tables"],
        "summary": "Update a Data Table",
        "description": "Updates metadata, owner, team, or visibility. Omitted fields are unchanged.",
        "requestBody": json_request_body("#/components/schemas/DataTablePayload"),
        "responses": json!({ "200": json_response_ref("Updated Data Table.", "#/components/schemas/DataTable") })
            .spread(&standard_errors),
    });
    let column_update = json!({
        "tags": ["Data Tables"],
        "summary": "Update a Data Table column",
        "description": "Renames or repositions a column. Column types are immutable.",
        "requestBody": json_request_body("#/components/schemas/DataTableColumnUpdatePayload"),
        "responses": json!({ "200": json_response_ref("Updated column.", "#/components/schemas/DataTableColumn") })
            .spread(&standard_errors),
    });
    let row_update = json!({
        "tags": ["Data Tables"],
        "summary": "Update a Data Table row",
        "requestBody": json_request_body_schema(json!({
            "type": "object",
            "required": ["values"],
            "properties": { "values": { "$ref": "#/components/schemas/DataTableRowValues" } },
        })),
        "responses": json!({ "200": json_response_ref("Updated row.", "#/components/schemas/DataTableRow") })
            .spread(&standard_errors),
    });

    json!({
        "/workspaces/{workspace}/data-tables": {
            "get": {
                "tags": ["Data Tables"],
                "summary": "List Data Tables",
                "description": "Returns visible Data Tables in a workspace. The workspace path accepts an ID or lookup key.",
                "operationId": "listDataTables",
                "parameters": [
                    workspace,
                    { "name": "search", "in": "query", "schema": { "type": "string" } },
                    { "name": "group", "in": "query", "schema": { "type": "string", "nullable": true } },
                    {
                        "name": "visibility",
                        "in": "query",
                        "schema": { "type": "string", "enum": ["owner", "team", "workspace"] },
                    },
                    {
                        "name": "per_page",
                        "in": "query",
                        "schema": { "type": "integer", "default": 50, "maximum": 100 },
                    },
                    { "name": "page", "in": "query", "schema": { "type": "integer", "minimum": 1 } },
                ],
                "responses": json!({ "200": json_response_ref("Paginated Data Tables.", "#/components/schemas/DataTablesPage") })
                    .spread(&standard_errors),
            },
            "post": {
                "tags": ["Data Tables"],
                "summary": "Create a Data Table",
                "operationId": "createDataTable",
                "parameters": [workspace],
                "requestBody": json_request_body("#/components/schemas/DataTableCreatePayload"),
                "responses": json!({ "201": json_response_ref("Created Data Table.", "#/components/schemas/DataTable") })
                    .spread(&standard_errors),
            },
        },
        "/data-tables/{dataTable}": {
            "get": {
                "tags": ["Data Tables"],
                "summary": "Get a Data Table",
                "operationId": "getDataTable",
                "parameters": [table],
                "responses": json!({
                    "200": json_response_ref("Data Table with its columns.", "#/components/schemas/DataTable"),
                })
                    .spread(&standard_errors),
            },
            "patch": json!({ "operationId": "updateDataTable", "parameters": [table] })
                .spread(&table_update),
            "put": json!({ "operationId": "replaceDataTable", "parameters": [table] })
                .spread(&table_update),
            "delete": {
                "tags": ["Data Tables"],
                "summary": "Delete a Data Table",
                "operationId": "deleteDataTable",
                "parameters": [table],
                "responses": json!({ "200": json_response("Data Table deleted.") })
                    .spread(&standard_errors),
            },
        },
        "/data-tables/{dataTable}/export": {
            "get": {
                "tags": ["Data Tables"],
                "summary": "Export a Data Table",
                "description": "Streams the matching rows as a file attachment named after the table, newest first. Each record holds id, one field per column (by name), created_at and updated_at. Filters use bracket-style query parameters, as on the row list.",
                "operationId": "exportDataTable",
                "parameters": [
                    table,
                    {
                        "name": "format",
                        "in": "query",
                        "schema": { "type": "string", "enum": ["csv", "json", "xml"], "default": "csv" },
                    },
                    {
                        "name": "filters",
                        "in": "query",
                        "style": "deepObject",
                        "explode": true,
                        "schema": { "type": "array", "maxItems": 20, "items": { "$ref": "#/components/schemas/DataTableFilter" } },
                    },
                    {
                        "name": "match_type",
                        "in": "query",
                        "schema": { "type": "string", "enum": ["all", "any"], "default": "all" },
                    },
                    {
                        "name": "ids[]",
                        "in": "query",
                        "description": "Restricts the export to these row IDs (up to 1000).",
                        "schema": { "type": "array", "maxItems": 1000, "items": { "type": "integer", "minimum": 1 } },
                    },
                ],
                "responses": json!({
                    "200": {
                        "description": "Export file.",
                        "content": {
                            "text/csv": { "schema": { "type": "string", "format": "binary" } },
                            "application/json": { "schema": { "type": "array", "items": { "type": "object" } } },
                            "application/xml": { "schema": { "type": "string", "format": "binary" } },
                        },
                    },
                })
                    .spread(&standard_errors),
            },
        },
        "/data-tables/{dataTable}/columns": {
            "get": {
                "tags": ["Data Tables"],
                "summary": "List Data Table columns",
                "operationId": "listDataTableColumns",
                "parameters": [table],
                "responses": json!({
                    "200": json_response_schema("Ordered columns.", json!({ "type": "array", "items": { "$ref": "#/components/schemas/DataTableColumn" } })),
                })
                    .spread(&standard_errors),
            },
            "post": {
                "tags": ["Data Tables"],
                "summary": "Create a Data Table column",
                "operationId": "createDataTableColumn",
                "parameters": [table],
                "requestBody": json_request_body("#/components/schemas/DataTableColumnPayload"),
                "responses": json!({ "201": json_response_ref("Created column.", "#/components/schemas/DataTableColumn") })
                    .spread(&standard_errors),
            },
        },
        "/data-tables/{dataTable}/columns/reorder": {
            "put": {
                "tags": ["Data Tables"],
                "summary": "Reorder all Data Table columns",
                "operationId": "reorderDataTableColumns",
                "parameters": [table],
                "requestBody": json_request_body_schema(json!({
                    "type": "object",
                    "required": ["ids"],
                    "properties": { "ids": { "type": "array", "items": { "type": "string" } } },
                })),
                "responses": json!({
                    "200": json_response_schema("Reordered columns.", json!({ "type": "array", "items": { "$ref": "#/components/schemas/DataTableColumn" } })),
                })
                    .spread(&standard_errors),
            },
        },
        "/data-tables/{dataTable}/columns/{column}": {
            "get": {
                "tags": ["Data Tables"],
                "summary": "Get a Data Table column",
                "operationId": "getDataTableColumn",
                "parameters": [table, column],
                "responses": json!({ "200": json_response_ref("Data Table column.", "#/components/schemas/DataTableColumn") })
                    .spread(&standard_errors),
            },
            "patch": json!({ "operationId": "updateDataTableColumn", "parameters": [table, column] })
                .spread(&column_update),
            "put": json!({ "operationId": "replaceDataTableColumn", "parameters": [table, column] })
                .spread(&column_update),
            "delete": {
                "tags": ["Data Tables"],
                "summary": "Delete a Data Table column",
                "operationId": "deleteDataTableColumn",
                "parameters": [table, column],
                "responses": json!({ "200": json_response("Column deleted.") })
                    .spread(&standard_errors),
            },
        },
        "/data-tables/{dataTable}/rows": {
            "get": {
                "tags": ["Data Tables"],
                "summary": "List Data Table rows",
                "description": "Returns named row values. Filters use bracket-style query parameters.",
                "operationId": "listDataTableRows",
                "parameters": [
                    table,
                    {
                        "name": "filters",
                        "in": "query",
                        "style": "deepObject",
                        "explode": true,
                        "schema": { "type": "array", "items": { "$ref": "#/components/schemas/DataTableFilter" } },
                    },
                    {
                        "name": "match_type",
                        "in": "query",
                        "schema": { "type": "string", "enum": ["all", "any"], "default": "all" },
                    },
                    { "name": "sort_by", "in": "query", "schema": { "type": "string", "default": "id" } },
                    {
                        "name": "sort_direction",
                        "in": "query",
                        "schema": { "type": "string", "enum": ["asc", "desc"], "default": "asc" },
                    },
                    {
                        "name": "per_page",
                        "in": "query",
                        "schema": { "type": "integer", "default": 50, "maximum": 100 },
                    },
                    { "name": "page", "in": "query", "schema": { "type": "integer", "minimum": 1 } },
                ],
                "responses": json!({ "200": json_response_ref("Paginated rows.", "#/components/schemas/DataTableRowsPage") })
                    .spread(&standard_errors),
            },
            "post": {
                "tags": ["Data Tables"],
                "summary": "Insert a Data Table row",
                "operationId": "insertDataTableRow",
                "parameters": [table],
                "requestBody": row_values_request_body(),
                "responses": json!({ "201": json_response_ref("Inserted row.", "#/components/schemas/DataTableRow") })
                    .spread(&standard_errors),
            },
            "patch": {
                "tags": ["Data Tables"],
                "summary": "Update Data Table rows by filters",
                "description": "At least one filter is required unless update_all is true.",
                "operationId": "updateDataTableRows",
                "parameters": [table],
                "requestBody": filtered_mutation_request_body(false, true, false),
                "responses": json!({ "200": json_response_ref("Affected rows.", "#/components/schemas/DataTableAffectedRows") })
                    .spread(&standard_errors),
            },
            "delete": {
                "tags": ["Data Tables"],
                "summary": "Delete Data Table rows",
                "description": "Deletes up to 100 explicit row IDs, or rows matching at least one filter.",
                "operationId": "deleteDataTableRows",
                "parameters": [table],
                "requestBody": filtered_mutation_request_body(false, false, true),
                "responses": json!({ "200": json_response_ref("Deleted rows.", "#/components/schemas/DataTableAffectedRows") })
                    .spread(&standard_errors),
            },
        },
        "/data-tables/{dataTable}/rows/bulk": {
            "post": {
                "tags": ["Data Tables"],
                "summary": "Insert Data Table rows in bulk",
                "operationId": "insertDataTableRowsBulk",
                "parameters": [table],
                "requestBody": json_request_body_schema(json!({
                    "type": "object",
                    "required": ["rows"],
                    "properties": {
                        "rows": {
                            "type": "array",
                            "minItems": 1,
                            "maxItems": 1000,
                            "items": { "$ref": "#/components/schemas/DataTableRowValues" },
                        },
                    },
                })),
                "responses": json!({ "201": json_response("Rows inserted.") })
                    .spread(&standard_errors),
            },
        },
        "/data-tables/{dataTable}/rows/upsert": {
            "post": {
                "tags": ["Data Tables"],
                "summary": "Upsert Data Table rows",
                "description": "Updates every matching row, or inserts one row when no match exists. At least one filter is required.",
                "operationId": "upsertDataTableRows",
                "parameters": [table],
                "requestBody": filtered_mutation_request_body(true, false, false),
                "responses": json!({ "200": json_response_ref("Affected rows.", "#/components/schemas/DataTableAffectedRows") })
                    .spread(&standard_errors),
            },
        },
        "/data-tables/{dataTable}/rows/{row}": {
            "get": {
                "tags": ["Data Tables"],
                "summary": "Get a Data Table row",
                "operationId": "getDataTableRow",
                "parameters": [table, row],
                "responses": json!({ "200": json_response_ref("Data Table row.", "#/components/schemas/DataTableRow") })
                    .spread(&standard_errors),
            },
            "patch": json!({ "operationId": "updateDataTableRow", "parameters": [table, row] })
                .spread(&row_update),
            "put": json!({ "operationId": "replaceDataTableRow", "parameters": [table, row] })
                .spread(&row_update),
            "delete": {
                "tags": ["Data Tables"],
                "summary": "Delete a Data Table row",
                "operationId": "deleteDataTableRow",
                "parameters": [table, row],
                "responses": json!({ "200": json_response("Row deleted.") })
                    .spread(&standard_errors),
            },
        },
    })
}

fn row_values_request_body() -> Value {
    json_request_body_schema(json!({
        "type": "object",
        "required": ["values"],
        "properties": {
            "values": { "$ref": "#/components/schemas/DataTableRowValues" },
        },
    }))
}

fn filtered_mutation_request_body(require_filters: bool, include_update_all: bool, include_ids: bool) -> Value {
    let mut properties = json!({
        "filters": {
            "type": "array",
            "minItems": if require_filters { 1 } else { 0 },
            "maxItems": 20,
            "items": { "$ref": "#/components/schemas/DataTableFilter" },
        },
        "match_type": { "type": "string", "enum": ["all", "any"], "default": "all" },
        "values": { "$ref": "#/components/schemas/DataTableRowValues" },
        "dry_run": { "type": "boolean", "default": false },
    });
    if include_update_all {
        properties["update_all"] = json!({ "type": "boolean", "default": false });
    }
    if include_ids {
        properties["ids"] = json!({
            "type": "array",
            "minItems": 1,
            "maxItems": 100,
            "items": { "type": "integer", "minimum": 1 },
        });
        if let Some(properties) = properties.as_object_mut() {
            properties.shift_remove("values");
        }
    }

    let required = match (require_filters, include_ids) {
        (true, _) => json!(["filters", "values"]),
        (false, true) => json!([]),
        (false, false) => json!(["values"]),
    };

    json_request_body_schema(json!({
        "type": "object",
        "required": required,
        "properties": properties,
    }))
}
