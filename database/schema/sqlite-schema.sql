CREATE TABLE IF NOT EXISTS "migrations"(
  "id" integer primary key autoincrement not null,
  "migration" varchar not null,
  "batch" integer not null
);
CREATE TABLE IF NOT EXISTS "password_reset_tokens"(
  "email" varchar not null,
  "token" varchar not null,
  "created_at" datetime,
  primary key("email")
);
CREATE TABLE IF NOT EXISTS "sessions"(
  "id" varchar not null,
  "user_id" varchar,
  "ip_address" varchar,
  "user_agent" text,
  "payload" text not null,
  "last_activity" integer not null,
  primary key("id")
);
CREATE INDEX "sessions_user_id_index" on "sessions"("user_id");
CREATE INDEX "sessions_last_activity_index" on "sessions"("last_activity");
CREATE TABLE IF NOT EXISTS "cache"(
  "key" varchar not null,
  "value" text not null,
  "expiration" integer not null,
  primary key("key")
);
CREATE INDEX "cache_expiration_index" on "cache"("expiration");
CREATE TABLE IF NOT EXISTS "cache_locks"(
  "key" varchar not null,
  "owner" varchar not null,
  "expiration" integer not null,
  primary key("key")
);
CREATE INDEX "cache_locks_expiration_index" on "cache_locks"("expiration");
CREATE TABLE IF NOT EXISTS "jobs"(
  "id" integer primary key autoincrement not null,
  "queue" varchar not null,
  "payload" text not null,
  "attempts" integer not null,
  "reserved_at" integer,
  "available_at" integer not null,
  "created_at" integer not null
);
CREATE INDEX "jobs_queue_index" on "jobs"("queue");
CREATE TABLE IF NOT EXISTS "job_batches"(
  "id" varchar not null,
  "name" varchar not null,
  "total_jobs" integer not null,
  "pending_jobs" integer not null,
  "failed_jobs" integer not null,
  "failed_job_ids" text not null,
  "options" text,
  "cancelled_at" integer,
  "created_at" integer not null,
  "finished_at" integer,
  primary key("id")
);
CREATE TABLE IF NOT EXISTS "failed_jobs"(
  "id" integer primary key autoincrement not null,
  "uuid" varchar not null,
  "connection" text not null,
  "queue" text not null,
  "payload" text not null,
  "exception" text not null,
  "failed_at" datetime not null default CURRENT_TIMESTAMP
);
CREATE UNIQUE INDEX "failed_jobs_uuid_unique" on "failed_jobs"("uuid");
CREATE TABLE IF NOT EXISTS "settings"(
  "key" varchar not null,
  "value" text,
  primary key("key")
);
CREATE TABLE IF NOT EXISTS "api_keys"(
  "id" integer primary key autoincrement not null,
  "user_id" varchar not null,
  "name" varchar not null,
  "key" varchar not null,
  "last_used_at" datetime,
  "created_at" datetime,
  "updated_at" datetime,
  "key_preview" varchar,
  foreign key("user_id") references "users"("id") on delete cascade
);
CREATE UNIQUE INDEX "api_keys_key_unique" on "api_keys"("key");
CREATE TABLE IF NOT EXISTS "flow_user_inputs"(
  "id" integer primary key autoincrement not null,
  "flow_id" varchar not null,
  "user_id" varchar not null,
  "input" text,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("flow_id") references "flows"("id") on delete cascade,
  foreign key("user_id") references "users"("id") on delete cascade
);
CREATE UNIQUE INDEX "flow_user_inputs_flow_id_user_id_unique" on "flow_user_inputs"(
  "flow_id",
  "user_id"
);
CREATE TABLE IF NOT EXISTS "integration_repositories"(
  "id" integer primary key autoincrement not null,
  "integration_id" varchar not null,
  "external_id" varchar not null,
  "name" varchar not null,
  "full_name" varchar not null,
  "default_branch" varchar not null default 'main',
  "url" varchar,
  "metadata" text,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("integration_id") references "integrations"("id") on delete cascade
);
CREATE UNIQUE INDEX "integration_repositories_integration_id_external_id_unique" on "integration_repositories"(
  "integration_id",
  "external_id"
);
CREATE TABLE IF NOT EXISTS "mailbox_domains"(
  "id" integer primary key autoincrement not null,
  "workspace_id" varchar not null,
  "integration_id" varchar not null,
  "name" varchar not null,
  "is_verified" tinyint(1) not null default '0',
  "is_active" tinyint(1) not null default '1',
  "created_at" datetime,
  "updated_at" datetime,
  "stale" tinyint(1) not null default '0',
  foreign key("workspace_id") references "workspaces"("id") on delete cascade,
  foreign key("integration_id") references "integrations"("id") on delete cascade
);
CREATE UNIQUE INDEX "mailbox_domains_workspace_id_name_unique" on "mailbox_domains"(
  "workspace_id",
  "name"
);
CREATE TABLE IF NOT EXISTS "mailbox_emails"(
  "id" integer primary key autoincrement not null,
  "mailbox_id" varchar not null,
  "message_id" varchar,
  "from_address" varchar not null,
  "to_address" varchar not null,
  "subject" varchar,
  "date" datetime,
  "headers" text,
  "text_body" text,
  "html_body" text,
  "raw_size" integer not null default '0',
  "received_at" datetime not null default CURRENT_TIMESTAMP,
  "is_read" tinyint(1) not null default '0',
  "created_at" datetime,
  "updated_at" datetime,
  "ingestion_key" varchar,
  "sender_authentication" varchar check("sender_authentication" in('unverified')) not null default 'unverified',
  "delivery_status" varchar check("delivery_status" in('pending', 'awaiting_run', 'delivered', 'unmatched', 'failed')) not null default 'unmatched',
  "delivery_attempts" integer not null default '0',
  "delivery_last_error" text,
  "delivery_attempted_at" datetime,
  "delivered_at" datetime,
  "delivery_deadline_at" datetime,
  "payload_scrubbed_at" datetime,
  foreign key("mailbox_id") references "mailboxes"("id") on delete cascade
);
CREATE INDEX "mailbox_emails_mailbox_id_received_at_index" on "mailbox_emails"(
  "mailbox_id",
  "received_at"
);
CREATE TABLE IF NOT EXISTS "mailbox_watcher_rules"(
  "id" integer primary key autoincrement not null,
  "mailbox_watcher_id" varchar not null,
  "rule_group" integer not null default '0',
  "field" varchar not null,
  "operator" varchar not null,
  "value" varchar not null,
  "created_at" datetime not null default CURRENT_TIMESTAMP,
  foreign key("mailbox_watcher_id") references "mailbox_watchers"("id") on delete cascade
);
CREATE TABLE IF NOT EXISTS "flow_repository_links"(
  "id" integer primary key autoincrement not null,
  "flow_id" varchar not null,
  "integration_id" varchar,
  "repo_full_name" varchar not null default '',
  "branch" varchar not null default '',
  "file_path" varchar not null default 'nodeBody.js',
  "sync_trigger" varchar not null default 'push',
  "last_synced_at" datetime,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("flow_id") references "flows"("id") on delete cascade,
  foreign key("integration_id") references "integrations"("id") on delete set null
);
CREATE UNIQUE INDEX "flow_repository_links_flow_id_unique" on "flow_repository_links"(
  "flow_id"
);
CREATE TABLE IF NOT EXISTS "user_workspace"(
  "id" integer primary key autoincrement not null,
  "workspace_id" varchar not null,
  "user_id" varchar not null,
  "role" varchar check("role" in('admin', 'manager', 'member')) not null default 'member',
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("user_id") references users("id") on delete cascade on update no action,
  foreign key("workspace_id") references workspaces("id") on delete cascade on update no action
);
CREATE UNIQUE INDEX "user_workspace_workspace_id_user_id_unique" on "user_workspace"(
  "workspace_id",
  "user_id"
);
CREATE TABLE IF NOT EXISTS "workspaces"(
  "id" varchar not null,
  "name" varchar not null,
  "slug" varchar not null,
  "created_at" datetime,
  "updated_at" datetime,
  "icon_type" varchar not null default('emoji'),
  "icon_value" varchar,
  "icon_color" varchar,
  "icon_upload_path" varchar,
  "runs_retention_default" integer not null default('0'),
  "runs_retention_max" integer not null default('0'),
  "viewport_width" integer not null default('1280'),
  "viewport_height" integer not null default('720'),
  "allow_trigger_advertising" tinyint(1) not null default('1'),
  "owner_id" varchar not null,
  "require_two_factor" tinyint(1) not null default '0',
  "default_flow_code" text,
  "lookup_key" varchar,
  "default_flow_timeout_seconds" integer not null default '0',
  "max_flow_timeout_seconds" integer not null default '0',
  "max_retries_default" integer not null default '0',
  "max_retries_max" integer not null default '0',
  "default_flow_type" varchar not null default 'nodal',
  "default_flow_nodal_graph" text,
  "debug_log_object_depth" integer not null default '8',
  "debug_log_array_limit" integer not null default '100',
  "expires_at" datetime,
  "keyboard_speed" integer not null default '100',
  "default_user_agent" varchar,
  "default_language" varchar,
  "flow_run_access_follows_visibility" tinyint(1) not null default '0',
  "click_markers_enabled" tinyint(1) not null default '1',
  foreign key("owner_id") references "users"("id") on delete restrict,
  primary key("id")
);
CREATE UNIQUE INDEX "workspaces_slug_unique" on "workspaces"("slug");
CREATE TABLE IF NOT EXISTS "workspace_teams"(
  "id" varchar not null,
  "workspace_id" varchar not null,
  "name" varchar not null,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("workspace_id") references "workspaces"("id") on delete cascade,
  primary key("id")
);
CREATE UNIQUE INDEX "workspace_teams_workspace_id_name_unique" on "workspace_teams"(
  "workspace_id",
  "name"
);
CREATE UNIQUE INDEX "workspace_teams_id_workspace_id_unique" on "workspace_teams"(
  "id",
  "workspace_id"
);
CREATE TABLE IF NOT EXISTS "team_user"(
  "id" integer primary key autoincrement not null,
  "team_id" varchar not null,
  "user_id" varchar not null,
  "workspace_id" varchar not null,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("team_id") references "workspace_teams"("id") on delete cascade,
  foreign key("user_id") references "users"("id") on delete cascade,
  foreign key("team_id", "workspace_id") references "workspace_teams"("id", "workspace_id") on delete cascade,
  foreign key("user_id", "workspace_id") references "user_workspace"("user_id", "workspace_id") on delete cascade
);
CREATE UNIQUE INDEX "team_user_team_id_user_id_unique" on "team_user"(
  "team_id",
  "user_id"
);
CREATE INDEX "team_user_user_id_team_id_index" on "team_user"(
  "user_id",
  "team_id"
);
CREATE TABLE IF NOT EXISTS "notification_channels"(
  "id" varchar not null,
  "workspace_id" varchar not null,
  "user_id" varchar not null,
  "name" varchar not null,
  "provider" varchar not null,
  "config" text,
  "is_active" tinyint(1) not null default('1'),
  "scope" varchar not null default('user'),
  "group" varchar,
  "created_at" datetime,
  "updated_at" datetime,
  "messenger_integration_id" varchar,
  "team_id" varchar,
  "stale" tinyint(1) not null default '0',
  foreign key("messenger_integration_id") references integrations("id") on delete set null on update no action,
  foreign key("workspace_id") references workspaces("id") on delete cascade on update no action,
  foreign key("user_id") references users("id") on delete cascade on update no action,
  foreign key("team_id") references "workspace_teams"("id") on delete set null,
  primary key("id")
);
CREATE INDEX "notification_channels_workspace_id_index" on "notification_channels"(
  "workspace_id"
);
CREATE TABLE IF NOT EXISTS "user_variables"(
  "id" varchar not null,
  "user_id" varchar not null,
  "workspace_id" varchar not null,
  "key" varchar not null,
  "value" text not null,
  "type" varchar not null default('text'),
  "scope" varchar not null default('user'),
  "group" varchar,
  "created_at" datetime,
  "updated_at" datetime,
  "vault_provider" varchar,
  "vault_integration_id" varchar,
  "vault_vault_id" varchar,
  "vault_item_id" varchar,
  "vault_field_label" varchar,
  "vault_field_type" varchar,
  "vault_vault_name" varchar,
  "vault_item_name" varchar,
  "team_id" varchar,
  "stale" tinyint(1) not null default '0',
  foreign key("vault_integration_id") references integrations("id") on delete set null on update no action,
  foreign key("user_id") references users("id") on delete cascade on update no action,
  foreign key("workspace_id") references workspaces("id") on delete cascade on update no action,
  foreign key("team_id") references "workspace_teams"("id") on delete set null,
  primary key("id")
);
CREATE TABLE IF NOT EXISTS "folders"(
  "id" varchar not null,
  "name" varchar not null,
  "workspace_id" varchar not null,
  "parent_id" varchar,
  "sort_order" integer not null default('0'),
  "created_at" datetime,
  "updated_at" datetime,
  "is_shared" tinyint(1) not null default('0'),
  "owner_id" varchar,
  "team_id" varchar,
  foreign key("owner_id") references users("id") on delete set null on update no action,
  foreign key("workspace_id") references workspaces("id") on delete cascade on update no action,
  foreign key("parent_id") references folders("id") on delete cascade on update no action,
  foreign key("team_id") references "workspace_teams"("id") on delete set null,
  primary key("id")
);
CREATE INDEX "folders_workspace_id_parent_id_index" on "folders"(
  "workspace_id",
  "parent_id"
);
CREATE TABLE IF NOT EXISTS "integrations"(
  "id" varchar not null,
  "workspace_id" varchar not null,
  "user_id" varchar not null,
  "category" varchar not null,
  "provider" varchar not null,
  "name" varchar not null,
  "config" text,
  "is_active" tinyint(1) not null default('1'),
  "created_at" datetime,
  "updated_at" datetime,
  "scope" varchar not null default('owner'),
  "team_id" varchar,
  "stale" tinyint(1) not null default '0',
  "webhook_id" varchar,
  foreign key("user_id") references users("id") on delete cascade on update no action,
  foreign key("workspace_id") references workspaces("id") on delete cascade on update no action,
  foreign key("team_id") references "workspace_teams"("id") on delete set null,
  primary key("id")
);
CREATE TABLE IF NOT EXISTS "flow_actions"(
  "id" varchar not null,
  "flow_id" varchar not null,
  "user_id" varchar not null,
  "type" varchar not null,
  "label" varchar not null,
  "config" text,
  "is_active" tinyint(1) not null default('1'),
  "is_public" tinyint(1) not null default('0'),
  "fire_on_error" tinyint(1) not null default('0'),
  "last_triggered_at" datetime,
  "created_at" datetime,
  "updated_at" datetime,
  "export_artifacts_screenshots" tinyint(1),
  "export_artifacts_downloads" tinyint(1),
  "export_artifacts_recording" tinyint(1),
  "scope" varchar not null default 'owner',
  "team_id" varchar,
  "group" varchar,
  foreign key("user_id") references users("id") on delete cascade on update no action,
  foreign key("flow_id") references flows("id") on delete cascade on update no action,
  foreign key("team_id") references "workspace_teams"("id") on delete set null,
  primary key("id")
);
CREATE INDEX "flow_actions_flow_id_user_id_index" on "flow_actions"(
  "flow_id",
  "user_id"
);
CREATE TABLE IF NOT EXISTS "mailbox_watchers"(
  "id" varchar not null,
  "flow_id" varchar not null,
  "mailbox_id" varchar not null,
  "name" varchar not null,
  "extract_enabled" tinyint(1) not null default('0'),
  "extract_expression" varchar,
  "is_active" tinyint(1) not null default('1'),
  "created_at" datetime,
  "updated_at" datetime,
  "user_id" varchar,
  "scope" varchar not null default 'owner',
  "team_id" varchar,
  "group" varchar,
  "timeout" integer,
  "extract_mode" varchar not null default 'regex',
  "stale" tinyint(1) not null default '0',
  foreign key("mailbox_id") references mailboxes("id") on delete cascade on update no action,
  foreign key("flow_id") references flows("id") on delete cascade on update no action,
  foreign key("user_id") references "users"("id") on delete set null,
  foreign key("team_id") references "workspace_teams"("id") on delete set null,
  primary key("id")
);
CREATE TABLE IF NOT EXISTS "private_libraries"(
  "id" integer primary key autoincrement not null,
  "workspace_id" varchar not null,
  "user_id" varchar,
  "team_id" varchar,
  "label" varchar not null,
  "description" text,
  "url" varchar not null,
  "visibility" varchar not null default 'owner',
  "group" varchar,
  "repo" varchar,
  "branch" varchar not null default 'main',
  "manifest" text,
  "cached_at" datetime,
  "last_error" text,
  "created_at" datetime,
  "updated_at" datetime,
  "stale" tinyint(1) not null default '0',
  foreign key("workspace_id") references "workspaces"("id") on delete cascade,
  foreign key("user_id") references "users"("id") on delete set null,
  foreign key("team_id") references "workspace_teams"("id") on delete set null
);
CREATE INDEX "private_libraries_workspace_id_visibility_index" on "private_libraries"(
  "workspace_id",
  "visibility"
);
CREATE INDEX "private_libraries_workspace_id_user_id_index" on "private_libraries"(
  "workspace_id",
  "user_id"
);
CREATE INDEX "private_libraries_workspace_id_team_id_index" on "private_libraries"(
  "workspace_id",
  "team_id"
);
CREATE INDEX "private_libraries_stale_index" on "private_libraries"("stale");
CREATE TABLE IF NOT EXISTS "oauth_auth_codes"(
  "id" varchar not null,
  "user_id" varchar not null,
  "client_id" varchar not null,
  "scopes" text,
  "revoked" tinyint(1) not null,
  "expires_at" datetime,
  primary key("id")
);
CREATE INDEX "oauth_auth_codes_user_id_index" on "oauth_auth_codes"("user_id");
CREATE TABLE IF NOT EXISTS "oauth_access_tokens"(
  "id" varchar not null,
  "user_id" varchar,
  "client_id" varchar not null,
  "name" varchar,
  "scopes" text,
  "revoked" tinyint(1) not null,
  "created_at" datetime,
  "updated_at" datetime,
  "expires_at" datetime,
  primary key("id")
);
CREATE INDEX "oauth_access_tokens_user_id_index" on "oauth_access_tokens"(
  "user_id"
);
CREATE TABLE IF NOT EXISTS "oauth_refresh_tokens"(
  "id" varchar not null,
  "access_token_id" varchar not null,
  "revoked" tinyint(1) not null,
  "expires_at" datetime,
  primary key("id")
);
CREATE INDEX "oauth_refresh_tokens_access_token_id_index" on "oauth_refresh_tokens"(
  "access_token_id"
);
CREATE TABLE IF NOT EXISTS "oauth_clients"(
  "id" varchar not null,
  "owner_type" varchar,
  "owner_id" varchar,
  "name" varchar not null,
  "secret" varchar,
  "provider" varchar,
  "redirect_uris" text not null,
  "grant_types" text not null,
  "revoked" tinyint(1) not null,
  "created_at" datetime,
  "updated_at" datetime,
  primary key("id")
);
CREATE INDEX "oauth_clients_owner_type_owner_id_index" on "oauth_clients"(
  "owner_type",
  "owner_id"
);
CREATE TABLE IF NOT EXISTS "oauth_device_codes"(
  "id" varchar not null,
  "user_id" varchar,
  "client_id" varchar not null,
  "user_code" varchar not null,
  "scopes" text not null,
  "revoked" tinyint(1) not null,
  "user_approved_at" datetime,
  "last_polled_at" datetime,
  "expires_at" datetime,
  primary key("id")
);
CREATE INDEX "oauth_device_codes_user_id_index" on "oauth_device_codes"(
  "user_id"
);
CREATE INDEX "oauth_device_codes_client_id_index" on "oauth_device_codes"(
  "client_id"
);
CREATE UNIQUE INDEX "oauth_device_codes_user_code_unique" on "oauth_device_codes"(
  "user_code"
);
CREATE TABLE IF NOT EXISTS "workspace_mcp_settings"(
  "id" integer primary key autoincrement not null,
  "workspace_id" varchar not null,
  "enabled" tinyint(1) not null default '1',
  "include_unexposed_flow_previews" tinyint(1) not null default '1',
  "created_at" datetime,
  "updated_at" datetime,
  "enabled_tools" text,
  "stale" tinyint(1) not null default '0',
  foreign key("workspace_id") references "workspaces"("id") on delete cascade
);
CREATE UNIQUE INDEX "workspace_mcp_settings_workspace_id_unique" on "workspace_mcp_settings"(
  "workspace_id"
);
CREATE TABLE IF NOT EXISTS "mcp_access_tokens"(
  "id" integer primary key autoincrement not null,
  "workspace_id" varchar not null,
  "user_id" varchar not null,
  "name" varchar not null,
  "token_hash" varchar not null,
  "token_preview" varchar not null,
  "last_used_at" datetime,
  "revoked_at" datetime,
  "created_at" datetime,
  "updated_at" datetime,
  "stale" tinyint(1) not null default '0',
  "broker_created" tinyint(1) not null default '0',
  foreign key("workspace_id") references "workspaces"("id") on delete cascade,
  foreign key("user_id") references "users"("id") on delete cascade
);
CREATE INDEX "mcp_access_tokens_workspace_id_user_id_index" on "mcp_access_tokens"(
  "workspace_id",
  "user_id"
);
CREATE UNIQUE INDEX "mcp_access_tokens_token_hash_unique" on "mcp_access_tokens"(
  "token_hash"
);
CREATE INDEX "mcp_access_tokens_revoked_at_index" on "mcp_access_tokens"(
  "revoked_at"
);
CREATE TABLE IF NOT EXISTS "mcp_oauth_connections"(
  "id" integer primary key autoincrement not null,
  "workspace_id" varchar not null,
  "user_id" varchar not null,
  "oauth_client_id" varchar not null,
  "oauth_access_token_id" varchar not null,
  "client_name" varchar not null,
  "last_used_at" datetime,
  "revoked_at" datetime,
  "created_at" datetime,
  "updated_at" datetime,
  "stale" tinyint(1) not null default '0',
  foreign key("workspace_id") references "workspaces"("id") on delete cascade,
  foreign key("user_id") references "users"("id") on delete cascade
);
CREATE INDEX "mcp_oauth_connections_workspace_id_user_id_index" on "mcp_oauth_connections"(
  "workspace_id",
  "user_id"
);
CREATE INDEX "mcp_oauth_connections_oauth_client_id_index" on "mcp_oauth_connections"(
  "oauth_client_id"
);
CREATE UNIQUE INDEX "mcp_oauth_connections_oauth_access_token_id_unique" on "mcp_oauth_connections"(
  "oauth_access_token_id"
);
CREATE INDEX "mcp_oauth_connections_revoked_at_index" on "mcp_oauth_connections"(
  "revoked_at"
);
CREATE TABLE IF NOT EXISTS "users"(
  "id" varchar not null,
  "name" varchar not null,
  "email" varchar not null,
  "avatar_path" varchar,
  "email_verified_at" datetime,
  "password" varchar not null,
  "role" varchar not null default('member'),
  "remember_token" varchar,
  "created_at" datetime,
  "updated_at" datetime,
  "timezone" varchar not null default('UTC'),
  "explorer_view_mode" varchar not null default('grid'),
  "icon_type" varchar not null default('color'),
  "icon_value" varchar,
  "icon_color" varchar,
  "two_factor_secret" text,
  "two_factor_recovery_codes" text,
  "two_factor_confirmed_at" datetime,
  "can_create_workspace" tinyint(1) not null default('1'),
  "google_id" varchar,
  "github_id" varchar,
  "last_workspace_id" varchar,
  "onboarding_versions" text,
  foreign key("last_workspace_id") references "workspaces"("id") on delete set null,
  primary key("id")
);
CREATE UNIQUE INDEX "users_email_unique" on "users"("email");
CREATE UNIQUE INDEX "users_github_id_unique" on "users"("github_id");
CREATE UNIQUE INDEX "users_google_id_unique" on "users"("google_id");
CREATE INDEX "integrations_stale_index" on "integrations"("stale");
CREATE INDEX "notification_channels_stale_index" on "notification_channels"(
  "stale"
);
CREATE INDEX "workspace_mcp_settings_stale_index" on "workspace_mcp_settings"(
  "stale"
);
CREATE INDEX "mcp_access_tokens_stale_index" on "mcp_access_tokens"("stale");
CREATE INDEX "mcp_oauth_connections_stale_index" on "mcp_oauth_connections"(
  "stale"
);
CREATE INDEX "user_variables_stale_index" on "user_variables"("stale");
CREATE INDEX "mailbox_domains_stale_index" on "mailbox_domains"("stale");
CREATE INDEX "mailbox_watchers_stale_index" on "mailbox_watchers"("stale");
CREATE UNIQUE INDEX "workspaces_lookup_key_unique" on "workspaces"(
  "lookup_key"
);
CREATE TABLE IF NOT EXISTS "email_auth_challenges"(
  "id" varchar not null,
  "email" varchar not null,
  "intent" varchar not null,
  "context" text,
  "pin_hash" varchar not null,
  "token_hash" varchar not null,
  "attempts" integer not null default '0',
  "ip_address" varchar,
  "expires_at" datetime not null,
  "last_sent_at" datetime not null,
  "consumed_at" datetime,
  "created_at" datetime,
  "updated_at" datetime,
  primary key("id")
);
CREATE INDEX "email_auth_challenges_email_consumed_at_index" on "email_auth_challenges"(
  "email",
  "consumed_at"
);
CREATE INDEX "email_auth_challenges_email_index" on "email_auth_challenges"(
  "email"
);
CREATE UNIQUE INDEX users_email_lower_unique ON users(LOWER(email));
CREATE TABLE IF NOT EXISTS "mailbox_run_messages"(
  "id" integer primary key autoincrement not null,
  "flow_run_id" integer not null,
  "mailbox_email_id" integer,
  "mailbox_watcher_id" varchar,
  "watcher_name" varchar not null,
  "payload" text not null,
  "status" varchar check("status" in('pending', 'claimed', 'consumed', 'expired')) not null default 'pending',
  "attempts" integer not null default '0',
  "claim_token_hash" varchar,
  "claimed_at" datetime,
  "lease_expires_at" datetime,
  "consumed_at" datetime,
  "expires_at" datetime not null,
  "expired_at" datetime,
  "payload_scrubbed_at" datetime,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("flow_run_id") references "flow_runs"("id") on delete cascade,
  foreign key("mailbox_email_id") references "mailbox_emails"("id") on delete set null,
  foreign key("mailbox_watcher_id") references "mailbox_watchers"("id") on delete set null
);
CREATE INDEX "mailbox_run_messages_claim_index" on "mailbox_run_messages"(
  "flow_run_id",
  "watcher_name",
  "status",
  "created_at"
);
CREATE INDEX "mailbox_run_messages_status_lease_expires_at_index" on "mailbox_run_messages"(
  "status",
  "lease_expires_at"
);
CREATE INDEX "mailbox_run_messages_expiry_index" on "mailbox_run_messages"(
  "flow_run_id",
  "status",
  "expires_at"
);
CREATE INDEX "mailbox_run_messages_consumed_retention_index" on "mailbox_run_messages"(
  "status",
  "consumed_at"
);
CREATE INDEX "mailbox_run_messages_expired_retention_index" on "mailbox_run_messages"(
  "status",
  "expired_at"
);
CREATE INDEX "mailbox_run_messages_mailbox_email_id_index" on "mailbox_run_messages"(
  "mailbox_email_id"
);
CREATE INDEX "mailbox_run_messages_mailbox_watcher_id_index" on "mailbox_run_messages"(
  "mailbox_watcher_id"
);
CREATE UNIQUE INDEX "mailbox_run_messages_delivery_unique" on "mailbox_run_messages"(
  "flow_run_id",
  "mailbox_email_id",
  "mailbox_watcher_id"
);
CREATE TABLE IF NOT EXISTS "mailbox_run_watchers"(
  "id" integer primary key autoincrement not null,
  "flow_run_id" integer not null,
  "mailbox_watcher_id" varchar,
  "mailbox_id" varchar,
  "watcher_name" varchar not null,
  "authorized_at" datetime not null,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("flow_run_id") references "flow_runs"("id") on delete cascade,
  foreign key("mailbox_watcher_id") references "mailbox_watchers"("id") on delete set null,
  foreign key("mailbox_id") references "mailboxes"("id") on delete set null
);
CREATE UNIQUE INDEX "mailbox_run_watchers_run_name_unique" on "mailbox_run_watchers"(
  "flow_run_id",
  "watcher_name"
);
CREATE INDEX "mailbox_run_watchers_mailbox_watcher_id_flow_run_id_index" on "mailbox_run_watchers"(
  "mailbox_watcher_id",
  "flow_run_id"
);
CREATE UNIQUE INDEX "mailbox_emails_ingestion_unique" on "mailbox_emails"(
  "mailbox_id",
  "ingestion_key"
);
CREATE INDEX "mailbox_emails_delivery_retry_index" on "mailbox_emails"(
  "delivery_status",
  "delivery_attempted_at"
);
CREATE INDEX "mailbox_emails_payload_retention_index" on "mailbox_emails"(
  "payload_scrubbed_at",
  "received_at"
);
CREATE TABLE IF NOT EXISTS "identity_providers"(
  "id" integer primary key autoincrement not null,
  "type" varchar not null,
  "name" varchar not null,
  "config" text not null,
  "is_enabled" tinyint(1) not null default '0',
  "jit_enabled" tinyint(1) not null default '0',
  "validated_at" datetime,
  "created_at" datetime,
  "updated_at" datetime
);
CREATE UNIQUE INDEX "identity_providers_type_unique" on "identity_providers"(
  "type"
);
CREATE TABLE IF NOT EXISTS "user_external_identities"(
  "id" integer primary key autoincrement not null,
  "user_id" varchar not null,
  "identity_provider_id" integer not null,
  "external_subject" text not null,
  "external_subject_hash" varchar not null,
  "email_snapshot" varchar,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("user_id") references "users"("id") on delete cascade,
  foreign key("identity_provider_id") references "identity_providers"("id") on delete cascade
);
CREATE UNIQUE INDEX "external_identity_provider_subject_unique" on "user_external_identities"(
  "identity_provider_id",
  "external_subject_hash"
);
CREATE UNIQUE INDEX "external_identity_user_provider_unique" on "user_external_identities"(
  "user_id",
  "identity_provider_id"
);
CREATE TABLE IF NOT EXISTS "sso_registration_requests"(
  "id" integer primary key autoincrement not null,
  "registration_request_id" integer not null,
  "identity_provider_id" integer not null,
  "external_subject" text not null,
  "external_subject_hash" varchar not null,
  "username" varchar,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("registration_request_id") references "registration_requests"("id") on delete cascade,
  foreign key("identity_provider_id") references "identity_providers"("id") on delete cascade
);
CREATE UNIQUE INDEX "sso_registration_provider_subject_unique" on "sso_registration_requests"(
  "identity_provider_id",
  "external_subject_hash"
);
CREATE UNIQUE INDEX "sso_registration_requests_registration_request_id_unique" on "sso_registration_requests"(
  "registration_request_id"
);
CREATE TABLE IF NOT EXISTS "registration_requests"(
  "id" integer primary key autoincrement not null,
  "name" varchar not null,
  "email" varchar not null,
  "password" varchar,
  "email_verified_at" datetime,
  "created_at" datetime,
  "updated_at" datetime,
  "origin" varchar check("origin" in('password', 'email', 'sso')) not null
);
CREATE UNIQUE INDEX "registration_requests_email_unique" on "registration_requests"(
  "email"
);
CREATE INDEX "registration_requests_origin_index" on "registration_requests"(
  "origin"
);
CREATE TABLE IF NOT EXISTS "flow_run_artifacts"(
  "id" integer primary key autoincrement not null,
  "flow_run_id" integer not null,
  "type" varchar not null,
  "relative_path" varchar not null,
  "storage_path" text not null,
  "disk" varchar not null,
  "size_bytes" integer not null,
  "mime_type" varchar,
  "checksum_sha256" varchar,
  "status" varchar not null,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("flow_run_id") references "flow_runs"("id") on delete cascade
);
CREATE UNIQUE INDEX "flow_run_artifacts_run_type_path_unique" on "flow_run_artifacts"(
  "flow_run_id",
  "type",
  "relative_path"
);
CREATE INDEX "flow_run_artifacts_run_type_status_index" on "flow_run_artifacts"(
  "flow_run_id",
  "type",
  "status"
);
CREATE TABLE IF NOT EXISTS "stored_uploads"(
  "id" integer primary key autoincrement not null,
  "path" varchar not null,
  "storage_path" text not null,
  "disk" varchar not null,
  "size_bytes" integer not null,
  "mime_type" varchar,
  "checksum_sha256" varchar not null,
  "status" varchar not null,
  "created_at" datetime,
  "updated_at" datetime
);
CREATE INDEX "stored_uploads_disk_status_index" on "stored_uploads"(
  "disk",
  "status"
);
CREATE UNIQUE INDEX "stored_uploads_path_unique" on "stored_uploads"("path");
CREATE TABLE IF NOT EXISTS "storage_deletions"(
  "id" integer primary key autoincrement not null,
  "disk" varchar not null,
  "storage_path" text not null,
  "attempts" integer not null default '0',
  "last_error" text,
  "created_at" datetime,
  "updated_at" datetime
);
CREATE INDEX "storage_deletions_attempts_created_at_index" on "storage_deletions"(
  "attempts",
  "created_at"
);
CREATE TABLE IF NOT EXISTS "mailboxes"(
  "id" varchar not null,
  "workspace_id" varchar not null,
  "domain_id" integer not null,
  "slug" varchar not null,
  "description" varchar,
  "is_active" tinyint(1) not null default('1'),
  "created_at" datetime,
  "updated_at" datetime,
  "user_id" varchar,
  "scope" varchar not null default('workspace'),
  "team_id" varchar,
  "group" varchar,
  "stale" tinyint(1) not null default('0'),
  "address" varchar not null,
  foreign key("team_id") references workspace_teams("id") on delete set null on update no action,
  foreign key("domain_id") references mailbox_domains("id") on delete cascade on update no action,
  foreign key("workspace_id") references workspaces("id") on delete cascade on update no action,
  foreign key("user_id") references users("id") on delete set null on update no action,
  primary key("id")
);
CREATE UNIQUE INDEX "mailboxes_domain_id_slug_unique" on "mailboxes"(
  "domain_id",
  "slug"
);
CREATE INDEX "mailboxes_stale_index" on "mailboxes"("stale");
CREATE UNIQUE INDEX "mailboxes_address_unique" on "mailboxes"("address");
CREATE TABLE IF NOT EXISTS "ai_models"(
  "id" varchar not null,
  "workspace_id" varchar not null,
  "user_id" varchar not null,
  "ai_integration_id" varchar not null,
  "ai_model_id" varchar not null,
  "capabilities" text not null,
  "name" varchar not null,
  "group" varchar,
  "is_active" tinyint(1) not null default('1'),
  "stale" tinyint(1) not null default('0'),
  "created_at" datetime,
  "updated_at" datetime,
  "scope" varchar not null default 'user',
  "team_id" varchar,
  foreign key("ai_integration_id") references integrations("id") on delete restrict on update no action,
  foreign key("user_id") references users("id") on delete cascade on update no action,
  foreign key("workspace_id") references workspaces("id") on delete cascade on update no action,
  foreign key("team_id") references "workspace_teams"("id") on delete set null,
  primary key("id")
);
CREATE INDEX "ai_models_stale_index" on "ai_models"("stale");
CREATE INDEX "ai_models_workspace_id_ai_integration_id_index" on "ai_models"(
  "workspace_id",
  "ai_integration_id"
);
CREATE TABLE IF NOT EXISTS "flow_user_cookie_jars"(
  "id" integer primary key autoincrement not null,
  "flow_id" varchar not null,
  "user_id" varchar not null,
  "jar_name" varchar not null,
  "cookies" text not null,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("flow_id") references "flows"("id") on delete cascade,
  foreign key("user_id") references "users"("id") on delete cascade
);
CREATE UNIQUE INDEX "flow_user_cookie_jars_flow_id_user_id_jar_name_unique" on "flow_user_cookie_jars"(
  "flow_id",
  "user_id",
  "jar_name"
);
CREATE TABLE IF NOT EXISTS "run_cycle_usages"(
  "id" integer primary key autoincrement not null,
  "starts_at" datetime not null,
  "ends_at" datetime not null,
  "used" integer not null default '0',
  "created_at" datetime,
  "updated_at" datetime
);
CREATE UNIQUE INDEX "run_cycle_usages_starts_at_ends_at_unique" on "run_cycle_usages"(
  "starts_at",
  "ends_at"
);
CREATE UNIQUE INDEX "integrations_webhook_id_unique" on "integrations"(
  "webhook_id"
);
CREATE TABLE IF NOT EXISTS "telescope_entries"(
  "sequence" integer primary key autoincrement not null,
  "uuid" varchar not null,
  "batch_id" varchar not null,
  "family_hash" varchar,
  "should_display_on_index" tinyint(1) not null default '1',
  "type" varchar not null,
  "content" text not null,
  "created_at" datetime
);
CREATE UNIQUE INDEX "telescope_entries_uuid_unique" on "telescope_entries"(
  "uuid"
);
CREATE INDEX "telescope_entries_batch_id_index" on "telescope_entries"(
  "batch_id"
);
CREATE INDEX "telescope_entries_family_hash_index" on "telescope_entries"(
  "family_hash"
);
CREATE INDEX "telescope_entries_created_at_index" on "telescope_entries"(
  "created_at"
);
CREATE INDEX "telescope_entries_type_should_display_on_index_index" on "telescope_entries"(
  "type",
  "should_display_on_index"
);
CREATE TABLE IF NOT EXISTS "telescope_entries_tags"(
  "entry_uuid" varchar not null,
  "tag" varchar not null,
  foreign key("entry_uuid") references "telescope_entries"("uuid") on delete cascade,
  primary key("entry_uuid", "tag")
);
CREATE INDEX "telescope_entries_tags_tag_index" on "telescope_entries_tags"(
  "tag"
);
CREATE TABLE IF NOT EXISTS "telescope_monitoring"(
  "tag" varchar not null,
  primary key("tag")
);
CREATE TABLE IF NOT EXISTS "flow_versions"(
  "id" integer primary key autoincrement not null,
  "flow_id" varchar not null,
  "version" integer not null,
  "code" text,
  "nodal_graph" text,
  "flow_type" varchar not null default 'code',
  "published_by" varchar,
  "published_at" datetime not null,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("flow_id") references "flows"("id") on delete cascade,
  foreign key("published_by") references "users"("id") on delete set null
);
CREATE UNIQUE INDEX "flow_versions_flow_id_version_unique" on "flow_versions"(
  "flow_id",
  "version"
);
CREATE TABLE IF NOT EXISTS "flow_runs"(
  "id" integer primary key autoincrement not null,
  "flow_id" varchar not null,
  "triggered_by" varchar,
  "trigger_type" varchar not null default('manual'),
  "status" varchar not null default('pending'),
  "input" text,
  "output" text,
  "error_message" text,
  "console_logs" text,
  "code_snapshot" text,
  "duration_ms" integer,
  "screenshots_count" integer not null default('0'),
  "downloads_count" integer not null default('0'),
  "created_at" datetime,
  "updated_at" datetime,
  "has_recording" tinyint(1) not null default('0'),
  "webhook_info" text,
  "resolved_secrets" text,
  "trigger_id" varchar,
  "action_results" text,
  "legend" varchar,
  "meta" text,
  "running_at" datetime,
  "action_logs" text,
  "internal_meta" text,
  "runtime_wait_id" varchar,
  "runtime_waiting_at" datetime,
  "runtime_continue_requested_at" datetime,
  "runtime_consumed_wait_id" varchar,
  "runtime_consumed_at" datetime,
  "cancellation_requested_at" datetime,
  "is_production" tinyint(1) not null default('0'),
  "manual_run_score_audit" text,
  "queue_index" integer,
  "flow_version_id" integer,
  "runtime_validation_message" text,
  "proxy_snapshot" text,
  "recording_size_bytes" integer not null default '0',
  "screenshots_size_bytes" integer not null default '0',
  "downloads_size_bytes" integer not null default '0',
  "flow_data_size_bytes" integer not null default '0',
  "console_logs_size_bytes" integer not null default '0',
  "storage_size_bytes" integer not null default '0',
  "sniff_bodies_size_bytes" integer not null default '0',
  foreign key("trigger_id") references flow_triggers("id") on delete set null on update no action,
  foreign key("flow_id") references flows("id") on delete cascade on update no action,
  foreign key("triggered_by") references users("id") on delete set null on update no action,
  foreign key("flow_version_id") references "flow_versions"("id") on delete set null
);
CREATE INDEX "flow_runs_flow_id_status_index" on "flow_runs"(
  "flow_id",
  "status"
);
CREATE INDEX "flow_runs_production_cycle_index" on "flow_runs"(
  "is_production",
  "created_at"
);
CREATE UNIQUE INDEX "flow_runs_runtime_wait_id_unique" on "flow_runs"(
  "runtime_wait_id"
);
CREATE INDEX "flow_runs_status_queue_index_index" on "flow_runs"(
  "status",
  "queue_index"
);
CREATE INDEX "workspaces_expires_at_index" on "workspaces"("expires_at");
CREATE TABLE IF NOT EXISTS "workspace_invitations"(
  "id" integer primary key autoincrement not null,
  "workspace_id" varchar not null,
  "invited_by" varchar not null,
  "email" varchar not null,
  "role" varchar not null default('member'),
  "token" varchar not null,
  "expires_at" datetime not null,
  "created_at" datetime,
  "updated_at" datetime,
  "can_create_workspace" tinyint(1) not null default('1'),
  "registration_name" varchar,
  "registration_password" varchar,
  "registration_submitted_at" datetime,
  "registration_email_verified_at" datetime,
  "team_id" varchar,
  foreign key("invited_by") references users("id") on delete cascade on update no action,
  foreign key("workspace_id") references workspaces("id") on delete cascade on update no action,
  foreign key("team_id") references "workspace_teams"("id") on delete cascade
);
CREATE INDEX "workspace_invitations_email_workspace_id_index" on "workspace_invitations"(
  "email",
  "workspace_id"
);
CREATE UNIQUE INDEX "workspace_invitations_token_unique" on "workspace_invitations"(
  "token"
);
CREATE UNIQUE INDEX "workspace_invitations_workspace_email_lower_unique" on "workspace_invitations"(
  "workspace_id"
);
CREATE TABLE IF NOT EXISTS "workspace_proxies"(
  "id" integer primary key autoincrement not null,
  "workspace_id" varchar not null,
  "user_id" varchar,
  "team_id" varchar,
  "label" varchar not null,
  "visibility" varchar not null default 'owner',
  "group" varchar,
  "scheme" varchar not null,
  "host" varchar not null,
  "port" integer not null,
  "username" text,
  "password" text,
  "created_at" datetime,
  "updated_at" datetime,
  "country_code" varchar,
  "managed_by_env" tinyint(1) not null default '0',
  "managed_key" varchar,
  foreign key("workspace_id") references "workspaces"("id") on delete cascade,
  foreign key("user_id") references "users"("id") on delete set null,
  foreign key("team_id") references "workspace_teams"("id") on delete restrict
);
CREATE UNIQUE INDEX "workspace_proxies_workspace_id_label_unique" on "workspace_proxies"(
  "workspace_id",
  "label"
);
CREATE INDEX "workspace_proxies_workspace_id_id_index" on "workspace_proxies"(
  "workspace_id",
  "id"
);
CREATE INDEX "workspace_proxies_workspace_id_visibility_index" on "workspace_proxies"(
  "workspace_id",
  "visibility"
);
CREATE INDEX "workspace_proxies_workspace_id_user_id_index" on "workspace_proxies"(
  "workspace_id",
  "user_id"
);
CREATE INDEX "workspace_proxies_workspace_id_team_id_index" on "workspace_proxies"(
  "workspace_id",
  "team_id"
);
CREATE TABLE IF NOT EXISTS "data_tables"(
  "id" varchar not null,
  "workspace_id" varchar not null,
  "user_id" varchar not null,
  "team_id" varchar,
  "name" varchar not null,
  "description" text,
  "visibility" varchar not null default 'owner',
  "physical_name" varchar not null,
  "created_at" datetime,
  "updated_at" datetime,
  "group" varchar,
  foreign key("workspace_id") references "workspaces"("id") on delete cascade,
  foreign key("user_id") references "users"("id") on delete cascade,
  foreign key("team_id") references "workspace_teams"("id") on delete set null,
  primary key("id")
);
CREATE INDEX "data_tables_workspace_id_visibility_index" on "data_tables"(
  "workspace_id",
  "visibility"
);
CREATE INDEX "data_tables_workspace_id_user_id_index" on "data_tables"(
  "workspace_id",
  "user_id"
);
CREATE INDEX "data_tables_workspace_id_team_id_index" on "data_tables"(
  "workspace_id",
  "team_id"
);
CREATE UNIQUE INDEX "data_tables_physical_name_unique" on "data_tables"(
  "physical_name"
);
CREATE TABLE IF NOT EXISTS "data_table_columns"(
  "id" varchar not null,
  "data_table_id" varchar not null,
  "name" varchar not null,
  "type" varchar not null,
  "position" integer not null,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("data_table_id") references "data_tables"("id") on delete cascade,
  primary key("id")
);
CREATE UNIQUE INDEX "data_table_columns_data_table_id_name_unique" on "data_table_columns"(
  "data_table_id",
  "name"
);
CREATE UNIQUE INDEX "data_table_columns_data_table_id_position_unique" on "data_table_columns"(
  "data_table_id",
  "position"
);
CREATE INDEX "data_tables_workspace_id_group_index" on "data_tables"(
  "workspace_id",
  "group"
);
CREATE TABLE IF NOT EXISTS "snippet_versions"(
  "id" integer primary key autoincrement not null,
  "snippet_id" varchar not null,
  "version" integer not null,
  "args" text,
  "code" text,
  "snippet_type" varchar not null default 'code',
  "nodal_graph" text,
  "published_by" varchar,
  "published_at" datetime not null,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("snippet_id") references "snippets"("id") on delete cascade,
  foreign key("published_by") references "users"("id") on delete set null
);
CREATE UNIQUE INDEX "snippet_versions_snippet_id_version_unique" on "snippet_versions"(
  "snippet_id",
  "version"
);
CREATE TABLE IF NOT EXISTS "snippets"(
  "id" varchar not null,
  "workspace_id" varchar not null,
  "user_id" varchar,
  "label" varchar not null,
  "description" text,
  "code" text not null default(''),
  "is_active" tinyint(1) not null default('1'),
  "created_at" datetime,
  "updated_at" datetime,
  "scope" varchar not null default('owner'),
  "team_id" varchar,
  "args" varchar,
  "group" varchar,
  "library_external_id" integer,
  "library_external_key" varchar,
  "library_namespace" varchar,
  "library_reference" varchar,
  "library_source_path" varchar,
  "library_source_sha" varchar,
  "library_source_url" varchar,
  "library_imported_at" datetime,
  "stale" tinyint(1) not null default('0'),
  "snippet_type" varchar not null default('code'),
  "nodal_graph" text,
  "content_updated_at" datetime,
  "published_version_id" integer,
  foreign key("user_id") references users("id") on delete set null on update no action,
  foreign key("workspace_id") references workspaces("id") on delete cascade on update no action,
  foreign key("team_id") references workspace_teams("id") on delete set null on update no action,
  foreign key("published_version_id") references "snippet_versions"("id") on delete set null,
  primary key("id")
);
CREATE INDEX "snippets_library_namespace_library_reference_index" on "snippets"(
  "library_namespace",
  "library_reference"
);
CREATE INDEX "snippets_stale_index" on "snippets"("stale");
CREATE TABLE IF NOT EXISTS "flows"(
  "id" varchar not null,
  "name" varchar not null,
  "description" text,
  "code" text,
  "workspace_id" varchar not null,
  "folder_id" varchar,
  "owner_id" varchar not null,
  "is_published" tinyint(1) not null default('1'),
  "visibility" varchar not null default('owner'),
  "last_run_result" text,
  "last_run_at" datetime,
  "created_at" datetime,
  "updated_at" datetime,
  "timeout_seconds" integer not null default('300'),
  "max_retries" integer not null default('0'),
  "include_raw_output" tinyint(1) not null default('0'),
  "manual_input" text,
  "runs_retention_limit" integer,
  "viewport_width" integer,
  "viewport_height" integer,
  "default_inputs" text,
  "export_artifacts_screenshots" tinyint(1) not null default('1'),
  "export_artifacts_downloads" tinyint(1) not null default('1'),
  "icon_type" varchar not null default('emoji'),
  "icon_value" varchar,
  "icon_color" varchar,
  "icon_upload_path" varchar,
  "export_artifacts_recording" tinyint(1) not null default('1'),
  "source_type" varchar not null default('code'),
  "workspace_folder_id" varchar,
  "team_id" varchar,
  "include_input_in_output" tinyint(1) not null default('0'),
  "include_context_in_output" tinyint(1) not null default('1'),
  "readme" text,
  "cover_color" varchar,
  "always_success_response" tinyint(1) not null default('0'),
  "disable_web_security" tinyint(1),
  "operator_seconds" integer not null default('0'),
  "library_external_id" integer,
  "library_external_key" varchar,
  "library_namespace" varchar,
  "library_reference" varchar,
  "library_source_path" varchar,
  "library_source_sha" varchar,
  "library_source_url" varchar,
  "library_imported_at" datetime,
  "flow_type" varchar not null default('code'),
  "nodal_graph" text,
  "available_in_mcp" tinyint(1) not null default('0'),
  "content_updated_at" datetime,
  "manual_run_score" integer not null default('0'),
  "manual_run_production_mode" tinyint(1) not null default('0'),
  "manual_run_score_state" text,
  "manual_run_score_updated_at" datetime,
  "queue_index" integer,
  "published_version_id" integer,
  "blueprint_input_definitions" text,
  "keyboard_speed" integer,
  "proxy_mode" varchar not null default('none'),
  "workspace_proxy_id" integer,
  "proxy_filter_rules" text,
  "finally_enabled" tinyint(1) not null default '0',
  "cookie_generation" integer not null default '0',
  "user_agent" varchar,
  "language" varchar,
  "click_markers_enabled" tinyint(1),
  foreign key("workspace_proxy_id") references workspace_proxies("id") on delete restrict on update no action,
  foreign key("team_id") references workspace_teams("id") on delete set null on update no action,
  foreign key("owner_id") references users("id") on delete cascade on update no action,
  foreign key("folder_id") references folders("id") on delete set null on update no action,
  foreign key("workspace_id") references workspaces("id") on delete cascade on update no action,
  foreign key("workspace_folder_id") references folders("id") on delete set null on update no action,
  foreign key("published_version_id") references flow_versions("id") on delete set null on update no action,
  primary key("id")
);
CREATE INDEX "flows_available_in_mcp_index" on "flows"("available_in_mcp");
CREATE INDEX "flows_library_namespace_library_reference_index" on "flows"(
  "library_namespace",
  "library_reference"
);
CREATE INDEX "flows_workspace_id_folder_id_index" on "flows"(
  "workspace_id",
  "folder_id"
);
CREATE INDEX "flows_workspace_id_owner_id_index" on "flows"(
  "workspace_id",
  "owner_id"
);
CREATE INDEX "workspace_proxies_workspace_id_managed_by_env_index" on "workspace_proxies"(
  "workspace_id",
  "managed_by_env"
);
CREATE UNIQUE INDEX "workspace_proxies_workspace_id_managed_key_unique" on "workspace_proxies"(
  "workspace_id",
  "managed_key"
);
CREATE INDEX "mcp_access_tokens_broker_created_index" on "mcp_access_tokens"(
  "broker_created"
);
CREATE TABLE IF NOT EXISTS "mcp_broker_authorization_codes"(
  "id" integer primary key autoincrement not null,
  "code_hash" varchar not null,
  "user_id" varchar not null,
  "workspace_id" varchar not null,
  "redirect_uri" varchar not null,
  "code_challenge" varchar not null,
  "expires_at" datetime not null,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("user_id") references "users"("id") on delete cascade,
  foreign key("workspace_id") references "workspaces"("id") on delete cascade
);
CREATE INDEX "mcp_broker_authorization_codes_workspace_id_user_id_index" on "mcp_broker_authorization_codes"(
  "workspace_id",
  "user_id"
);
CREATE UNIQUE INDEX "mcp_broker_authorization_codes_code_hash_unique" on "mcp_broker_authorization_codes"(
  "code_hash"
);
CREATE INDEX "mcp_broker_authorization_codes_expires_at_index" on "mcp_broker_authorization_codes"(
  "expires_at"
);
CREATE TABLE IF NOT EXISTS "media_folders"(
  "id" varchar not null,
  "workspace_id" varchar not null,
  "user_id" varchar not null,
  "team_id" varchar,
  "parent_id" varchar,
  "name" varchar not null,
  "visibility" varchar not null default('owner'),
  "sort_order" integer not null default('0'),
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("team_id") references workspace_teams("id") on delete set null on update no action,
  foreign key("user_id") references users("id") on delete cascade on update no action,
  foreign key("workspace_id") references workspaces("id") on delete cascade on update no action,
  foreign key("parent_id") references "media_folders"("id") on delete cascade,
  primary key("id")
);
CREATE INDEX "media_folders_workspace_id_parent_id_index" on "media_folders"(
  "workspace_id",
  "parent_id"
);
CREATE INDEX "media_folders_workspace_id_team_id_index" on "media_folders"(
  "workspace_id",
  "team_id"
);
CREATE INDEX "media_folders_workspace_id_user_id_index" on "media_folders"(
  "workspace_id",
  "user_id"
);
CREATE INDEX "media_folders_workspace_id_visibility_index" on "media_folders"(
  "workspace_id",
  "visibility"
);
CREATE TABLE IF NOT EXISTS "flow_run_sniff_bodies"(
  "id" integer primary key autoincrement not null,
  "flow_run_id" integer not null,
  "capture_id" varchar not null,
  "content" text not null,
  "created_at" datetime,
  foreign key("flow_run_id") references "flow_runs"("id") on delete cascade
);
CREATE UNIQUE INDEX "flow_run_sniff_bodies_flow_run_id_capture_id_unique" on "flow_run_sniff_bodies"(
  "flow_run_id",
  "capture_id"
);
CREATE TABLE IF NOT EXISTS "media_assets"(
  "id" varchar not null,
  "workspace_id" varchar not null,
  "user_id" varchar not null,
  "team_id" varchar,
  "folder_id" varchar,
  "stored_upload_id" integer not null,
  "name" varchar not null,
  "original_filename" varchar not null,
  "description" text,
  "alt_text" varchar,
  "tags" text,
  "visibility" varchar not null default('owner'),
  "created_at" datetime,
  "updated_at" datetime,
  "thumbnail_stored_upload_id" integer,
  foreign key("stored_upload_id") references stored_uploads("id") on delete restrict on update no action,
  foreign key("folder_id") references media_folders("id") on delete set null on update no action,
  foreign key("team_id") references workspace_teams("id") on delete set null on update no action,
  foreign key("user_id") references users("id") on delete cascade on update no action,
  foreign key("workspace_id") references workspaces("id") on delete cascade on update no action,
  foreign key("thumbnail_stored_upload_id") references "stored_uploads"("id") on delete restrict,
  primary key("id")
);
CREATE UNIQUE INDEX "media_assets_stored_upload_id_unique" on "media_assets"(
  "stored_upload_id"
);
CREATE INDEX "media_assets_workspace_id_folder_id_index" on "media_assets"(
  "workspace_id",
  "folder_id"
);
CREATE INDEX "media_assets_workspace_id_team_id_index" on "media_assets"(
  "workspace_id",
  "team_id"
);
CREATE INDEX "media_assets_workspace_id_user_id_index" on "media_assets"(
  "workspace_id",
  "user_id"
);
CREATE INDEX "media_assets_workspace_id_visibility_index" on "media_assets"(
  "workspace_id",
  "visibility"
);
CREATE UNIQUE INDEX "media_assets_thumbnail_stored_upload_id_unique" on "media_assets"(
  "thumbnail_stored_upload_id"
);
CREATE TABLE IF NOT EXISTS "storage_upload_reservations"(
  "id" varchar not null,
  "workspace_id" varchar not null,
  "user_id" varchar not null,
  "disk" varchar not null,
  "status" varchar not null,
  "expected_bytes" integer not null,
  "payload" text not null,
  "expires_at" datetime not null,
  "created_at" datetime,
  "updated_at" datetime,
  primary key("id")
);
CREATE INDEX "storage_upload_reservations_status_expires_at_index" on "storage_upload_reservations"(
  "status",
  "expires_at"
);
CREATE INDEX "storage_upload_reservations_workspace_id_index" on "storage_upload_reservations"(
  "workspace_id"
);
CREATE INDEX "storage_upload_reservations_user_id_index" on "storage_upload_reservations"(
  "user_id"
);
CREATE INDEX "storage_upload_reservations_status_index" on "storage_upload_reservations"(
  "status"
);
CREATE INDEX "storage_upload_reservations_expires_at_index" on "storage_upload_reservations"(
  "expires_at"
);
CREATE TABLE IF NOT EXISTS "mcp_credentials"(
  "id" varchar not null,
  "workspace_id" varchar not null,
  "user_id" varchar not null,
  "team_id" varchar,
  "name" varchar not null,
  "authentication" varchar not null,
  "config" text,
  "scope" varchar not null default 'user',
  "is_active" tinyint(1) not null default '1',
  "stale" tinyint(1) not null default '0',
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("workspace_id") references "workspaces"("id") on delete cascade,
  foreign key("user_id") references "users"("id") on delete cascade,
  foreign key("team_id") references "workspace_teams"("id") on delete set null,
  primary key("id")
);
CREATE INDEX "mcp_credentials_workspace_id_is_active_index" on "mcp_credentials"(
  "workspace_id",
  "is_active"
);
CREATE INDEX "mcp_credentials_workspace_id_scope_index" on "mcp_credentials"(
  "workspace_id",
  "scope"
);
CREATE TABLE IF NOT EXISTS "flow_triggers"(
  "id" varchar not null,
  "flow_id" varchar not null,
  "user_id" varchar not null,
  "type" varchar not null,
  "label" varchar not null,
  "input_template" text,
  "config" text,
  "is_active" tinyint(1) not null default('1'),
  "is_public" tinyint(1) not null default('0'),
  "token" varchar,
  "last_triggered_at" datetime,
  "created_at" datetime,
  "updated_at" datetime,
  "scope" varchar not null default('owner'),
  "team_id" varchar,
  "group" varchar,
  "proxy_mode" varchar,
  "workspace_proxy_id" integer,
  foreign key("team_id") references workspace_teams("id") on delete set null on update no action,
  foreign key("flow_id") references flows("id") on delete cascade on update no action,
  foreign key("user_id") references users("id") on delete cascade on update no action,
  foreign key("workspace_proxy_id") references "workspace_proxies"("id") on delete restrict,
  primary key("id")
);
CREATE INDEX "flow_triggers_flow_id_user_id_index" on "flow_triggers"(
  "flow_id",
  "user_id"
);
CREATE INDEX "flow_triggers_token_index" on "flow_triggers"("token");
CREATE UNIQUE INDEX "flow_triggers_token_unique" on "flow_triggers"("token");
CREATE INDEX "flow_triggers_type_is_active_index" on "flow_triggers"(
  "type",
  "is_active"
);
CREATE TABLE IF NOT EXISTS "mcp_oauth_clients"(
  "id" integer primary key autoincrement not null,
  "workspace_id" varchar,
  "user_id" varchar,
  "oauth_client_id" varchar not null,
  "name" varchar not null,
  "redirect_uri" text not null,
  "revoked_at" datetime,
  "created_at" datetime,
  "updated_at" datetime,
  "stale" tinyint(1) not null default('0'),
  "dynamically_registered" tinyint(1) not null default('0'),
  foreign key("user_id") references users("id") on delete set null on update no action,
  foreign key("workspace_id") references "workspaces"("id") on delete cascade
);
CREATE UNIQUE INDEX "mcp_oauth_clients_oauth_client_id_unique" on "mcp_oauth_clients"(
  "oauth_client_id"
);
CREATE INDEX "mcp_oauth_clients_revoked_at_index" on "mcp_oauth_clients"(
  "revoked_at"
);
CREATE INDEX "mcp_oauth_clients_stale_index" on "mcp_oauth_clients"("stale");
CREATE INDEX "mcp_oauth_clients_workspace_id_user_id_index" on "mcp_oauth_clients"(
  "workspace_id",
  "user_id"
);
CREATE TABLE IF NOT EXISTS "mcp_oauth_workspace_grants"(
  "id" integer primary key autoincrement not null,
  "user_id" varchar not null,
  "oauth_client_id" varchar not null,
  "workspace_id" varchar not null,
  "created_at" datetime,
  "updated_at" datetime,
  foreign key("user_id") references "users"("id") on delete cascade,
  foreign key("workspace_id") references "workspaces"("id") on delete cascade
);
CREATE UNIQUE INDEX "mcp_oauth_workspace_grants_user_id_oauth_client_id_unique" on "mcp_oauth_workspace_grants"(
  "user_id",
  "oauth_client_id"
);

INSERT INTO migrations VALUES(1,'000001_create_users_table',1);
INSERT INTO migrations VALUES(2,'000002_create_cache_table',1);
INSERT INTO migrations VALUES(3,'000003_create_jobs_table',1);
INSERT INTO migrations VALUES(4,'000004_create_workspaces_table',1);
INSERT INTO migrations VALUES(5,'000005_create_folders_table',1);
INSERT INTO migrations VALUES(6,'000006_create_flows_table',1);
INSERT INTO migrations VALUES(7,'000007_create_webhooks_table',1);
INSERT INTO migrations VALUES(8,'000008_create_flow_runs_table',1);
INSERT INTO migrations VALUES(9,'000009_create_settings_table',1);
INSERT INTO migrations VALUES(10,'000010_add_execution_settings_to_flows_table',1);
INSERT INTO migrations VALUES(11,'000011_add_timezone_to_users_table',1);
INSERT INTO migrations VALUES(12,'000012_add_manual_input_to_flows_table',1);
INSERT INTO migrations VALUES(13,'000013_add_headers_to_webhooks_table',1);
INSERT INTO migrations VALUES(14,'000014_create_api_keys_table',1);
INSERT INTO migrations VALUES(15,'000015_add_icon_fields_to_workspaces_table',1);
INSERT INTO migrations VALUES(16,'000016_add_has_recording_to_flow_runs_table',1);
INSERT INTO migrations VALUES(17,'000017_add_runs_retention_settings',1);
INSERT INTO migrations VALUES(18,'000018_add_viewport_settings',1);
INSERT INTO migrations VALUES(19,'000019_add_webhook_info_to_flow_runs_table',1);
INSERT INTO migrations VALUES(20,'000020_add_default_inputs_to_flows_table',1);
INSERT INTO migrations VALUES(21,'000021_add_resolved_secrets_to_flow_runs_table',1);
INSERT INTO migrations VALUES(22,'000022_create_user_variables_table',1);
INSERT INTO migrations VALUES(23,'000023_create_flow_triggers_table',1);
INSERT INTO migrations VALUES(24,'000024_create_flow_actions_table',1);
INSERT INTO migrations VALUES(25,'000025_update_flow_runs_for_triggers',1);
INSERT INTO migrations VALUES(26,'000026_add_allow_trigger_advertising_to_workspaces',1);
INSERT INTO migrations VALUES(27,'000027_drop_webhooks_table',1);
INSERT INTO migrations VALUES(28,'000028_create_flow_user_inputs_table',1);
INSERT INTO migrations VALUES(29,'000029_add_json_to_user_variables_type',1);
INSERT INTO migrations VALUES(30,'000030_create_notification_channels_table',1);
INSERT INTO migrations VALUES(31,'000031_add_artifacts_settings_to_flows_table',1);
INSERT INTO migrations VALUES(32,'000032_add_export_artifacts_to_flow_actions_table',1);
INSERT INTO migrations VALUES(33,'000033_add_cancelled_status_to_flow_runs_table',1);
INSERT INTO migrations VALUES(34,'000034_add_icon_fields_to_flows_table',1);
INSERT INTO migrations VALUES(35,'000035_add_flow_view_mode_to_users_table',1);
INSERT INTO migrations VALUES(36,'000036_create_workspace_invitations_table',1);
INSERT INTO migrations VALUES(37,'000037_add_icon_fields_to_users_table',1);
INSERT INTO migrations VALUES(38,'000038_add_legend_to_flow_runs_table',1);
INSERT INTO migrations VALUES(39,'000039_add_export_artifacts_recording_to_flows_and_actions',1);
INSERT INTO migrations VALUES(40,'000040_create_integrations_table',1);
INSERT INTO migrations VALUES(41,'000041_create_integration_repositories_table',1);
INSERT INTO migrations VALUES(42,'000042_create_flow_repository_links_table',1);
INSERT INTO migrations VALUES(43,'000043_add_source_type_to_flows_table',1);
INSERT INTO migrations VALUES(44,'000044_add_sync_trigger_to_flow_repository_links_table',1);
INSERT INTO migrations VALUES(45,'000045_add_vault_fields_to_user_variables_table',1);
INSERT INTO migrations VALUES(46,'000046_add_vault_field_type_to_user_variables_table',1);
INSERT INTO migrations VALUES(47,'000047_add_vault_names_to_user_variables_table',1);
INSERT INTO migrations VALUES(48,'000048_add_integration_id_to_notification_channels_table',1);
INSERT INTO migrations VALUES(49,'000049_create_mailbox_domains_table',1);
INSERT INTO migrations VALUES(50,'000050_create_mailboxes_table',1);
INSERT INTO migrations VALUES(51,'000051_create_mailbox_emails_table',1);
INSERT INTO migrations VALUES(52,'000052_create_mailbox_watchers_table',1);
INSERT INTO migrations VALUES(53,'000053_create_mailbox_watcher_rules_table',1);
INSERT INTO migrations VALUES(54,'000054_add_integration_id_to_flow_repository_links_table',1);
INSERT INTO migrations VALUES(55,'000055_add_scope_and_user_to_mailboxes_table',1);
INSERT INTO migrations VALUES(56,'000056_add_scope_to_integrations_table',1);
INSERT INTO migrations VALUES(57,'000057_add_manager_role_to_workspace_user',1);
INSERT INTO migrations VALUES(58,'000058_add_owner_id_to_workspaces_table',1);
INSERT INTO migrations VALUES(59,'000059_add_is_shared_to_folders_table',1);
INSERT INTO migrations VALUES(60,'000060_add_two_factor_columns',1);
INSERT INTO migrations VALUES(61,'000061_add_require_two_factor_to_workspaces',1);
INSERT INTO migrations VALUES(62,'000062_add_owner_id_to_folders_table',1);
INSERT INTO migrations VALUES(63,'000063_add_workspace_folder_id_to_flows_table',1);
INSERT INTO migrations VALUES(64,'000064_add_can_create_workspace_to_users',1);
INSERT INTO migrations VALUES(65,'000065_create_workspace_teams_table',1);
INSERT INTO migrations VALUES(66,'000066_add_team_scope_to_resources',1);
INSERT INTO migrations VALUES(67,'000067_add_team_visibility_to_flows',1);
INSERT INTO migrations VALUES(68,'000068_add_team_id_to_integrations',1);
INSERT INTO migrations VALUES(69,'000069_add_key_preview_to_api_keys_table',1);
INSERT INTO migrations VALUES(70,'000070_add_scope_to_triggers_actions_watchers',1);
INSERT INTO migrations VALUES(71,'000071_add_group_to_mailbox_watchers_table',1);
INSERT INTO migrations VALUES(72,'000072_add_group_to_mailboxes_triggers_actions',1);
INSERT INTO migrations VALUES(73,'000073_add_api_trigger_type_to_flow_runs_table',1);
INSERT INTO migrations VALUES(74,'000074_add_include_input_in_output_to_flows_table',1);
INSERT INTO migrations VALUES(75,'000075_add_include_context_in_output_to_flows_table',1);
INSERT INTO migrations VALUES(76,'000076_add_meta_to_flow_runs_table',1);
INSERT INTO migrations VALUES(77,'000077_add_readme_to_flows_table',1);
INSERT INTO migrations VALUES(78,'000078_add_running_at_to_flow_runs_table',1);
INSERT INTO migrations VALUES(79,'000079_add_cover_color_to_flows_table',1);
INSERT INTO migrations VALUES(80,'000080_add_timeout_to_mailbox_watchers_table',1);
INSERT INTO migrations VALUES(81,'000081_add_extract_mode_to_mailbox_watchers_table',1);
INSERT INTO migrations VALUES(82,'000082_rename_extract_regex_to_extract_expression_in_mailbox_watchers',1);
INSERT INTO migrations VALUES(83,'000083_create_snippets_table',1);
INSERT INTO migrations VALUES(84,'000084_add_shared_scope_to_snippets',1);
INSERT INTO migrations VALUES(85,'000085_add_args_to_snippets_table',1);
INSERT INTO migrations VALUES(86,'000086_make_args_nullable_in_snippets_table',1);
INSERT INTO migrations VALUES(87,'000087_add_group_to_snippets_table',1);
INSERT INTO migrations VALUES(88,'000088_add_always_success_response_to_flows_table',1);
INSERT INTO migrations VALUES(89,'000089_add_default_flow_code_to_workspaces_table',1);
INSERT INTO migrations VALUES(90,'000090_add_action_logs_to_flow_runs_table',1);
INSERT INTO migrations VALUES(91,'000091_add_disable_web_security_to_flows_table',1);
INSERT INTO migrations VALUES(92,'000092_add_urgent_flow_settings',1);
INSERT INTO migrations VALUES(93,'000093_add_operator_seconds_to_flows_table',1);
INSERT INTO migrations VALUES(94,'000094_add_library_source_fields_to_flows_and_snippets',1);
INSERT INTO migrations VALUES(95,'000095_remove_detached_from_library_sources',1);
INSERT INTO migrations VALUES(96,'000096_add_flow_type_to_flows_table',1);
INSERT INTO migrations VALUES(97,'000097_create_private_libraries_table',1);
INSERT INTO migrations VALUES(98,'000098_add_stale_to_private_libraries',1);
INSERT INTO migrations VALUES(99,'000099_add_nodal_graph_to_flows_table',1);
INSERT INTO migrations VALUES(100,'000100_add_oauth_provider_ids_to_users_table',1);
INSERT INTO migrations VALUES(101,'000101_create_oauth_auth_codes_table',1);
INSERT INTO migrations VALUES(102,'000102_create_oauth_access_tokens_table',1);
INSERT INTO migrations VALUES(103,'000103_create_oauth_refresh_tokens_table',1);
INSERT INTO migrations VALUES(104,'000104_create_oauth_clients_table',1);
INSERT INTO migrations VALUES(105,'000105_create_oauth_device_codes_table',1);
INSERT INTO migrations VALUES(106,'000106_add_available_in_mcp_to_flows_table',1);
INSERT INTO migrations VALUES(107,'000107_create_workspace_mcp_settings_table',1);
INSERT INTO migrations VALUES(108,'000108_create_mcp_access_tokens_table',1);
INSERT INTO migrations VALUES(109,'000109_add_enabled_tools_to_workspace_mcp_settings_table',1);
INSERT INTO migrations VALUES(110,'000110_create_mcp_oauth_clients_table',1);
INSERT INTO migrations VALUES(111,'000111_create_mcp_oauth_connections_table',1);
INSERT INTO migrations VALUES(112,'000112_add_internal_meta_to_flow_runs_table',1);
INSERT INTO migrations VALUES(113,'000113_add_last_workspace_id_to_users_table',1);
INSERT INTO migrations VALUES(114,'000114_add_stale_to_feature_flagged_resources',1);
INSERT INTO migrations VALUES(115,'000115_add_stale_to_variables_and_mailbox_resources',1);
INSERT INTO migrations VALUES(116,'000116_add_flow_and_workspace_execution_state',1);
INSERT INTO migrations VALUES(117,'000117_create_email_auth_challenges_table',1);
INSERT INTO migrations VALUES(118,'000118_harden_workspace_identity_constraints',1);
INSERT INTO migrations VALUES(119,'000119_create_mailbox_run_messages_table',1);
INSERT INTO migrations VALUES(120,'000120_add_runtime_run_state_to_flow_runs_table',1);
INSERT INTO migrations VALUES(121,'000121_create_sso_identity_tables',1);
INSERT INTO migrations VALUES(122,'000122_add_registration_submission_to_workspace_invitations',1);
INSERT INTO migrations VALUES(123,'000123_create_registration_requests_table',1);
INSERT INTO migrations VALUES(124,'000124_create_sso_registration_requests_table',1);
INSERT INTO migrations VALUES(125,'000125_add_origin_to_registration_requests',1);
INSERT INTO migrations VALUES(126,'000126_add_type_and_nodal_graph_to_snippets_table',1);
INSERT INTO migrations VALUES(127,'000127_backfill_sso_registration_request_origins',1);
INSERT INTO migrations VALUES(128,'000128_add_default_flow_type_to_workspaces_table',1);
INSERT INTO migrations VALUES(129,'000129_create_flow_run_artifacts_table',1);
INSERT INTO migrations VALUES(130,'000130_add_unique_address_to_mailboxes_table',1);
INSERT INTO migrations VALUES(131,'000131_add_onboarding_versions_to_users_table',1);
INSERT INTO migrations VALUES(132,'000132_create_ai_models_table',1);
INSERT INTO migrations VALUES(133,'000133_add_shared_scope_to_ai_models',1);
INSERT INTO migrations VALUES(134,'000134_move_flow_debug_settings_to_workspaces',1);
INSERT INTO migrations VALUES(135,'000135_create_flow_user_cookie_jars_table',1);
INSERT INTO migrations VALUES(136,'000136_add_manual_run_scoring',1);
INSERT INTO migrations VALUES(137,'000137_rename_is_active_to_is_published_on_flows_table',1);
INSERT INTO migrations VALUES(138,'000138_migrate_to_indexed_queues',1);
INSERT INTO migrations VALUES(139,'000139_add_webhook_id_to_integrations',1);
INSERT INTO migrations VALUES(140,'000140_create_telescope_entries_table',1);
INSERT INTO migrations VALUES(141,'000141_backfill_has_recording_on_flow_runs',1);
INSERT INTO migrations VALUES(142,'000142_add_queue_index_to_flow_runs',1);
INSERT INTO migrations VALUES(143,'000143_create_flow_versions',1);
INSERT INTO migrations VALUES(144,'000144_add_expires_at_to_workspaces_table',1);
INSERT INTO migrations VALUES(145,'000145_add_blueprint_input_definitions_to_flows_table',1);
INSERT INTO migrations VALUES(146,'000146_add_team_id_to_workspace_invitations',1);
INSERT INTO migrations VALUES(147,'000147_replace_runtime_references_with_ids',1);
INSERT INTO migrations VALUES(148,'000148_add_keyboard_speed_settings',1);
INSERT INTO migrations VALUES(149,'000149_add_runtime_validation_message_to_flow_runs',1);
INSERT INTO migrations VALUES(150,'000150_add_workspace_proxy_routing',1);
INSERT INTO migrations VALUES(151,'000151_create_data_tables',1);
INSERT INTO migrations VALUES(152,'000152_add_group_to_data_tables',1);
INSERT INTO migrations VALUES(153,'000153_create_snippet_versions',1);
INSERT INTO migrations VALUES(154,'000154_increase_flow_content_timestamp_precision',1);
INSERT INTO migrations VALUES(155,'000155_allow_dynamic_mcp_oauth_clients',1);
INSERT INTO migrations VALUES(156,'000156_add_country_code_to_workspace_proxies',1);
INSERT INTO migrations VALUES(157,'000157_add_managed_state_to_workspace_proxies',1);
INSERT INTO migrations VALUES(158,'000158_add_proxy_filter_rules_to_flows',1);
INSERT INTO migrations VALUES(159,'000159_allow_duplicate_data_table_names',1);
INSERT INTO migrations VALUES(160,'000160_add_finally_enabled_to_flows',1);
INSERT INTO migrations VALUES(161,'000161_add_storage_sizes_to_flow_runs',1);
INSERT INTO migrations VALUES(162,'000162_create_mcp_broker_authorization_codes_table',1);
INSERT INTO migrations VALUES(163,'000163_add_sniff_body_storage_size_to_flow_runs',1);
INSERT INTO migrations VALUES(164,'000164_create_media_library_tables',1);
INSERT INTO migrations VALUES(165,'000165_create_flow_run_sniff_bodies_table',1);
INSERT INTO migrations VALUES(166,'000166_add_thumbnail_to_media_assets',1);
INSERT INTO migrations VALUES(167,'000167_add_cookie_generation_to_flows',1);
INSERT INTO migrations VALUES(168,'000168_create_storage_upload_reservations_table',1);
INSERT INTO migrations VALUES(169,'000169_create_mcp_credentials_table',1);
INSERT INTO migrations VALUES(170,'000170_mark_mcp_credential_variables',1);
INSERT INTO migrations VALUES(171,'000171_recompile_nodal_flows_for_run_context',1);
INSERT INTO migrations VALUES(172,'000172_add_user_agent_settings',1);
INSERT INTO migrations VALUES(173,'000173_add_browser_language_settings',1);
INSERT INTO migrations VALUES(174,'000174_add_proxy_override_to_flow_triggers',1);
INSERT INTO migrations VALUES(175,'000175_add_instance_level_mcp_oauth',1);
INSERT INTO migrations VALUES(176,'000176_backfill_workspace_mcp_settings',1);
INSERT INTO migrations VALUES(177,'000177_add_flow_run_access_setting_to_workspaces',1);
INSERT INTO migrations VALUES(178,'000178_add_click_markers_settings',1);
