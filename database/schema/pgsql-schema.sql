--
-- PostgreSQL database dump
--

\restrict Y1zeE4vev11Hzddz7cXqBEcYJGV0BLpQXJ2GErAJy9b01iyTBr7nHOwUweNUfer

-- Dumped from database version 17.10
-- Dumped by pg_dump version 17.10

SET statement_timeout = 0;
SET lock_timeout = 0;
SET idle_in_transaction_session_timeout = 0;
SET transaction_timeout = 0;
SET client_encoding = 'UTF8';
SET standard_conforming_strings = on;
SELECT pg_catalog.set_config('search_path', '', false);
SET check_function_bodies = false;
SET xmloption = content;
SET client_min_messages = warning;
SET row_security = off;

SET default_tablespace = '';

SET default_table_access_method = heap;

--
-- Name: ai_models; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.ai_models (
    id character varying(32) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    ai_integration_id character varying(32) NOT NULL,
    ai_model_id character varying(255) NOT NULL,
    capabilities json NOT NULL,
    name character varying(255) NOT NULL,
    "group" character varying(100),
    is_active boolean DEFAULT true NOT NULL,
    stale boolean DEFAULT false NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    scope character varying(255) DEFAULT 'user'::character varying NOT NULL,
    team_id character varying(32)
);


--
-- Name: api_keys; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.api_keys (
    id bigint NOT NULL,
    user_id character varying(32) NOT NULL,
    name character varying(255) NOT NULL,
    key character varying(64) NOT NULL,
    last_used_at timestamp(0) without time zone,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    key_preview character varying(16)
);


--
-- Name: api_keys_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.api_keys_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: api_keys_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.api_keys_id_seq OWNED BY public.api_keys.id;


--
-- Name: cache; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.cache (
    key character varying(255) NOT NULL,
    value text NOT NULL,
    expiration integer NOT NULL
);


--
-- Name: cache_locks; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.cache_locks (
    key character varying(255) NOT NULL,
    owner character varying(255) NOT NULL,
    expiration integer NOT NULL
);


--
-- Name: data_table_columns; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.data_table_columns (
    id character varying(32) NOT NULL,
    data_table_id character varying(32) NOT NULL,
    name character varying(63) NOT NULL,
    type character varying(20) NOT NULL,
    "position" integer NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: data_tables; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.data_tables (
    id character varying(32) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    team_id character varying(32),
    name character varying(128) NOT NULL,
    description text,
    visibility character varying(20) DEFAULT 'owner'::character varying NOT NULL,
    physical_name character varying(63) NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    "group" character varying(100)
);


--
-- Name: email_auth_challenges; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.email_auth_challenges (
    id uuid NOT NULL,
    email character varying(255) NOT NULL,
    intent character varying(16) NOT NULL,
    context json,
    pin_hash character varying(64) NOT NULL,
    token_hash character varying(64) NOT NULL,
    attempts smallint DEFAULT '0'::smallint NOT NULL,
    ip_address character varying(45),
    expires_at timestamp(0) without time zone NOT NULL,
    last_sent_at timestamp(0) without time zone NOT NULL,
    consumed_at timestamp(0) without time zone,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: failed_jobs; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.failed_jobs (
    id bigint NOT NULL,
    uuid character varying(255) NOT NULL,
    connection text NOT NULL,
    queue text NOT NULL,
    payload text NOT NULL,
    exception text NOT NULL,
    failed_at timestamp(0) without time zone DEFAULT CURRENT_TIMESTAMP NOT NULL
);


--
-- Name: failed_jobs_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.failed_jobs_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: failed_jobs_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.failed_jobs_id_seq OWNED BY public.failed_jobs.id;


--
-- Name: flow_actions; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.flow_actions (
    id character varying(32) NOT NULL,
    flow_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    type character varying(255) NOT NULL,
    label character varying(255) NOT NULL,
    config text,
    is_active boolean DEFAULT true NOT NULL,
    is_public boolean DEFAULT false NOT NULL,
    fire_on_error boolean DEFAULT false NOT NULL,
    last_triggered_at timestamp(0) without time zone,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    export_artifacts_screenshots boolean,
    export_artifacts_downloads boolean,
    export_artifacts_recording boolean,
    scope character varying(20) DEFAULT 'owner'::character varying NOT NULL,
    team_id character varying(32),
    "group" character varying(100),
    CONSTRAINT flow_actions_type_check CHECK (((type)::text = 'webhook'::text))
);


--
-- Name: flow_repository_links; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.flow_repository_links (
    id bigint NOT NULL,
    flow_id character varying(32) NOT NULL,
    integration_id character varying(32),
    repo_full_name character varying(255) DEFAULT ''::character varying NOT NULL,
    branch character varying(255) DEFAULT ''::character varying NOT NULL,
    file_path character varying(255) DEFAULT 'nodeBody.js'::character varying NOT NULL,
    sync_trigger character varying(20) DEFAULT 'push'::character varying NOT NULL,
    last_synced_at timestamp(0) without time zone,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: flow_repository_links_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.flow_repository_links_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: flow_repository_links_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.flow_repository_links_id_seq OWNED BY public.flow_repository_links.id;


--
-- Name: flow_run_artifacts; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.flow_run_artifacts (
    id bigint NOT NULL,
    flow_run_id bigint NOT NULL,
    type character varying(255) NOT NULL,
    relative_path character varying(255) NOT NULL,
    storage_path text NOT NULL,
    disk character varying(255) NOT NULL,
    size_bytes bigint NOT NULL,
    mime_type character varying(255),
    checksum_sha256 character varying(64),
    status character varying(255) NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: flow_run_artifacts_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.flow_run_artifacts_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: flow_run_artifacts_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.flow_run_artifacts_id_seq OWNED BY public.flow_run_artifacts.id;


--
-- Name: flow_run_sniff_bodies; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.flow_run_sniff_bodies (
    id bigint NOT NULL,
    flow_run_id bigint NOT NULL,
    capture_id character(32) NOT NULL,
    content text NOT NULL,
    created_at timestamp(0) without time zone
);


--
-- Name: flow_run_sniff_bodies_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.flow_run_sniff_bodies_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: flow_run_sniff_bodies_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.flow_run_sniff_bodies_id_seq OWNED BY public.flow_run_sniff_bodies.id;


--
-- Name: flow_runs; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.flow_runs (
    id bigint NOT NULL,
    flow_id character varying(32) NOT NULL,
    triggered_by character varying(32),
    trigger_type character varying(255) DEFAULT 'manual'::character varying NOT NULL,
    status character varying(255) DEFAULT 'pending'::character varying NOT NULL,
    input json,
    output json,
    error_message text,
    console_logs json,
    code_snapshot text,
    duration_ms integer,
    screenshots_count integer DEFAULT 0 NOT NULL,
    downloads_count integer DEFAULT 0 NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    has_recording boolean DEFAULT false NOT NULL,
    webhook_info json,
    resolved_secrets json,
    trigger_id character varying(32),
    action_results json,
    legend character varying(255),
    meta jsonb,
    running_at timestamp(0) without time zone,
    action_logs jsonb,
    internal_meta jsonb,
    runtime_wait_id uuid,
    runtime_waiting_at timestamp(0) without time zone,
    runtime_continue_requested_at timestamp(0) without time zone,
    runtime_consumed_wait_id uuid,
    runtime_consumed_at timestamp(0) without time zone,
    cancellation_requested_at timestamp(0) without time zone,
    is_production boolean DEFAULT false NOT NULL,
    manual_run_score_audit json,
    queue_index integer,
    flow_version_id bigint,
    runtime_validation_message text,
    proxy_snapshot text,
    recording_size_bytes bigint DEFAULT '0'::bigint NOT NULL,
    screenshots_size_bytes bigint DEFAULT '0'::bigint NOT NULL,
    downloads_size_bytes bigint DEFAULT '0'::bigint NOT NULL,
    flow_data_size_bytes bigint DEFAULT '0'::bigint NOT NULL,
    console_logs_size_bytes bigint DEFAULT '0'::bigint NOT NULL,
    storage_size_bytes bigint DEFAULT '0'::bigint NOT NULL,
    sniff_bodies_size_bytes bigint DEFAULT '0'::bigint NOT NULL,
    CONSTRAINT flow_runs_status_check CHECK (((status)::text = ANY (ARRAY['pending'::text, 'running'::text, 'success'::text, 'error'::text, 'cancelled'::text]))),
    CONSTRAINT flow_runs_trigger_type_check CHECK (((trigger_type)::text = ANY (ARRAY['manual'::text, 'webhook'::text, 'schedule'::text, 'api'::text])))
);


--
-- Name: flow_runs_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.flow_runs_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: flow_runs_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.flow_runs_id_seq OWNED BY public.flow_runs.id;


--
-- Name: flow_triggers; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.flow_triggers (
    id character varying(32) NOT NULL,
    flow_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    type character varying(255) NOT NULL,
    label character varying(255) NOT NULL,
    input_template json,
    config json,
    is_active boolean DEFAULT true NOT NULL,
    is_public boolean DEFAULT false NOT NULL,
    token character varying(255),
    last_triggered_at timestamp(0) without time zone,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    scope character varying(20) DEFAULT 'owner'::character varying NOT NULL,
    team_id character varying(32),
    "group" character varying(100),
    proxy_mode character varying(16),
    workspace_proxy_id bigint,
    CONSTRAINT flow_triggers_type_check CHECK (((type)::text = ANY ((ARRAY['webhook'::character varying, 'cron'::character varying])::text[])))
);


--
-- Name: flow_user_cookie_jars; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.flow_user_cookie_jars (
    id bigint NOT NULL,
    flow_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    jar_name character varying(255) NOT NULL,
    cookies text NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: flow_user_cookie_jars_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.flow_user_cookie_jars_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: flow_user_cookie_jars_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.flow_user_cookie_jars_id_seq OWNED BY public.flow_user_cookie_jars.id;


--
-- Name: flow_user_inputs; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.flow_user_inputs (
    id bigint NOT NULL,
    flow_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    input json,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: flow_user_inputs_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.flow_user_inputs_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: flow_user_inputs_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.flow_user_inputs_id_seq OWNED BY public.flow_user_inputs.id;


--
-- Name: flow_versions; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.flow_versions (
    id bigint NOT NULL,
    flow_id character varying(32) NOT NULL,
    version integer NOT NULL,
    code text,
    nodal_graph json,
    flow_type character varying(255) DEFAULT 'code'::character varying NOT NULL,
    published_by character varying(32),
    published_at timestamp(0) without time zone NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: flow_versions_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.flow_versions_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: flow_versions_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.flow_versions_id_seq OWNED BY public.flow_versions.id;


--
-- Name: flows; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.flows (
    id character varying(32) NOT NULL,
    name character varying(255) NOT NULL,
    description text,
    code text,
    workspace_id character varying(32) NOT NULL,
    folder_id character varying(32),
    owner_id character varying(32) NOT NULL,
    is_published boolean DEFAULT true NOT NULL,
    visibility character varying(20) DEFAULT 'owner'::character varying NOT NULL,
    last_run_result json,
    last_run_at timestamp(0) without time zone,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    timeout_seconds integer DEFAULT 300 NOT NULL,
    max_retries smallint DEFAULT '0'::smallint NOT NULL,
    include_raw_output boolean DEFAULT false NOT NULL,
    manual_input json,
    runs_retention_limit integer,
    viewport_width smallint,
    viewport_height smallint,
    default_inputs json,
    export_artifacts_screenshots boolean DEFAULT true NOT NULL,
    export_artifacts_downloads boolean DEFAULT true NOT NULL,
    icon_type character varying(10) DEFAULT 'emoji'::character varying NOT NULL,
    icon_value character varying(100),
    icon_color character varying(7),
    icon_upload_path character varying(255),
    export_artifacts_recording boolean DEFAULT true NOT NULL,
    source_type character varying(20) DEFAULT 'code'::character varying NOT NULL,
    workspace_folder_id character varying(32),
    team_id character varying(32),
    include_input_in_output boolean DEFAULT false NOT NULL,
    include_context_in_output boolean DEFAULT true NOT NULL,
    readme text,
    cover_color character varying(7),
    always_success_response boolean DEFAULT false NOT NULL,
    disable_web_security boolean,
    operator_seconds integer DEFAULT 0 NOT NULL,
    library_external_id bigint,
    library_external_key character varying(255),
    library_namespace character varying(255),
    library_reference character varying(255),
    library_source_path character varying(255),
    library_source_sha character varying(80),
    library_source_url character varying(255),
    library_imported_at timestamp(0) without time zone,
    flow_type character varying(20) DEFAULT 'code'::character varying NOT NULL,
    nodal_graph json,
    available_in_mcp boolean DEFAULT false NOT NULL,
    content_updated_at timestamp(6) without time zone,
    manual_run_score smallint DEFAULT '0'::smallint NOT NULL,
    manual_run_production_mode boolean DEFAULT false NOT NULL,
    manual_run_score_state json,
    manual_run_score_updated_at timestamp(0) without time zone,
    queue_index integer,
    published_version_id bigint,
    blueprint_input_definitions json,
    keyboard_speed smallint,
    proxy_mode character varying(16) DEFAULT 'none'::character varying NOT NULL,
    workspace_proxy_id bigint,
    proxy_filter_rules json,
    finally_enabled boolean DEFAULT false NOT NULL,
    cookie_generation bigint DEFAULT '0'::bigint NOT NULL,
    user_agent character varying(512),
    language character varying(64),
    click_markers_enabled boolean
);


--
-- Name: folders; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.folders (
    id character varying(32) NOT NULL,
    name character varying(255) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    parent_id character varying(32),
    sort_order integer DEFAULT 0 NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    is_shared boolean DEFAULT false NOT NULL,
    owner_id character varying(32),
    team_id character varying(32)
);


--
-- Name: identity_providers; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.identity_providers (
    id bigint NOT NULL,
    type character varying(16) NOT NULL,
    name character varying(255) NOT NULL,
    config text NOT NULL,
    is_enabled boolean DEFAULT false NOT NULL,
    jit_enabled boolean DEFAULT false NOT NULL,
    validated_at timestamp(0) without time zone,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: identity_providers_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.identity_providers_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: identity_providers_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.identity_providers_id_seq OWNED BY public.identity_providers.id;


--
-- Name: integration_repositories; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.integration_repositories (
    id bigint NOT NULL,
    integration_id character varying(32) NOT NULL,
    external_id character varying(255) NOT NULL,
    name character varying(255) NOT NULL,
    full_name character varying(255) NOT NULL,
    default_branch character varying(255) DEFAULT 'main'::character varying NOT NULL,
    url character varying(255),
    metadata json,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: integration_repositories_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.integration_repositories_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: integration_repositories_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.integration_repositories_id_seq OWNED BY public.integration_repositories.id;


--
-- Name: integrations; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.integrations (
    id character varying(32) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    category character varying(20) NOT NULL,
    provider character varying(30) NOT NULL,
    name character varying(255) NOT NULL,
    config text,
    is_active boolean DEFAULT true NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    scope character varying(20) DEFAULT 'owner'::character varying NOT NULL,
    team_id character varying(32),
    stale boolean DEFAULT false NOT NULL,
    webhook_id character varying(64)
);


--
-- Name: job_batches; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.job_batches (
    id character varying(255) NOT NULL,
    name character varying(255) NOT NULL,
    total_jobs integer NOT NULL,
    pending_jobs integer NOT NULL,
    failed_jobs integer NOT NULL,
    failed_job_ids text NOT NULL,
    options text,
    cancelled_at integer,
    created_at integer NOT NULL,
    finished_at integer
);


--
-- Name: jobs; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.jobs (
    id bigint NOT NULL,
    queue character varying(255) NOT NULL,
    payload text NOT NULL,
    attempts smallint NOT NULL,
    reserved_at integer,
    available_at integer NOT NULL,
    created_at integer NOT NULL
);


--
-- Name: jobs_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.jobs_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: jobs_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.jobs_id_seq OWNED BY public.jobs.id;


--
-- Name: mailbox_domains; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mailbox_domains (
    id bigint NOT NULL,
    workspace_id character varying(32) NOT NULL,
    integration_id character varying(32) NOT NULL,
    name character varying(255) NOT NULL,
    is_verified boolean DEFAULT false NOT NULL,
    is_active boolean DEFAULT true NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    stale boolean DEFAULT false NOT NULL
);


--
-- Name: mailbox_domains_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.mailbox_domains_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: mailbox_domains_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.mailbox_domains_id_seq OWNED BY public.mailbox_domains.id;


--
-- Name: mailbox_emails; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mailbox_emails (
    id bigint NOT NULL,
    mailbox_id character varying(32) NOT NULL,
    message_id character varying(255),
    from_address character varying(255) NOT NULL,
    to_address character varying(255) NOT NULL,
    subject character varying(255),
    date timestamp(0) without time zone,
    headers jsonb,
    text_body text,
    html_body text,
    raw_size bigint DEFAULT '0'::bigint NOT NULL,
    received_at timestamp(0) without time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    is_read boolean DEFAULT false NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    ingestion_key character varying(64),
    sender_authentication character varying(16) DEFAULT 'unverified'::character varying NOT NULL,
    delivery_status character varying(16) DEFAULT 'unmatched'::character varying NOT NULL,
    delivery_attempts integer DEFAULT 0 NOT NULL,
    delivery_last_error text,
    delivery_attempted_at timestamp(0) without time zone,
    delivered_at timestamp(0) without time zone,
    delivery_deadline_at timestamp(0) without time zone,
    payload_scrubbed_at timestamp(0) without time zone,
    CONSTRAINT mailbox_emails_delivery_status_check CHECK (((delivery_status)::text = ANY ((ARRAY['pending'::character varying, 'awaiting_run'::character varying, 'delivered'::character varying, 'unmatched'::character varying, 'failed'::character varying])::text[]))),
    CONSTRAINT mailbox_emails_sender_authentication_check CHECK (((sender_authentication)::text = 'unverified'::text))
);


--
-- Name: mailbox_emails_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.mailbox_emails_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: mailbox_emails_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.mailbox_emails_id_seq OWNED BY public.mailbox_emails.id;


--
-- Name: mailbox_run_messages; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mailbox_run_messages (
    id bigint NOT NULL,
    flow_run_id bigint NOT NULL,
    mailbox_email_id bigint,
    mailbox_watcher_id character varying(32),
    watcher_name character varying(255) NOT NULL,
    payload jsonb NOT NULL,
    status character varying(16) DEFAULT 'pending'::character varying NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    claim_token_hash character varying(64),
    claimed_at timestamp(0) without time zone,
    lease_expires_at timestamp(0) without time zone,
    consumed_at timestamp(0) without time zone,
    expires_at timestamp(0) without time zone NOT NULL,
    expired_at timestamp(0) without time zone,
    payload_scrubbed_at timestamp(0) without time zone,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    CONSTRAINT mailbox_run_messages_status_check CHECK (((status)::text = ANY ((ARRAY['pending'::character varying, 'claimed'::character varying, 'consumed'::character varying, 'expired'::character varying])::text[])))
);


--
-- Name: mailbox_run_messages_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.mailbox_run_messages_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: mailbox_run_messages_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.mailbox_run_messages_id_seq OWNED BY public.mailbox_run_messages.id;


--
-- Name: mailbox_run_watchers; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mailbox_run_watchers (
    id bigint NOT NULL,
    flow_run_id bigint NOT NULL,
    mailbox_watcher_id character varying(32),
    mailbox_id character varying(32),
    watcher_name character varying(255) NOT NULL,
    authorized_at timestamp(0) without time zone NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: mailbox_run_watchers_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.mailbox_run_watchers_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: mailbox_run_watchers_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.mailbox_run_watchers_id_seq OWNED BY public.mailbox_run_watchers.id;


--
-- Name: mailbox_watcher_rules; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mailbox_watcher_rules (
    id bigint NOT NULL,
    mailbox_watcher_id character varying(32) NOT NULL,
    rule_group integer DEFAULT 0 NOT NULL,
    field character varying(255) NOT NULL,
    operator character varying(255) NOT NULL,
    value character varying(255) NOT NULL,
    created_at timestamp(0) without time zone DEFAULT CURRENT_TIMESTAMP NOT NULL
);


--
-- Name: mailbox_watcher_rules_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.mailbox_watcher_rules_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: mailbox_watcher_rules_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.mailbox_watcher_rules_id_seq OWNED BY public.mailbox_watcher_rules.id;


--
-- Name: mailbox_watchers; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mailbox_watchers (
    id character varying(32) NOT NULL,
    flow_id character varying(32) NOT NULL,
    mailbox_id character varying(32) NOT NULL,
    name character varying(255) NOT NULL,
    extract_enabled boolean DEFAULT false NOT NULL,
    extract_expression character varying(255),
    is_active boolean DEFAULT true NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    user_id character varying(32),
    scope character varying(20) DEFAULT 'owner'::character varying NOT NULL,
    team_id character varying(32),
    "group" character varying(100),
    timeout integer,
    extract_mode character varying(20) DEFAULT 'regex'::character varying NOT NULL,
    stale boolean DEFAULT false NOT NULL
);


--
-- Name: mailboxes; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mailboxes (
    id character varying(32) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    domain_id bigint NOT NULL,
    slug character varying(255) NOT NULL,
    description character varying(255),
    is_active boolean DEFAULT true NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    user_id character varying(32),
    scope character varying(20) DEFAULT 'workspace'::character varying NOT NULL,
    team_id character varying(32),
    "group" character varying(100),
    stale boolean DEFAULT false NOT NULL,
    address character varying(355) NOT NULL
);


--
-- Name: mcp_access_tokens; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mcp_access_tokens (
    id bigint NOT NULL,
    workspace_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    name character varying(255) NOT NULL,
    token_hash character varying(64) NOT NULL,
    token_preview character varying(24) NOT NULL,
    last_used_at timestamp(0) without time zone,
    revoked_at timestamp(0) without time zone,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    stale boolean DEFAULT false NOT NULL,
    broker_created boolean DEFAULT false NOT NULL
);


--
-- Name: mcp_access_tokens_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.mcp_access_tokens_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: mcp_access_tokens_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.mcp_access_tokens_id_seq OWNED BY public.mcp_access_tokens.id;


--
-- Name: mcp_broker_authorization_codes; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mcp_broker_authorization_codes (
    id bigint NOT NULL,
    code_hash character varying(64) NOT NULL,
    user_id character varying(32) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    redirect_uri character varying(2048) NOT NULL,
    code_challenge character varying(43) NOT NULL,
    expires_at timestamp(0) without time zone NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: mcp_broker_authorization_codes_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.mcp_broker_authorization_codes_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: mcp_broker_authorization_codes_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.mcp_broker_authorization_codes_id_seq OWNED BY public.mcp_broker_authorization_codes.id;


--
-- Name: mcp_credentials; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mcp_credentials (
    id character varying(32) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    team_id character varying(32),
    name character varying(255) NOT NULL,
    authentication character varying(32) NOT NULL,
    config text,
    scope character varying(255) DEFAULT 'user'::character varying NOT NULL,
    is_active boolean DEFAULT true NOT NULL,
    stale boolean DEFAULT false NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: mcp_oauth_clients; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mcp_oauth_clients (
    id bigint NOT NULL,
    workspace_id character varying(32),
    user_id character varying(32),
    oauth_client_id uuid NOT NULL,
    name character varying(255) NOT NULL,
    redirect_uri text NOT NULL,
    revoked_at timestamp(0) without time zone,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    stale boolean DEFAULT false NOT NULL,
    dynamically_registered boolean DEFAULT false NOT NULL
);


--
-- Name: mcp_oauth_clients_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.mcp_oauth_clients_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: mcp_oauth_clients_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.mcp_oauth_clients_id_seq OWNED BY public.mcp_oauth_clients.id;


--
-- Name: mcp_oauth_connections; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mcp_oauth_connections (
    id bigint NOT NULL,
    workspace_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    oauth_client_id uuid NOT NULL,
    oauth_access_token_id character varying(100) NOT NULL,
    client_name character varying(255) NOT NULL,
    last_used_at timestamp(0) without time zone,
    revoked_at timestamp(0) without time zone,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    stale boolean DEFAULT false NOT NULL
);


--
-- Name: mcp_oauth_connections_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.mcp_oauth_connections_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: mcp_oauth_connections_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.mcp_oauth_connections_id_seq OWNED BY public.mcp_oauth_connections.id;


--
-- Name: mcp_oauth_workspace_grants; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.mcp_oauth_workspace_grants (
    id bigint NOT NULL,
    user_id character varying(32) NOT NULL,
    oauth_client_id uuid NOT NULL,
    workspace_id character varying(32) NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: mcp_oauth_workspace_grants_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.mcp_oauth_workspace_grants_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: mcp_oauth_workspace_grants_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.mcp_oauth_workspace_grants_id_seq OWNED BY public.mcp_oauth_workspace_grants.id;


--
-- Name: media_assets; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.media_assets (
    id character varying(32) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    team_id character varying(32),
    folder_id character varying(32),
    stored_upload_id bigint NOT NULL,
    name character varying(255) NOT NULL,
    original_filename character varying(255) NOT NULL,
    description text,
    alt_text character varying(500),
    tags json,
    visibility character varying(20) DEFAULT 'owner'::character varying NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    thumbnail_stored_upload_id bigint
);


--
-- Name: media_folders; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.media_folders (
    id character varying(32) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    team_id character varying(32),
    parent_id character varying(32),
    name character varying(255) NOT NULL,
    visibility character varying(20) DEFAULT 'owner'::character varying NOT NULL,
    sort_order integer DEFAULT 0 NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: migrations; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.migrations (
    id integer NOT NULL,
    migration character varying(255) NOT NULL,
    batch integer NOT NULL
);


--
-- Name: migrations_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.migrations_id_seq
    AS integer
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: migrations_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.migrations_id_seq OWNED BY public.migrations.id;


--
-- Name: notification_channels; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.notification_channels (
    id character varying(32) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    name character varying(255) NOT NULL,
    provider character varying(255) NOT NULL,
    config json,
    is_active boolean DEFAULT true NOT NULL,
    scope character varying(255) DEFAULT 'user'::character varying NOT NULL,
    "group" character varying(100),
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    messenger_integration_id character varying(32),
    team_id character varying(32),
    stale boolean DEFAULT false NOT NULL
);


--
-- Name: oauth_access_tokens; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.oauth_access_tokens (
    id character(80) NOT NULL,
    user_id character varying(32),
    client_id uuid NOT NULL,
    name character varying(255),
    scopes text,
    revoked boolean NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    expires_at timestamp(0) without time zone
);


--
-- Name: oauth_auth_codes; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.oauth_auth_codes (
    id character(80) NOT NULL,
    user_id character varying(32) NOT NULL,
    client_id uuid NOT NULL,
    scopes text,
    revoked boolean NOT NULL,
    expires_at timestamp(0) without time zone
);


--
-- Name: oauth_clients; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.oauth_clients (
    id uuid NOT NULL,
    owner_type character varying(255),
    owner_id character varying(32),
    name character varying(255) NOT NULL,
    secret character varying(255),
    provider character varying(255),
    redirect_uris text NOT NULL,
    grant_types text NOT NULL,
    revoked boolean NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: oauth_device_codes; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.oauth_device_codes (
    id character(80) NOT NULL,
    user_id character varying(32),
    client_id uuid NOT NULL,
    user_code character(8) NOT NULL,
    scopes text NOT NULL,
    revoked boolean NOT NULL,
    user_approved_at timestamp(0) without time zone,
    last_polled_at timestamp(0) without time zone,
    expires_at timestamp(0) without time zone
);


--
-- Name: oauth_refresh_tokens; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.oauth_refresh_tokens (
    id character(80) NOT NULL,
    access_token_id character(80) NOT NULL,
    revoked boolean NOT NULL,
    expires_at timestamp(0) without time zone
);


--
-- Name: password_reset_tokens; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.password_reset_tokens (
    email character varying(255) NOT NULL,
    token character varying(255) NOT NULL,
    created_at timestamp(0) without time zone
);


--
-- Name: private_libraries; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.private_libraries (
    id bigint NOT NULL,
    workspace_id character varying(32) NOT NULL,
    user_id character varying(32),
    team_id character varying(32),
    label character varying(255) NOT NULL,
    description text,
    url character varying(1000) NOT NULL,
    visibility character varying(20) DEFAULT 'owner'::character varying NOT NULL,
    "group" character varying(255),
    repo character varying(255),
    branch character varying(255) DEFAULT 'main'::character varying NOT NULL,
    manifest json,
    cached_at timestamp(0) without time zone,
    last_error text,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    stale boolean DEFAULT false NOT NULL
);


--
-- Name: private_libraries_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.private_libraries_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: private_libraries_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.private_libraries_id_seq OWNED BY public.private_libraries.id;


--
-- Name: registration_requests; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.registration_requests (
    id bigint NOT NULL,
    name character varying(255) NOT NULL,
    email character varying(255) NOT NULL,
    password character varying(255),
    email_verified_at timestamp(0) without time zone,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    origin character varying(32) NOT NULL,
    CONSTRAINT registration_requests_origin_check CHECK (((origin)::text = ANY ((ARRAY['password'::character varying, 'email'::character varying, 'sso'::character varying])::text[])))
);


--
-- Name: registration_requests_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.registration_requests_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: registration_requests_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.registration_requests_id_seq OWNED BY public.registration_requests.id;


--
-- Name: run_cycle_usages; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.run_cycle_usages (
    id bigint NOT NULL,
    starts_at timestamp(0) without time zone NOT NULL,
    ends_at timestamp(0) without time zone NOT NULL,
    used bigint DEFAULT '0'::bigint NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: run_cycle_usages_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.run_cycle_usages_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: run_cycle_usages_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.run_cycle_usages_id_seq OWNED BY public.run_cycle_usages.id;


--
-- Name: sessions; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.sessions (
    id character varying(255) NOT NULL,
    user_id character varying(32),
    ip_address character varying(45),
    user_agent text,
    payload text NOT NULL,
    last_activity integer NOT NULL
);


--
-- Name: settings; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.settings (
    key character varying(255) NOT NULL,
    value text
);


--
-- Name: snippet_versions; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.snippet_versions (
    id bigint NOT NULL,
    snippet_id character varying(32) NOT NULL,
    version integer NOT NULL,
    args text,
    code text,
    snippet_type character varying(255) DEFAULT 'code'::character varying NOT NULL,
    nodal_graph json,
    published_by character varying(32),
    published_at timestamp(0) without time zone NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: snippet_versions_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.snippet_versions_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: snippet_versions_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.snippet_versions_id_seq OWNED BY public.snippet_versions.id;


--
-- Name: snippets; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.snippets (
    id character varying(32) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    user_id character varying(32),
    label character varying(255) NOT NULL,
    description text,
    code text DEFAULT ''::text NOT NULL,
    is_active boolean DEFAULT true NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    scope character varying(20) DEFAULT 'owner'::character varying NOT NULL,
    team_id character varying(32),
    args character varying(500),
    "group" character varying(255),
    library_external_id bigint,
    library_external_key character varying(255),
    library_namespace character varying(255),
    library_reference character varying(255),
    library_source_path character varying(255),
    library_source_sha character varying(80),
    library_source_url character varying(255),
    library_imported_at timestamp(0) without time zone,
    stale boolean DEFAULT false NOT NULL,
    snippet_type character varying(20) DEFAULT 'code'::character varying NOT NULL,
    nodal_graph json,
    content_updated_at timestamp(6) without time zone,
    published_version_id bigint
);


--
-- Name: sso_registration_requests; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.sso_registration_requests (
    id bigint NOT NULL,
    registration_request_id bigint NOT NULL,
    identity_provider_id bigint NOT NULL,
    external_subject text NOT NULL,
    external_subject_hash character(64) NOT NULL,
    username character varying(255),
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: sso_registration_requests_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.sso_registration_requests_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: sso_registration_requests_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.sso_registration_requests_id_seq OWNED BY public.sso_registration_requests.id;


--
-- Name: storage_deletions; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.storage_deletions (
    id bigint NOT NULL,
    disk character varying(255) NOT NULL,
    storage_path text NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    last_error text,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: storage_deletions_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.storage_deletions_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: storage_deletions_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.storage_deletions_id_seq OWNED BY public.storage_deletions.id;


--
-- Name: storage_upload_reservations; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.storage_upload_reservations (
    id character varying(32) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    disk character varying(255) NOT NULL,
    status character varying(255) NOT NULL,
    expected_bytes bigint NOT NULL,
    payload json NOT NULL,
    expires_at timestamp(0) without time zone NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: stored_uploads; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.stored_uploads (
    id bigint NOT NULL,
    path character varying(255) NOT NULL,
    storage_path text NOT NULL,
    disk character varying(255) NOT NULL,
    size_bytes bigint NOT NULL,
    mime_type character varying(255),
    checksum_sha256 character varying(64) NOT NULL,
    status character varying(255) NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: stored_uploads_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.stored_uploads_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: stored_uploads_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.stored_uploads_id_seq OWNED BY public.stored_uploads.id;


--
-- Name: team_user; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.team_user (
    id bigint NOT NULL,
    team_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: team_user_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.team_user_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: team_user_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.team_user_id_seq OWNED BY public.team_user.id;


--
-- Name: telescope_entries; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.telescope_entries (
    sequence bigint NOT NULL,
    uuid uuid NOT NULL,
    batch_id uuid NOT NULL,
    family_hash character varying(255),
    should_display_on_index boolean DEFAULT true NOT NULL,
    type character varying(20) NOT NULL,
    content text NOT NULL,
    created_at timestamp(0) without time zone
);


--
-- Name: telescope_entries_sequence_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.telescope_entries_sequence_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: telescope_entries_sequence_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.telescope_entries_sequence_seq OWNED BY public.telescope_entries.sequence;


--
-- Name: telescope_entries_tags; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.telescope_entries_tags (
    entry_uuid uuid NOT NULL,
    tag character varying(255) NOT NULL
);


--
-- Name: telescope_monitoring; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.telescope_monitoring (
    tag character varying(255) NOT NULL
);


--
-- Name: user_external_identities; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.user_external_identities (
    id bigint NOT NULL,
    user_id character varying(32) NOT NULL,
    identity_provider_id bigint NOT NULL,
    external_subject text NOT NULL,
    external_subject_hash character(64) NOT NULL,
    email_snapshot character varying(255),
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: user_external_identities_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.user_external_identities_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: user_external_identities_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.user_external_identities_id_seq OWNED BY public.user_external_identities.id;


--
-- Name: user_variables; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.user_variables (
    id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    key character varying(255) NOT NULL,
    value text NOT NULL,
    type character varying(255) DEFAULT 'text'::character varying NOT NULL,
    scope character varying(255) DEFAULT 'user'::character varying NOT NULL,
    "group" character varying(255),
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    vault_provider character varying(255),
    vault_integration_id character varying(32),
    vault_vault_id character varying(255),
    vault_item_id character varying(255),
    vault_field_label character varying(255),
    vault_field_type character varying(255),
    vault_vault_name character varying(255),
    vault_item_name character varying(255),
    team_id character varying(32),
    stale boolean DEFAULT false NOT NULL
);


--
-- Name: user_workspace; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.user_workspace (
    id bigint NOT NULL,
    workspace_id character varying(32) NOT NULL,
    user_id character varying(32) NOT NULL,
    role character varying(255) DEFAULT 'member'::character varying NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    CONSTRAINT user_workspace_role_check CHECK (((role)::text = ANY (ARRAY['admin'::text, 'manager'::text, 'member'::text])))
);


--
-- Name: user_workspace_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.user_workspace_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: user_workspace_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.user_workspace_id_seq OWNED BY public.user_workspace.id;


--
-- Name: users; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.users (
    id character varying(32) NOT NULL,
    name character varying(255) NOT NULL,
    email character varying(255) NOT NULL,
    avatar_path character varying(255),
    email_verified_at timestamp(0) without time zone,
    password character varying(255) NOT NULL,
    role character varying(255) DEFAULT 'member'::character varying NOT NULL,
    remember_token character varying(100),
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    timezone character varying(64) DEFAULT 'UTC'::character varying NOT NULL,
    explorer_view_mode character varying(10) DEFAULT 'grid'::character varying NOT NULL,
    icon_type character varying(10) DEFAULT 'color'::character varying NOT NULL,
    icon_value character varying(100),
    icon_color character varying(7),
    two_factor_secret text,
    two_factor_recovery_codes text,
    two_factor_confirmed_at timestamp(0) without time zone,
    can_create_workspace boolean DEFAULT true NOT NULL,
    google_id character varying(255),
    github_id character varying(255),
    last_workspace_id character varying(32),
    onboarding_versions json,
    CONSTRAINT users_email_canonical_check CHECK ((((email)::text = btrim((email)::text, ' 	
'::text)) AND ((email)::text = NORMALIZE(email, NFC)) AND ((email)::text <> ''::text) AND ((email)::text !~ '[[:cntrl:]]'::text))),
    CONSTRAINT users_role_check CHECK (((role)::text = ANY ((ARRAY['admin'::character varying, 'member'::character varying])::text[])))
);


--
-- Name: workspace_invitations; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.workspace_invitations (
    id bigint NOT NULL,
    workspace_id character varying(32) NOT NULL,
    invited_by character varying(32) NOT NULL,
    email character varying(255) NOT NULL,
    role character varying(255) DEFAULT 'member'::character varying NOT NULL,
    token character varying(64) NOT NULL,
    expires_at timestamp(0) without time zone NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    can_create_workspace boolean DEFAULT true NOT NULL,
    registration_name character varying(255),
    registration_password character varying(255),
    registration_submitted_at timestamp(0) without time zone,
    registration_email_verified_at timestamp(0) without time zone,
    team_id character varying(32),
    CONSTRAINT workspace_invitations_email_canonical_check CHECK ((((email)::text = btrim((email)::text, ' 	
'::text)) AND ((email)::text = NORMALIZE(email, NFC)) AND ((email)::text <> ''::text) AND ((email)::text !~ '[[:cntrl:]]'::text))),
    CONSTRAINT workspace_invitations_role_check CHECK (((role)::text = ANY ((ARRAY['admin'::character varying, 'manager'::character varying, 'member'::character varying])::text[])))
);


--
-- Name: workspace_invitations_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.workspace_invitations_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: workspace_invitations_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.workspace_invitations_id_seq OWNED BY public.workspace_invitations.id;


--
-- Name: workspace_mcp_settings; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.workspace_mcp_settings (
    id bigint NOT NULL,
    workspace_id character varying(32) NOT NULL,
    enabled boolean DEFAULT true NOT NULL,
    include_unexposed_flow_previews boolean DEFAULT true NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    enabled_tools json,
    stale boolean DEFAULT false NOT NULL
);


--
-- Name: workspace_mcp_settings_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.workspace_mcp_settings_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: workspace_mcp_settings_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.workspace_mcp_settings_id_seq OWNED BY public.workspace_mcp_settings.id;


--
-- Name: workspace_proxies; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.workspace_proxies (
    id bigint NOT NULL,
    workspace_id character varying(32) NOT NULL,
    user_id character varying(32),
    team_id character varying(32),
    label character varying(255) NOT NULL,
    visibility character varying(20) DEFAULT 'owner'::character varying NOT NULL,
    "group" character varying(255),
    scheme character varying(16) NOT NULL,
    host character varying(255) NOT NULL,
    port smallint NOT NULL,
    username text,
    password text,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    country_code character varying(2),
    managed_by_env boolean DEFAULT false NOT NULL,
    managed_key character varying(255)
);


--
-- Name: workspace_proxies_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.workspace_proxies_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: workspace_proxies_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.workspace_proxies_id_seq OWNED BY public.workspace_proxies.id;


--
-- Name: workspace_teams; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.workspace_teams (
    id character varying(32) NOT NULL,
    workspace_id character varying(32) NOT NULL,
    name character varying(255) NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: workspaces; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.workspaces (
    id character varying(32) NOT NULL,
    name character varying(255) NOT NULL,
    slug character varying(255) NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    icon_type character varying(255) DEFAULT 'emoji'::character varying NOT NULL,
    icon_value character varying(100),
    icon_color character varying(7),
    icon_upload_path character varying(255),
    runs_retention_default integer DEFAULT 0 NOT NULL,
    runs_retention_max integer DEFAULT 0 NOT NULL,
    viewport_width smallint DEFAULT '1280'::smallint NOT NULL,
    viewport_height smallint DEFAULT '720'::smallint NOT NULL,
    allow_trigger_advertising boolean DEFAULT true NOT NULL,
    owner_id character varying(32) NOT NULL,
    require_two_factor boolean DEFAULT false NOT NULL,
    default_flow_code text,
    lookup_key character varying(255),
    default_flow_timeout_seconds integer DEFAULT 0 NOT NULL,
    max_flow_timeout_seconds integer DEFAULT 0 NOT NULL,
    max_retries_default smallint DEFAULT '0'::smallint NOT NULL,
    max_retries_max smallint DEFAULT '0'::smallint NOT NULL,
    default_flow_type character varying(20) DEFAULT 'nodal'::character varying NOT NULL,
    default_flow_nodal_graph json,
    debug_log_object_depth smallint DEFAULT '8'::smallint NOT NULL,
    debug_log_array_limit smallint DEFAULT '100'::smallint NOT NULL,
    expires_at timestamp(0) without time zone,
    keyboard_speed smallint DEFAULT '100'::smallint NOT NULL,
    default_user_agent character varying(512),
    default_language character varying(64),
    flow_run_access_follows_visibility boolean DEFAULT false NOT NULL,
    click_markers_enabled boolean DEFAULT true NOT NULL,
    CONSTRAINT workspaces_icon_type_check CHECK (((icon_type)::text = ANY ((ARRAY['emoji'::character varying, 'color'::character varying, 'upload'::character varying])::text[])))
);


--
-- Name: api_keys id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.api_keys ALTER COLUMN id SET DEFAULT nextval('public.api_keys_id_seq'::regclass);


--
-- Name: failed_jobs id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.failed_jobs ALTER COLUMN id SET DEFAULT nextval('public.failed_jobs_id_seq'::regclass);


--
-- Name: flow_repository_links id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_repository_links ALTER COLUMN id SET DEFAULT nextval('public.flow_repository_links_id_seq'::regclass);


--
-- Name: flow_run_artifacts id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_run_artifacts ALTER COLUMN id SET DEFAULT nextval('public.flow_run_artifacts_id_seq'::regclass);


--
-- Name: flow_run_sniff_bodies id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_run_sniff_bodies ALTER COLUMN id SET DEFAULT nextval('public.flow_run_sniff_bodies_id_seq'::regclass);


--
-- Name: flow_runs id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_runs ALTER COLUMN id SET DEFAULT nextval('public.flow_runs_id_seq'::regclass);


--
-- Name: flow_user_cookie_jars id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_user_cookie_jars ALTER COLUMN id SET DEFAULT nextval('public.flow_user_cookie_jars_id_seq'::regclass);


--
-- Name: flow_user_inputs id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_user_inputs ALTER COLUMN id SET DEFAULT nextval('public.flow_user_inputs_id_seq'::regclass);


--
-- Name: flow_versions id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_versions ALTER COLUMN id SET DEFAULT nextval('public.flow_versions_id_seq'::regclass);


--
-- Name: identity_providers id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_providers ALTER COLUMN id SET DEFAULT nextval('public.identity_providers_id_seq'::regclass);


--
-- Name: integration_repositories id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.integration_repositories ALTER COLUMN id SET DEFAULT nextval('public.integration_repositories_id_seq'::regclass);


--
-- Name: jobs id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.jobs ALTER COLUMN id SET DEFAULT nextval('public.jobs_id_seq'::regclass);


--
-- Name: mailbox_domains id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_domains ALTER COLUMN id SET DEFAULT nextval('public.mailbox_domains_id_seq'::regclass);


--
-- Name: mailbox_emails id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_emails ALTER COLUMN id SET DEFAULT nextval('public.mailbox_emails_id_seq'::regclass);


--
-- Name: mailbox_run_messages id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_run_messages ALTER COLUMN id SET DEFAULT nextval('public.mailbox_run_messages_id_seq'::regclass);


--
-- Name: mailbox_run_watchers id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_run_watchers ALTER COLUMN id SET DEFAULT nextval('public.mailbox_run_watchers_id_seq'::regclass);


--
-- Name: mailbox_watcher_rules id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_watcher_rules ALTER COLUMN id SET DEFAULT nextval('public.mailbox_watcher_rules_id_seq'::regclass);


--
-- Name: mcp_access_tokens id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_access_tokens ALTER COLUMN id SET DEFAULT nextval('public.mcp_access_tokens_id_seq'::regclass);


--
-- Name: mcp_broker_authorization_codes id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_broker_authorization_codes ALTER COLUMN id SET DEFAULT nextval('public.mcp_broker_authorization_codes_id_seq'::regclass);


--
-- Name: mcp_oauth_clients id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_clients ALTER COLUMN id SET DEFAULT nextval('public.mcp_oauth_clients_id_seq'::regclass);


--
-- Name: mcp_oauth_connections id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_connections ALTER COLUMN id SET DEFAULT nextval('public.mcp_oauth_connections_id_seq'::regclass);


--
-- Name: mcp_oauth_workspace_grants id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_workspace_grants ALTER COLUMN id SET DEFAULT nextval('public.mcp_oauth_workspace_grants_id_seq'::regclass);


--
-- Name: migrations id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.migrations ALTER COLUMN id SET DEFAULT nextval('public.migrations_id_seq'::regclass);


--
-- Name: private_libraries id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.private_libraries ALTER COLUMN id SET DEFAULT nextval('public.private_libraries_id_seq'::regclass);


--
-- Name: registration_requests id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.registration_requests ALTER COLUMN id SET DEFAULT nextval('public.registration_requests_id_seq'::regclass);


--
-- Name: run_cycle_usages id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.run_cycle_usages ALTER COLUMN id SET DEFAULT nextval('public.run_cycle_usages_id_seq'::regclass);


--
-- Name: snippet_versions id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.snippet_versions ALTER COLUMN id SET DEFAULT nextval('public.snippet_versions_id_seq'::regclass);


--
-- Name: sso_registration_requests id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.sso_registration_requests ALTER COLUMN id SET DEFAULT nextval('public.sso_registration_requests_id_seq'::regclass);


--
-- Name: storage_deletions id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.storage_deletions ALTER COLUMN id SET DEFAULT nextval('public.storage_deletions_id_seq'::regclass);


--
-- Name: stored_uploads id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stored_uploads ALTER COLUMN id SET DEFAULT nextval('public.stored_uploads_id_seq'::regclass);


--
-- Name: team_user id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.team_user ALTER COLUMN id SET DEFAULT nextval('public.team_user_id_seq'::regclass);


--
-- Name: telescope_entries sequence; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.telescope_entries ALTER COLUMN sequence SET DEFAULT nextval('public.telescope_entries_sequence_seq'::regclass);


--
-- Name: user_external_identities id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_external_identities ALTER COLUMN id SET DEFAULT nextval('public.user_external_identities_id_seq'::regclass);


--
-- Name: user_workspace id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_workspace ALTER COLUMN id SET DEFAULT nextval('public.user_workspace_id_seq'::regclass);


--
-- Name: workspace_invitations id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_invitations ALTER COLUMN id SET DEFAULT nextval('public.workspace_invitations_id_seq'::regclass);


--
-- Name: workspace_mcp_settings id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_mcp_settings ALTER COLUMN id SET DEFAULT nextval('public.workspace_mcp_settings_id_seq'::regclass);


--
-- Name: workspace_proxies id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_proxies ALTER COLUMN id SET DEFAULT nextval('public.workspace_proxies_id_seq'::regclass);


--
-- Name: ai_models ai_models_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.ai_models
    ADD CONSTRAINT ai_models_pkey PRIMARY KEY (id);


--
-- Name: api_keys api_keys_key_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.api_keys
    ADD CONSTRAINT api_keys_key_unique UNIQUE (key);


--
-- Name: api_keys api_keys_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.api_keys
    ADD CONSTRAINT api_keys_pkey PRIMARY KEY (id);


--
-- Name: cache_locks cache_locks_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.cache_locks
    ADD CONSTRAINT cache_locks_pkey PRIMARY KEY (key);


--
-- Name: cache cache_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.cache
    ADD CONSTRAINT cache_pkey PRIMARY KEY (key);


--
-- Name: data_table_columns data_table_columns_data_table_id_name_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.data_table_columns
    ADD CONSTRAINT data_table_columns_data_table_id_name_unique UNIQUE (data_table_id, name);


--
-- Name: data_table_columns data_table_columns_data_table_id_position_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.data_table_columns
    ADD CONSTRAINT data_table_columns_data_table_id_position_unique UNIQUE (data_table_id, "position");


--
-- Name: data_table_columns data_table_columns_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.data_table_columns
    ADD CONSTRAINT data_table_columns_pkey PRIMARY KEY (id);


--
-- Name: data_tables data_tables_physical_name_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.data_tables
    ADD CONSTRAINT data_tables_physical_name_unique UNIQUE (physical_name);


--
-- Name: data_tables data_tables_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.data_tables
    ADD CONSTRAINT data_tables_pkey PRIMARY KEY (id);


--
-- Name: email_auth_challenges email_auth_challenges_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.email_auth_challenges
    ADD CONSTRAINT email_auth_challenges_pkey PRIMARY KEY (id);


--
-- Name: user_external_identities external_identity_provider_subject_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_external_identities
    ADD CONSTRAINT external_identity_provider_subject_unique UNIQUE (identity_provider_id, external_subject_hash);


--
-- Name: user_external_identities external_identity_user_provider_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_external_identities
    ADD CONSTRAINT external_identity_user_provider_unique UNIQUE (user_id, identity_provider_id);


--
-- Name: failed_jobs failed_jobs_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.failed_jobs
    ADD CONSTRAINT failed_jobs_pkey PRIMARY KEY (id);


--
-- Name: failed_jobs failed_jobs_uuid_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.failed_jobs
    ADD CONSTRAINT failed_jobs_uuid_unique UNIQUE (uuid);


--
-- Name: flow_actions flow_actions_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_actions
    ADD CONSTRAINT flow_actions_pkey PRIMARY KEY (id);


--
-- Name: flow_repository_links flow_repository_links_flow_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_repository_links
    ADD CONSTRAINT flow_repository_links_flow_id_unique UNIQUE (flow_id);


--
-- Name: flow_repository_links flow_repository_links_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_repository_links
    ADD CONSTRAINT flow_repository_links_pkey PRIMARY KEY (id);


--
-- Name: flow_run_artifacts flow_run_artifacts_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_run_artifacts
    ADD CONSTRAINT flow_run_artifacts_pkey PRIMARY KEY (id);


--
-- Name: flow_run_artifacts flow_run_artifacts_run_type_path_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_run_artifacts
    ADD CONSTRAINT flow_run_artifacts_run_type_path_unique UNIQUE (flow_run_id, type, relative_path);


--
-- Name: flow_run_sniff_bodies flow_run_sniff_bodies_flow_run_id_capture_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_run_sniff_bodies
    ADD CONSTRAINT flow_run_sniff_bodies_flow_run_id_capture_id_unique UNIQUE (flow_run_id, capture_id);


--
-- Name: flow_run_sniff_bodies flow_run_sniff_bodies_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_run_sniff_bodies
    ADD CONSTRAINT flow_run_sniff_bodies_pkey PRIMARY KEY (id);


--
-- Name: flow_runs flow_runs_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_runs
    ADD CONSTRAINT flow_runs_pkey PRIMARY KEY (id);


--
-- Name: flow_runs flow_runs_runtime_wait_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_runs
    ADD CONSTRAINT flow_runs_runtime_wait_id_unique UNIQUE (runtime_wait_id);


--
-- Name: flow_triggers flow_triggers_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_triggers
    ADD CONSTRAINT flow_triggers_pkey PRIMARY KEY (id);


--
-- Name: flow_triggers flow_triggers_token_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_triggers
    ADD CONSTRAINT flow_triggers_token_unique UNIQUE (token);


--
-- Name: flow_user_cookie_jars flow_user_cookie_jars_flow_id_user_id_jar_name_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_user_cookie_jars
    ADD CONSTRAINT flow_user_cookie_jars_flow_id_user_id_jar_name_unique UNIQUE (flow_id, user_id, jar_name);


--
-- Name: flow_user_cookie_jars flow_user_cookie_jars_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_user_cookie_jars
    ADD CONSTRAINT flow_user_cookie_jars_pkey PRIMARY KEY (id);


--
-- Name: flow_user_inputs flow_user_inputs_flow_id_user_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_user_inputs
    ADD CONSTRAINT flow_user_inputs_flow_id_user_id_unique UNIQUE (flow_id, user_id);


--
-- Name: flow_user_inputs flow_user_inputs_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_user_inputs
    ADD CONSTRAINT flow_user_inputs_pkey PRIMARY KEY (id);


--
-- Name: flow_versions flow_versions_flow_id_version_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_versions
    ADD CONSTRAINT flow_versions_flow_id_version_unique UNIQUE (flow_id, version);


--
-- Name: flow_versions flow_versions_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_versions
    ADD CONSTRAINT flow_versions_pkey PRIMARY KEY (id);


--
-- Name: flows flows_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flows
    ADD CONSTRAINT flows_pkey PRIMARY KEY (id);


--
-- Name: folders folders_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.folders
    ADD CONSTRAINT folders_pkey PRIMARY KEY (id);


--
-- Name: identity_providers identity_providers_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_providers
    ADD CONSTRAINT identity_providers_pkey PRIMARY KEY (id);


--
-- Name: identity_providers identity_providers_type_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.identity_providers
    ADD CONSTRAINT identity_providers_type_unique UNIQUE (type);


--
-- Name: integration_repositories integration_repositories_integration_id_external_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.integration_repositories
    ADD CONSTRAINT integration_repositories_integration_id_external_id_unique UNIQUE (integration_id, external_id);


--
-- Name: integration_repositories integration_repositories_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.integration_repositories
    ADD CONSTRAINT integration_repositories_pkey PRIMARY KEY (id);


--
-- Name: integrations integrations_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.integrations
    ADD CONSTRAINT integrations_pkey PRIMARY KEY (id);


--
-- Name: integrations integrations_webhook_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.integrations
    ADD CONSTRAINT integrations_webhook_id_unique UNIQUE (webhook_id);


--
-- Name: job_batches job_batches_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.job_batches
    ADD CONSTRAINT job_batches_pkey PRIMARY KEY (id);


--
-- Name: jobs jobs_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.jobs
    ADD CONSTRAINT jobs_pkey PRIMARY KEY (id);


--
-- Name: mailbox_domains mailbox_domains_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_domains
    ADD CONSTRAINT mailbox_domains_pkey PRIMARY KEY (id);


--
-- Name: mailbox_domains mailbox_domains_workspace_id_name_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_domains
    ADD CONSTRAINT mailbox_domains_workspace_id_name_unique UNIQUE (workspace_id, name);


--
-- Name: mailbox_emails mailbox_emails_ingestion_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_emails
    ADD CONSTRAINT mailbox_emails_ingestion_unique UNIQUE (mailbox_id, ingestion_key);


--
-- Name: mailbox_emails mailbox_emails_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_emails
    ADD CONSTRAINT mailbox_emails_pkey PRIMARY KEY (id);


--
-- Name: mailbox_run_messages mailbox_run_messages_delivery_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_run_messages
    ADD CONSTRAINT mailbox_run_messages_delivery_unique UNIQUE (flow_run_id, mailbox_email_id, mailbox_watcher_id);


--
-- Name: mailbox_run_messages mailbox_run_messages_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_run_messages
    ADD CONSTRAINT mailbox_run_messages_pkey PRIMARY KEY (id);


--
-- Name: mailbox_run_watchers mailbox_run_watchers_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_run_watchers
    ADD CONSTRAINT mailbox_run_watchers_pkey PRIMARY KEY (id);


--
-- Name: mailbox_run_watchers mailbox_run_watchers_run_name_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_run_watchers
    ADD CONSTRAINT mailbox_run_watchers_run_name_unique UNIQUE (flow_run_id, watcher_name);


--
-- Name: mailbox_watcher_rules mailbox_watcher_rules_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_watcher_rules
    ADD CONSTRAINT mailbox_watcher_rules_pkey PRIMARY KEY (id);


--
-- Name: mailbox_watchers mailbox_watchers_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_watchers
    ADD CONSTRAINT mailbox_watchers_pkey PRIMARY KEY (id);


--
-- Name: mailboxes mailboxes_address_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailboxes
    ADD CONSTRAINT mailboxes_address_unique UNIQUE (address);


--
-- Name: mailboxes mailboxes_domain_id_slug_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailboxes
    ADD CONSTRAINT mailboxes_domain_id_slug_unique UNIQUE (domain_id, slug);


--
-- Name: mailboxes mailboxes_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailboxes
    ADD CONSTRAINT mailboxes_pkey PRIMARY KEY (id);


--
-- Name: mcp_access_tokens mcp_access_tokens_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_access_tokens
    ADD CONSTRAINT mcp_access_tokens_pkey PRIMARY KEY (id);


--
-- Name: mcp_access_tokens mcp_access_tokens_token_hash_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_access_tokens
    ADD CONSTRAINT mcp_access_tokens_token_hash_unique UNIQUE (token_hash);


--
-- Name: mcp_broker_authorization_codes mcp_broker_authorization_codes_code_hash_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_broker_authorization_codes
    ADD CONSTRAINT mcp_broker_authorization_codes_code_hash_unique UNIQUE (code_hash);


--
-- Name: mcp_broker_authorization_codes mcp_broker_authorization_codes_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_broker_authorization_codes
    ADD CONSTRAINT mcp_broker_authorization_codes_pkey PRIMARY KEY (id);


--
-- Name: mcp_credentials mcp_credentials_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_credentials
    ADD CONSTRAINT mcp_credentials_pkey PRIMARY KEY (id);


--
-- Name: mcp_oauth_clients mcp_oauth_clients_oauth_client_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_clients
    ADD CONSTRAINT mcp_oauth_clients_oauth_client_id_unique UNIQUE (oauth_client_id);


--
-- Name: mcp_oauth_clients mcp_oauth_clients_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_clients
    ADD CONSTRAINT mcp_oauth_clients_pkey PRIMARY KEY (id);


--
-- Name: mcp_oauth_connections mcp_oauth_connections_oauth_access_token_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_connections
    ADD CONSTRAINT mcp_oauth_connections_oauth_access_token_id_unique UNIQUE (oauth_access_token_id);


--
-- Name: mcp_oauth_connections mcp_oauth_connections_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_connections
    ADD CONSTRAINT mcp_oauth_connections_pkey PRIMARY KEY (id);


--
-- Name: mcp_oauth_workspace_grants mcp_oauth_workspace_grants_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_workspace_grants
    ADD CONSTRAINT mcp_oauth_workspace_grants_pkey PRIMARY KEY (id);


--
-- Name: mcp_oauth_workspace_grants mcp_oauth_workspace_grants_user_id_oauth_client_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_workspace_grants
    ADD CONSTRAINT mcp_oauth_workspace_grants_user_id_oauth_client_id_unique UNIQUE (user_id, oauth_client_id);


--
-- Name: media_assets media_assets_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.media_assets
    ADD CONSTRAINT media_assets_pkey PRIMARY KEY (id);


--
-- Name: media_assets media_assets_stored_upload_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.media_assets
    ADD CONSTRAINT media_assets_stored_upload_id_unique UNIQUE (stored_upload_id);


--
-- Name: media_assets media_assets_thumbnail_stored_upload_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.media_assets
    ADD CONSTRAINT media_assets_thumbnail_stored_upload_id_unique UNIQUE (thumbnail_stored_upload_id);


--
-- Name: media_folders media_folders_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.media_folders
    ADD CONSTRAINT media_folders_pkey PRIMARY KEY (id);


--
-- Name: migrations migrations_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.migrations
    ADD CONSTRAINT migrations_pkey PRIMARY KEY (id);


--
-- Name: notification_channels notification_channels_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.notification_channels
    ADD CONSTRAINT notification_channels_pkey PRIMARY KEY (id);


--
-- Name: oauth_access_tokens oauth_access_tokens_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.oauth_access_tokens
    ADD CONSTRAINT oauth_access_tokens_pkey PRIMARY KEY (id);


--
-- Name: oauth_auth_codes oauth_auth_codes_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.oauth_auth_codes
    ADD CONSTRAINT oauth_auth_codes_pkey PRIMARY KEY (id);


--
-- Name: oauth_clients oauth_clients_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.oauth_clients
    ADD CONSTRAINT oauth_clients_pkey PRIMARY KEY (id);


--
-- Name: oauth_device_codes oauth_device_codes_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.oauth_device_codes
    ADD CONSTRAINT oauth_device_codes_pkey PRIMARY KEY (id);


--
-- Name: oauth_device_codes oauth_device_codes_user_code_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.oauth_device_codes
    ADD CONSTRAINT oauth_device_codes_user_code_unique UNIQUE (user_code);


--
-- Name: oauth_refresh_tokens oauth_refresh_tokens_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.oauth_refresh_tokens
    ADD CONSTRAINT oauth_refresh_tokens_pkey PRIMARY KEY (id);


--
-- Name: password_reset_tokens password_reset_tokens_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.password_reset_tokens
    ADD CONSTRAINT password_reset_tokens_pkey PRIMARY KEY (email);


--
-- Name: private_libraries private_libraries_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.private_libraries
    ADD CONSTRAINT private_libraries_pkey PRIMARY KEY (id);


--
-- Name: registration_requests registration_requests_email_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.registration_requests
    ADD CONSTRAINT registration_requests_email_unique UNIQUE (email);


--
-- Name: registration_requests registration_requests_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.registration_requests
    ADD CONSTRAINT registration_requests_pkey PRIMARY KEY (id);


--
-- Name: run_cycle_usages run_cycle_usages_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.run_cycle_usages
    ADD CONSTRAINT run_cycle_usages_pkey PRIMARY KEY (id);


--
-- Name: run_cycle_usages run_cycle_usages_starts_at_ends_at_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.run_cycle_usages
    ADD CONSTRAINT run_cycle_usages_starts_at_ends_at_unique UNIQUE (starts_at, ends_at);


--
-- Name: sessions sessions_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.sessions
    ADD CONSTRAINT sessions_pkey PRIMARY KEY (id);


--
-- Name: settings settings_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.settings
    ADD CONSTRAINT settings_pkey PRIMARY KEY (key);


--
-- Name: snippet_versions snippet_versions_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.snippet_versions
    ADD CONSTRAINT snippet_versions_pkey PRIMARY KEY (id);


--
-- Name: snippet_versions snippet_versions_snippet_id_version_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.snippet_versions
    ADD CONSTRAINT snippet_versions_snippet_id_version_unique UNIQUE (snippet_id, version);


--
-- Name: snippets snippets_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.snippets
    ADD CONSTRAINT snippets_pkey PRIMARY KEY (id);


--
-- Name: sso_registration_requests sso_registration_provider_subject_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.sso_registration_requests
    ADD CONSTRAINT sso_registration_provider_subject_unique UNIQUE (identity_provider_id, external_subject_hash);


--
-- Name: sso_registration_requests sso_registration_requests_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.sso_registration_requests
    ADD CONSTRAINT sso_registration_requests_pkey PRIMARY KEY (id);


--
-- Name: sso_registration_requests sso_registration_requests_registration_request_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.sso_registration_requests
    ADD CONSTRAINT sso_registration_requests_registration_request_id_unique UNIQUE (registration_request_id);


--
-- Name: storage_deletions storage_deletions_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.storage_deletions
    ADD CONSTRAINT storage_deletions_pkey PRIMARY KEY (id);


--
-- Name: storage_upload_reservations storage_upload_reservations_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.storage_upload_reservations
    ADD CONSTRAINT storage_upload_reservations_pkey PRIMARY KEY (id);


--
-- Name: stored_uploads stored_uploads_path_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stored_uploads
    ADD CONSTRAINT stored_uploads_path_unique UNIQUE (path);


--
-- Name: stored_uploads stored_uploads_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stored_uploads
    ADD CONSTRAINT stored_uploads_pkey PRIMARY KEY (id);


--
-- Name: team_user team_user_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.team_user
    ADD CONSTRAINT team_user_pkey PRIMARY KEY (id);


--
-- Name: team_user team_user_team_id_user_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.team_user
    ADD CONSTRAINT team_user_team_id_user_id_unique UNIQUE (team_id, user_id);


--
-- Name: telescope_entries telescope_entries_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.telescope_entries
    ADD CONSTRAINT telescope_entries_pkey PRIMARY KEY (sequence);


--
-- Name: telescope_entries_tags telescope_entries_tags_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.telescope_entries_tags
    ADD CONSTRAINT telescope_entries_tags_pkey PRIMARY KEY (entry_uuid, tag);


--
-- Name: telescope_entries telescope_entries_uuid_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.telescope_entries
    ADD CONSTRAINT telescope_entries_uuid_unique UNIQUE (uuid);


--
-- Name: telescope_monitoring telescope_monitoring_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.telescope_monitoring
    ADD CONSTRAINT telescope_monitoring_pkey PRIMARY KEY (tag);


--
-- Name: user_external_identities user_external_identities_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_external_identities
    ADD CONSTRAINT user_external_identities_pkey PRIMARY KEY (id);


--
-- Name: user_variables user_variables_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_variables
    ADD CONSTRAINT user_variables_pkey PRIMARY KEY (id);


--
-- Name: user_workspace user_workspace_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_workspace
    ADD CONSTRAINT user_workspace_pkey PRIMARY KEY (id);


--
-- Name: user_workspace user_workspace_workspace_id_user_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_workspace
    ADD CONSTRAINT user_workspace_workspace_id_user_id_unique UNIQUE (workspace_id, user_id);


--
-- Name: users users_email_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.users
    ADD CONSTRAINT users_email_unique UNIQUE (email);


--
-- Name: users users_github_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.users
    ADD CONSTRAINT users_github_id_unique UNIQUE (github_id);


--
-- Name: users users_google_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.users
    ADD CONSTRAINT users_google_id_unique UNIQUE (google_id);


--
-- Name: users users_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.users
    ADD CONSTRAINT users_pkey PRIMARY KEY (id);


--
-- Name: workspace_invitations workspace_invitations_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_invitations
    ADD CONSTRAINT workspace_invitations_pkey PRIMARY KEY (id);


--
-- Name: workspace_invitations workspace_invitations_token_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_invitations
    ADD CONSTRAINT workspace_invitations_token_unique UNIQUE (token);


--
-- Name: workspace_mcp_settings workspace_mcp_settings_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_mcp_settings
    ADD CONSTRAINT workspace_mcp_settings_pkey PRIMARY KEY (id);


--
-- Name: workspace_mcp_settings workspace_mcp_settings_workspace_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_mcp_settings
    ADD CONSTRAINT workspace_mcp_settings_workspace_id_unique UNIQUE (workspace_id);


--
-- Name: workspace_proxies workspace_proxies_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_proxies
    ADD CONSTRAINT workspace_proxies_pkey PRIMARY KEY (id);


--
-- Name: workspace_proxies workspace_proxies_workspace_id_label_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_proxies
    ADD CONSTRAINT workspace_proxies_workspace_id_label_unique UNIQUE (workspace_id, label);


--
-- Name: workspace_proxies workspace_proxies_workspace_id_managed_key_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_proxies
    ADD CONSTRAINT workspace_proxies_workspace_id_managed_key_unique UNIQUE (workspace_id, managed_key);


--
-- Name: workspace_teams workspace_teams_id_workspace_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_teams
    ADD CONSTRAINT workspace_teams_id_workspace_id_unique UNIQUE (id, workspace_id);


--
-- Name: workspace_teams workspace_teams_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_teams
    ADD CONSTRAINT workspace_teams_pkey PRIMARY KEY (id);


--
-- Name: workspace_teams workspace_teams_workspace_id_name_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_teams
    ADD CONSTRAINT workspace_teams_workspace_id_name_unique UNIQUE (workspace_id, name);


--
-- Name: workspaces workspaces_lookup_key_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspaces
    ADD CONSTRAINT workspaces_lookup_key_unique UNIQUE (lookup_key);


--
-- Name: workspaces workspaces_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspaces
    ADD CONSTRAINT workspaces_pkey PRIMARY KEY (id);


--
-- Name: workspaces workspaces_slug_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspaces
    ADD CONSTRAINT workspaces_slug_unique UNIQUE (slug);


--
-- Name: ai_models_stale_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX ai_models_stale_index ON public.ai_models USING btree (stale);


--
-- Name: ai_models_workspace_id_ai_integration_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX ai_models_workspace_id_ai_integration_id_index ON public.ai_models USING btree (workspace_id, ai_integration_id);


--
-- Name: cache_expiration_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX cache_expiration_index ON public.cache USING btree (expiration);


--
-- Name: cache_locks_expiration_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX cache_locks_expiration_index ON public.cache_locks USING btree (expiration);


--
-- Name: data_tables_workspace_id_group_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX data_tables_workspace_id_group_index ON public.data_tables USING btree (workspace_id, "group");


--
-- Name: data_tables_workspace_id_team_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX data_tables_workspace_id_team_id_index ON public.data_tables USING btree (workspace_id, team_id);


--
-- Name: data_tables_workspace_id_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX data_tables_workspace_id_user_id_index ON public.data_tables USING btree (workspace_id, user_id);


--
-- Name: data_tables_workspace_id_visibility_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX data_tables_workspace_id_visibility_index ON public.data_tables USING btree (workspace_id, visibility);


--
-- Name: email_auth_challenges_email_consumed_at_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX email_auth_challenges_email_consumed_at_index ON public.email_auth_challenges USING btree (email, consumed_at);


--
-- Name: email_auth_challenges_email_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX email_auth_challenges_email_index ON public.email_auth_challenges USING btree (email);


--
-- Name: flow_actions_flow_id_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX flow_actions_flow_id_user_id_index ON public.flow_actions USING btree (flow_id, user_id);


--
-- Name: flow_run_artifacts_run_type_status_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX flow_run_artifacts_run_type_status_index ON public.flow_run_artifacts USING btree (flow_run_id, type, status);


--
-- Name: flow_runs_flow_id_status_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX flow_runs_flow_id_status_index ON public.flow_runs USING btree (flow_id, status);


--
-- Name: flow_runs_production_cycle_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX flow_runs_production_cycle_index ON public.flow_runs USING btree (is_production, created_at);


--
-- Name: flow_runs_status_queue_index_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX flow_runs_status_queue_index_index ON public.flow_runs USING btree (status, queue_index);


--
-- Name: flow_triggers_flow_id_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX flow_triggers_flow_id_user_id_index ON public.flow_triggers USING btree (flow_id, user_id);


--
-- Name: flow_triggers_token_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX flow_triggers_token_index ON public.flow_triggers USING btree (token);


--
-- Name: flow_triggers_type_is_active_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX flow_triggers_type_is_active_index ON public.flow_triggers USING btree (type, is_active);


--
-- Name: flows_available_in_mcp_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX flows_available_in_mcp_index ON public.flows USING btree (available_in_mcp);


--
-- Name: flows_library_namespace_library_reference_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX flows_library_namespace_library_reference_index ON public.flows USING btree (library_namespace, library_reference);


--
-- Name: flows_workspace_id_folder_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX flows_workspace_id_folder_id_index ON public.flows USING btree (workspace_id, folder_id);


--
-- Name: flows_workspace_id_owner_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX flows_workspace_id_owner_id_index ON public.flows USING btree (workspace_id, owner_id);


--
-- Name: folders_workspace_id_parent_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX folders_workspace_id_parent_id_index ON public.folders USING btree (workspace_id, parent_id);


--
-- Name: integrations_stale_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX integrations_stale_index ON public.integrations USING btree (stale);


--
-- Name: jobs_queue_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX jobs_queue_index ON public.jobs USING btree (queue);


--
-- Name: mailbox_domains_stale_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mailbox_domains_stale_index ON public.mailbox_domains USING btree (stale);


--
-- Name: mailbox_emails_delivery_retry_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mailbox_emails_delivery_retry_index ON public.mailbox_emails USING btree (delivery_status, delivery_attempted_at);


--
-- Name: mailbox_emails_mailbox_id_received_at_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mailbox_emails_mailbox_id_received_at_index ON public.mailbox_emails USING btree (mailbox_id, received_at);


--
-- Name: mailbox_emails_payload_retention_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mailbox_emails_payload_retention_index ON public.mailbox_emails USING btree (payload_scrubbed_at, received_at);


--
-- Name: mailbox_run_messages_claim_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mailbox_run_messages_claim_index ON public.mailbox_run_messages USING btree (flow_run_id, watcher_name, status, created_at);


--
-- Name: mailbox_run_messages_consumed_retention_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mailbox_run_messages_consumed_retention_index ON public.mailbox_run_messages USING btree (status, consumed_at);


--
-- Name: mailbox_run_messages_expired_retention_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mailbox_run_messages_expired_retention_index ON public.mailbox_run_messages USING btree (status, expired_at);


--
-- Name: mailbox_run_messages_expiry_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mailbox_run_messages_expiry_index ON public.mailbox_run_messages USING btree (flow_run_id, status, expires_at);


--
-- Name: mailbox_run_messages_mailbox_email_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mailbox_run_messages_mailbox_email_id_index ON public.mailbox_run_messages USING btree (mailbox_email_id);


--
-- Name: mailbox_run_messages_mailbox_watcher_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mailbox_run_messages_mailbox_watcher_id_index ON public.mailbox_run_messages USING btree (mailbox_watcher_id);


--
-- Name: mailbox_run_messages_status_lease_expires_at_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mailbox_run_messages_status_lease_expires_at_index ON public.mailbox_run_messages USING btree (status, lease_expires_at);


--
-- Name: mailbox_run_watchers_mailbox_watcher_id_flow_run_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mailbox_run_watchers_mailbox_watcher_id_flow_run_id_index ON public.mailbox_run_watchers USING btree (mailbox_watcher_id, flow_run_id);


--
-- Name: mailbox_watchers_stale_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mailbox_watchers_stale_index ON public.mailbox_watchers USING btree (stale);


--
-- Name: mailboxes_stale_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mailboxes_stale_index ON public.mailboxes USING btree (stale);


--
-- Name: mcp_access_tokens_broker_created_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_access_tokens_broker_created_index ON public.mcp_access_tokens USING btree (broker_created);


--
-- Name: mcp_access_tokens_revoked_at_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_access_tokens_revoked_at_index ON public.mcp_access_tokens USING btree (revoked_at);


--
-- Name: mcp_access_tokens_stale_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_access_tokens_stale_index ON public.mcp_access_tokens USING btree (stale);


--
-- Name: mcp_access_tokens_workspace_id_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_access_tokens_workspace_id_user_id_index ON public.mcp_access_tokens USING btree (workspace_id, user_id);


--
-- Name: mcp_broker_authorization_codes_expires_at_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_broker_authorization_codes_expires_at_index ON public.mcp_broker_authorization_codes USING btree (expires_at);


--
-- Name: mcp_broker_authorization_codes_workspace_id_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_broker_authorization_codes_workspace_id_user_id_index ON public.mcp_broker_authorization_codes USING btree (workspace_id, user_id);


--
-- Name: mcp_credentials_workspace_id_is_active_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_credentials_workspace_id_is_active_index ON public.mcp_credentials USING btree (workspace_id, is_active);


--
-- Name: mcp_credentials_workspace_id_scope_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_credentials_workspace_id_scope_index ON public.mcp_credentials USING btree (workspace_id, scope);


--
-- Name: mcp_oauth_clients_revoked_at_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_oauth_clients_revoked_at_index ON public.mcp_oauth_clients USING btree (revoked_at);


--
-- Name: mcp_oauth_clients_stale_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_oauth_clients_stale_index ON public.mcp_oauth_clients USING btree (stale);


--
-- Name: mcp_oauth_clients_workspace_id_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_oauth_clients_workspace_id_user_id_index ON public.mcp_oauth_clients USING btree (workspace_id, user_id);


--
-- Name: mcp_oauth_connections_oauth_client_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_oauth_connections_oauth_client_id_index ON public.mcp_oauth_connections USING btree (oauth_client_id);


--
-- Name: mcp_oauth_connections_revoked_at_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_oauth_connections_revoked_at_index ON public.mcp_oauth_connections USING btree (revoked_at);


--
-- Name: mcp_oauth_connections_stale_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_oauth_connections_stale_index ON public.mcp_oauth_connections USING btree (stale);


--
-- Name: mcp_oauth_connections_workspace_id_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX mcp_oauth_connections_workspace_id_user_id_index ON public.mcp_oauth_connections USING btree (workspace_id, user_id);


--
-- Name: media_assets_workspace_id_folder_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX media_assets_workspace_id_folder_id_index ON public.media_assets USING btree (workspace_id, folder_id);


--
-- Name: media_assets_workspace_id_team_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX media_assets_workspace_id_team_id_index ON public.media_assets USING btree (workspace_id, team_id);


--
-- Name: media_assets_workspace_id_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX media_assets_workspace_id_user_id_index ON public.media_assets USING btree (workspace_id, user_id);


--
-- Name: media_assets_workspace_id_visibility_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX media_assets_workspace_id_visibility_index ON public.media_assets USING btree (workspace_id, visibility);


--
-- Name: media_folders_workspace_id_parent_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX media_folders_workspace_id_parent_id_index ON public.media_folders USING btree (workspace_id, parent_id);


--
-- Name: media_folders_workspace_id_team_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX media_folders_workspace_id_team_id_index ON public.media_folders USING btree (workspace_id, team_id);


--
-- Name: media_folders_workspace_id_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX media_folders_workspace_id_user_id_index ON public.media_folders USING btree (workspace_id, user_id);


--
-- Name: media_folders_workspace_id_visibility_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX media_folders_workspace_id_visibility_index ON public.media_folders USING btree (workspace_id, visibility);


--
-- Name: notification_channels_stale_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX notification_channels_stale_index ON public.notification_channels USING btree (stale);


--
-- Name: notification_channels_workspace_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX notification_channels_workspace_id_index ON public.notification_channels USING btree (workspace_id);


--
-- Name: oauth_access_tokens_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX oauth_access_tokens_user_id_index ON public.oauth_access_tokens USING btree (user_id);


--
-- Name: oauth_auth_codes_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX oauth_auth_codes_user_id_index ON public.oauth_auth_codes USING btree (user_id);


--
-- Name: oauth_clients_owner_type_owner_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX oauth_clients_owner_type_owner_id_index ON public.oauth_clients USING btree (owner_type, owner_id);


--
-- Name: oauth_device_codes_client_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX oauth_device_codes_client_id_index ON public.oauth_device_codes USING btree (client_id);


--
-- Name: oauth_device_codes_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX oauth_device_codes_user_id_index ON public.oauth_device_codes USING btree (user_id);


--
-- Name: oauth_refresh_tokens_access_token_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX oauth_refresh_tokens_access_token_id_index ON public.oauth_refresh_tokens USING btree (access_token_id);


--
-- Name: private_libraries_stale_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX private_libraries_stale_index ON public.private_libraries USING btree (stale);


--
-- Name: private_libraries_workspace_id_team_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX private_libraries_workspace_id_team_id_index ON public.private_libraries USING btree (workspace_id, team_id);


--
-- Name: private_libraries_workspace_id_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX private_libraries_workspace_id_user_id_index ON public.private_libraries USING btree (workspace_id, user_id);


--
-- Name: private_libraries_workspace_id_visibility_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX private_libraries_workspace_id_visibility_index ON public.private_libraries USING btree (workspace_id, visibility);


--
-- Name: registration_requests_origin_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX registration_requests_origin_index ON public.registration_requests USING btree (origin);


--
-- Name: sessions_last_activity_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX sessions_last_activity_index ON public.sessions USING btree (last_activity);


--
-- Name: sessions_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX sessions_user_id_index ON public.sessions USING btree (user_id);


--
-- Name: snippets_library_namespace_library_reference_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX snippets_library_namespace_library_reference_index ON public.snippets USING btree (library_namespace, library_reference);


--
-- Name: snippets_stale_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX snippets_stale_index ON public.snippets USING btree (stale);


--
-- Name: storage_deletions_attempts_created_at_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX storage_deletions_attempts_created_at_index ON public.storage_deletions USING btree (attempts, created_at);


--
-- Name: storage_upload_reservations_expires_at_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX storage_upload_reservations_expires_at_index ON public.storage_upload_reservations USING btree (expires_at);


--
-- Name: storage_upload_reservations_status_expires_at_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX storage_upload_reservations_status_expires_at_index ON public.storage_upload_reservations USING btree (status, expires_at);


--
-- Name: storage_upload_reservations_status_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX storage_upload_reservations_status_index ON public.storage_upload_reservations USING btree (status);


--
-- Name: storage_upload_reservations_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX storage_upload_reservations_user_id_index ON public.storage_upload_reservations USING btree (user_id);


--
-- Name: storage_upload_reservations_workspace_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX storage_upload_reservations_workspace_id_index ON public.storage_upload_reservations USING btree (workspace_id);


--
-- Name: stored_uploads_disk_status_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX stored_uploads_disk_status_index ON public.stored_uploads USING btree (disk, status);


--
-- Name: team_user_user_id_team_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX team_user_user_id_team_id_index ON public.team_user USING btree (user_id, team_id);


--
-- Name: telescope_entries_batch_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX telescope_entries_batch_id_index ON public.telescope_entries USING btree (batch_id);


--
-- Name: telescope_entries_created_at_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX telescope_entries_created_at_index ON public.telescope_entries USING btree (created_at);


--
-- Name: telescope_entries_family_hash_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX telescope_entries_family_hash_index ON public.telescope_entries USING btree (family_hash);


--
-- Name: telescope_entries_tags_tag_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX telescope_entries_tags_tag_index ON public.telescope_entries_tags USING btree (tag);


--
-- Name: telescope_entries_type_should_display_on_index_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX telescope_entries_type_should_display_on_index_index ON public.telescope_entries USING btree (type, should_display_on_index);


--
-- Name: user_variables_stale_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX user_variables_stale_index ON public.user_variables USING btree (stale);


--
-- Name: users_email_lower_unique; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX users_email_lower_unique ON public.users USING btree (lower((email)::text));


--
-- Name: workspace_invitations_email_workspace_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX workspace_invitations_email_workspace_id_index ON public.workspace_invitations USING btree (email, workspace_id);


--
-- Name: workspace_invitations_workspace_email_lower_unique; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX workspace_invitations_workspace_email_lower_unique ON public.workspace_invitations USING btree (workspace_id, lower((email)::text));


--
-- Name: workspace_mcp_settings_stale_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX workspace_mcp_settings_stale_index ON public.workspace_mcp_settings USING btree (stale);


--
-- Name: workspace_proxies_workspace_id_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX workspace_proxies_workspace_id_id_index ON public.workspace_proxies USING btree (workspace_id, id);


--
-- Name: workspace_proxies_workspace_id_managed_by_env_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX workspace_proxies_workspace_id_managed_by_env_index ON public.workspace_proxies USING btree (workspace_id, managed_by_env);


--
-- Name: workspace_proxies_workspace_id_team_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX workspace_proxies_workspace_id_team_id_index ON public.workspace_proxies USING btree (workspace_id, team_id);


--
-- Name: workspace_proxies_workspace_id_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX workspace_proxies_workspace_id_user_id_index ON public.workspace_proxies USING btree (workspace_id, user_id);


--
-- Name: workspace_proxies_workspace_id_visibility_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX workspace_proxies_workspace_id_visibility_index ON public.workspace_proxies USING btree (workspace_id, visibility);


--
-- Name: workspaces_expires_at_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX workspaces_expires_at_index ON public.workspaces USING btree (expires_at);


--
-- Name: ai_models ai_models_ai_integration_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.ai_models
    ADD CONSTRAINT ai_models_ai_integration_id_foreign FOREIGN KEY (ai_integration_id) REFERENCES public.integrations(id) ON DELETE RESTRICT;


--
-- Name: ai_models ai_models_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.ai_models
    ADD CONSTRAINT ai_models_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: ai_models ai_models_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.ai_models
    ADD CONSTRAINT ai_models_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: ai_models ai_models_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.ai_models
    ADD CONSTRAINT ai_models_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: api_keys api_keys_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.api_keys
    ADD CONSTRAINT api_keys_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: data_table_columns data_table_columns_data_table_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.data_table_columns
    ADD CONSTRAINT data_table_columns_data_table_id_foreign FOREIGN KEY (data_table_id) REFERENCES public.data_tables(id) ON DELETE CASCADE;


--
-- Name: data_tables data_tables_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.data_tables
    ADD CONSTRAINT data_tables_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: data_tables data_tables_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.data_tables
    ADD CONSTRAINT data_tables_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: data_tables data_tables_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.data_tables
    ADD CONSTRAINT data_tables_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: flow_actions flow_actions_flow_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_actions
    ADD CONSTRAINT flow_actions_flow_id_foreign FOREIGN KEY (flow_id) REFERENCES public.flows(id) ON DELETE CASCADE;


--
-- Name: flow_actions flow_actions_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_actions
    ADD CONSTRAINT flow_actions_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: flow_actions flow_actions_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_actions
    ADD CONSTRAINT flow_actions_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: flow_repository_links flow_repository_links_flow_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_repository_links
    ADD CONSTRAINT flow_repository_links_flow_id_foreign FOREIGN KEY (flow_id) REFERENCES public.flows(id) ON DELETE CASCADE;


--
-- Name: flow_repository_links flow_repository_links_integration_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_repository_links
    ADD CONSTRAINT flow_repository_links_integration_id_foreign FOREIGN KEY (integration_id) REFERENCES public.integrations(id) ON DELETE SET NULL;


--
-- Name: flow_run_artifacts flow_run_artifacts_flow_run_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_run_artifacts
    ADD CONSTRAINT flow_run_artifacts_flow_run_id_foreign FOREIGN KEY (flow_run_id) REFERENCES public.flow_runs(id) ON DELETE CASCADE;


--
-- Name: flow_run_sniff_bodies flow_run_sniff_bodies_flow_run_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_run_sniff_bodies
    ADD CONSTRAINT flow_run_sniff_bodies_flow_run_id_foreign FOREIGN KEY (flow_run_id) REFERENCES public.flow_runs(id) ON DELETE CASCADE;


--
-- Name: flow_runs flow_runs_flow_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_runs
    ADD CONSTRAINT flow_runs_flow_id_foreign FOREIGN KEY (flow_id) REFERENCES public.flows(id) ON DELETE CASCADE;


--
-- Name: flow_runs flow_runs_flow_version_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_runs
    ADD CONSTRAINT flow_runs_flow_version_id_foreign FOREIGN KEY (flow_version_id) REFERENCES public.flow_versions(id) ON DELETE SET NULL;


--
-- Name: flow_runs flow_runs_trigger_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_runs
    ADD CONSTRAINT flow_runs_trigger_id_foreign FOREIGN KEY (trigger_id) REFERENCES public.flow_triggers(id) ON DELETE SET NULL;


--
-- Name: flow_runs flow_runs_triggered_by_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_runs
    ADD CONSTRAINT flow_runs_triggered_by_foreign FOREIGN KEY (triggered_by) REFERENCES public.users(id) ON DELETE SET NULL;


--
-- Name: flow_triggers flow_triggers_flow_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_triggers
    ADD CONSTRAINT flow_triggers_flow_id_foreign FOREIGN KEY (flow_id) REFERENCES public.flows(id) ON DELETE CASCADE;


--
-- Name: flow_triggers flow_triggers_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_triggers
    ADD CONSTRAINT flow_triggers_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: flow_triggers flow_triggers_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_triggers
    ADD CONSTRAINT flow_triggers_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: flow_triggers flow_triggers_workspace_proxy_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_triggers
    ADD CONSTRAINT flow_triggers_workspace_proxy_id_foreign FOREIGN KEY (workspace_proxy_id) REFERENCES public.workspace_proxies(id) ON DELETE RESTRICT;


--
-- Name: flow_user_cookie_jars flow_user_cookie_jars_flow_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_user_cookie_jars
    ADD CONSTRAINT flow_user_cookie_jars_flow_id_foreign FOREIGN KEY (flow_id) REFERENCES public.flows(id) ON DELETE CASCADE;


--
-- Name: flow_user_cookie_jars flow_user_cookie_jars_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_user_cookie_jars
    ADD CONSTRAINT flow_user_cookie_jars_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: flow_user_inputs flow_user_inputs_flow_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_user_inputs
    ADD CONSTRAINT flow_user_inputs_flow_id_foreign FOREIGN KEY (flow_id) REFERENCES public.flows(id) ON DELETE CASCADE;


--
-- Name: flow_user_inputs flow_user_inputs_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_user_inputs
    ADD CONSTRAINT flow_user_inputs_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: flow_versions flow_versions_flow_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_versions
    ADD CONSTRAINT flow_versions_flow_id_foreign FOREIGN KEY (flow_id) REFERENCES public.flows(id) ON DELETE CASCADE;


--
-- Name: flow_versions flow_versions_published_by_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flow_versions
    ADD CONSTRAINT flow_versions_published_by_foreign FOREIGN KEY (published_by) REFERENCES public.users(id) ON DELETE SET NULL;


--
-- Name: flows flows_folder_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flows
    ADD CONSTRAINT flows_folder_id_foreign FOREIGN KEY (folder_id) REFERENCES public.folders(id) ON DELETE SET NULL;


--
-- Name: flows flows_owner_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flows
    ADD CONSTRAINT flows_owner_id_foreign FOREIGN KEY (owner_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: flows flows_published_version_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flows
    ADD CONSTRAINT flows_published_version_id_foreign FOREIGN KEY (published_version_id) REFERENCES public.flow_versions(id) ON DELETE SET NULL;


--
-- Name: flows flows_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flows
    ADD CONSTRAINT flows_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: flows flows_workspace_folder_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flows
    ADD CONSTRAINT flows_workspace_folder_id_foreign FOREIGN KEY (workspace_folder_id) REFERENCES public.folders(id) ON DELETE SET NULL;


--
-- Name: flows flows_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flows
    ADD CONSTRAINT flows_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: flows flows_workspace_proxy_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.flows
    ADD CONSTRAINT flows_workspace_proxy_id_foreign FOREIGN KEY (workspace_proxy_id) REFERENCES public.workspace_proxies(id) ON DELETE RESTRICT;


--
-- Name: folders folders_owner_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.folders
    ADD CONSTRAINT folders_owner_id_foreign FOREIGN KEY (owner_id) REFERENCES public.users(id) ON DELETE SET NULL;


--
-- Name: folders folders_parent_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.folders
    ADD CONSTRAINT folders_parent_id_foreign FOREIGN KEY (parent_id) REFERENCES public.folders(id) ON DELETE CASCADE;


--
-- Name: folders folders_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.folders
    ADD CONSTRAINT folders_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: folders folders_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.folders
    ADD CONSTRAINT folders_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: integration_repositories integration_repositories_integration_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.integration_repositories
    ADD CONSTRAINT integration_repositories_integration_id_foreign FOREIGN KEY (integration_id) REFERENCES public.integrations(id) ON DELETE CASCADE;


--
-- Name: integrations integrations_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.integrations
    ADD CONSTRAINT integrations_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: integrations integrations_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.integrations
    ADD CONSTRAINT integrations_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: integrations integrations_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.integrations
    ADD CONSTRAINT integrations_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: mailbox_domains mailbox_domains_integration_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_domains
    ADD CONSTRAINT mailbox_domains_integration_id_foreign FOREIGN KEY (integration_id) REFERENCES public.integrations(id) ON DELETE CASCADE;


--
-- Name: mailbox_domains mailbox_domains_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_domains
    ADD CONSTRAINT mailbox_domains_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: mailbox_emails mailbox_emails_mailbox_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_emails
    ADD CONSTRAINT mailbox_emails_mailbox_id_foreign FOREIGN KEY (mailbox_id) REFERENCES public.mailboxes(id) ON DELETE CASCADE;


--
-- Name: mailbox_run_messages mailbox_run_messages_flow_run_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_run_messages
    ADD CONSTRAINT mailbox_run_messages_flow_run_id_foreign FOREIGN KEY (flow_run_id) REFERENCES public.flow_runs(id) ON DELETE CASCADE;


--
-- Name: mailbox_run_messages mailbox_run_messages_mailbox_email_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_run_messages
    ADD CONSTRAINT mailbox_run_messages_mailbox_email_id_foreign FOREIGN KEY (mailbox_email_id) REFERENCES public.mailbox_emails(id) ON DELETE SET NULL;


--
-- Name: mailbox_run_messages mailbox_run_messages_mailbox_watcher_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_run_messages
    ADD CONSTRAINT mailbox_run_messages_mailbox_watcher_id_foreign FOREIGN KEY (mailbox_watcher_id) REFERENCES public.mailbox_watchers(id) ON DELETE SET NULL;


--
-- Name: mailbox_run_watchers mailbox_run_watchers_flow_run_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_run_watchers
    ADD CONSTRAINT mailbox_run_watchers_flow_run_id_foreign FOREIGN KEY (flow_run_id) REFERENCES public.flow_runs(id) ON DELETE CASCADE;


--
-- Name: mailbox_run_watchers mailbox_run_watchers_mailbox_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_run_watchers
    ADD CONSTRAINT mailbox_run_watchers_mailbox_id_foreign FOREIGN KEY (mailbox_id) REFERENCES public.mailboxes(id) ON DELETE SET NULL;


--
-- Name: mailbox_run_watchers mailbox_run_watchers_mailbox_watcher_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_run_watchers
    ADD CONSTRAINT mailbox_run_watchers_mailbox_watcher_id_foreign FOREIGN KEY (mailbox_watcher_id) REFERENCES public.mailbox_watchers(id) ON DELETE SET NULL;


--
-- Name: mailbox_watcher_rules mailbox_watcher_rules_mailbox_watcher_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_watcher_rules
    ADD CONSTRAINT mailbox_watcher_rules_mailbox_watcher_id_foreign FOREIGN KEY (mailbox_watcher_id) REFERENCES public.mailbox_watchers(id) ON DELETE CASCADE;


--
-- Name: mailbox_watchers mailbox_watchers_flow_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_watchers
    ADD CONSTRAINT mailbox_watchers_flow_id_foreign FOREIGN KEY (flow_id) REFERENCES public.flows(id) ON DELETE CASCADE;


--
-- Name: mailbox_watchers mailbox_watchers_mailbox_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_watchers
    ADD CONSTRAINT mailbox_watchers_mailbox_id_foreign FOREIGN KEY (mailbox_id) REFERENCES public.mailboxes(id) ON DELETE CASCADE;


--
-- Name: mailbox_watchers mailbox_watchers_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_watchers
    ADD CONSTRAINT mailbox_watchers_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: mailbox_watchers mailbox_watchers_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailbox_watchers
    ADD CONSTRAINT mailbox_watchers_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE SET NULL;


--
-- Name: mailboxes mailboxes_domain_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailboxes
    ADD CONSTRAINT mailboxes_domain_id_foreign FOREIGN KEY (domain_id) REFERENCES public.mailbox_domains(id) ON DELETE CASCADE;


--
-- Name: mailboxes mailboxes_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailboxes
    ADD CONSTRAINT mailboxes_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: mailboxes mailboxes_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailboxes
    ADD CONSTRAINT mailboxes_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE SET NULL;


--
-- Name: mailboxes mailboxes_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mailboxes
    ADD CONSTRAINT mailboxes_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: mcp_access_tokens mcp_access_tokens_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_access_tokens
    ADD CONSTRAINT mcp_access_tokens_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: mcp_access_tokens mcp_access_tokens_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_access_tokens
    ADD CONSTRAINT mcp_access_tokens_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: mcp_broker_authorization_codes mcp_broker_authorization_codes_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_broker_authorization_codes
    ADD CONSTRAINT mcp_broker_authorization_codes_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: mcp_broker_authorization_codes mcp_broker_authorization_codes_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_broker_authorization_codes
    ADD CONSTRAINT mcp_broker_authorization_codes_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: mcp_credentials mcp_credentials_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_credentials
    ADD CONSTRAINT mcp_credentials_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: mcp_credentials mcp_credentials_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_credentials
    ADD CONSTRAINT mcp_credentials_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: mcp_credentials mcp_credentials_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_credentials
    ADD CONSTRAINT mcp_credentials_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: mcp_oauth_clients mcp_oauth_clients_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_clients
    ADD CONSTRAINT mcp_oauth_clients_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE SET NULL;


--
-- Name: mcp_oauth_clients mcp_oauth_clients_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_clients
    ADD CONSTRAINT mcp_oauth_clients_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: mcp_oauth_connections mcp_oauth_connections_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_connections
    ADD CONSTRAINT mcp_oauth_connections_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: mcp_oauth_connections mcp_oauth_connections_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_connections
    ADD CONSTRAINT mcp_oauth_connections_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: mcp_oauth_workspace_grants mcp_oauth_workspace_grants_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_workspace_grants
    ADD CONSTRAINT mcp_oauth_workspace_grants_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: mcp_oauth_workspace_grants mcp_oauth_workspace_grants_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.mcp_oauth_workspace_grants
    ADD CONSTRAINT mcp_oauth_workspace_grants_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: media_assets media_assets_folder_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.media_assets
    ADD CONSTRAINT media_assets_folder_id_foreign FOREIGN KEY (folder_id) REFERENCES public.media_folders(id) ON DELETE SET NULL;


--
-- Name: media_assets media_assets_stored_upload_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.media_assets
    ADD CONSTRAINT media_assets_stored_upload_id_foreign FOREIGN KEY (stored_upload_id) REFERENCES public.stored_uploads(id) ON DELETE RESTRICT;


--
-- Name: media_assets media_assets_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.media_assets
    ADD CONSTRAINT media_assets_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: media_assets media_assets_thumbnail_stored_upload_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.media_assets
    ADD CONSTRAINT media_assets_thumbnail_stored_upload_id_foreign FOREIGN KEY (thumbnail_stored_upload_id) REFERENCES public.stored_uploads(id) ON DELETE RESTRICT;


--
-- Name: media_assets media_assets_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.media_assets
    ADD CONSTRAINT media_assets_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: media_assets media_assets_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.media_assets
    ADD CONSTRAINT media_assets_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: media_folders media_folders_parent_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.media_folders
    ADD CONSTRAINT media_folders_parent_id_foreign FOREIGN KEY (parent_id) REFERENCES public.media_folders(id) ON DELETE CASCADE;


--
-- Name: media_folders media_folders_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.media_folders
    ADD CONSTRAINT media_folders_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: media_folders media_folders_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.media_folders
    ADD CONSTRAINT media_folders_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: media_folders media_folders_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.media_folders
    ADD CONSTRAINT media_folders_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: notification_channels notification_channels_messenger_integration_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.notification_channels
    ADD CONSTRAINT notification_channels_messenger_integration_id_foreign FOREIGN KEY (messenger_integration_id) REFERENCES public.integrations(id) ON DELETE SET NULL;


--
-- Name: notification_channels notification_channels_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.notification_channels
    ADD CONSTRAINT notification_channels_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: notification_channels notification_channels_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.notification_channels
    ADD CONSTRAINT notification_channels_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: notification_channels notification_channels_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.notification_channels
    ADD CONSTRAINT notification_channels_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: private_libraries private_libraries_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.private_libraries
    ADD CONSTRAINT private_libraries_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: private_libraries private_libraries_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.private_libraries
    ADD CONSTRAINT private_libraries_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE SET NULL;


--
-- Name: private_libraries private_libraries_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.private_libraries
    ADD CONSTRAINT private_libraries_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: snippet_versions snippet_versions_published_by_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.snippet_versions
    ADD CONSTRAINT snippet_versions_published_by_foreign FOREIGN KEY (published_by) REFERENCES public.users(id) ON DELETE SET NULL;


--
-- Name: snippet_versions snippet_versions_snippet_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.snippet_versions
    ADD CONSTRAINT snippet_versions_snippet_id_foreign FOREIGN KEY (snippet_id) REFERENCES public.snippets(id) ON DELETE CASCADE;


--
-- Name: snippets snippets_published_version_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.snippets
    ADD CONSTRAINT snippets_published_version_id_foreign FOREIGN KEY (published_version_id) REFERENCES public.snippet_versions(id) ON DELETE SET NULL;


--
-- Name: snippets snippets_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.snippets
    ADD CONSTRAINT snippets_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: snippets snippets_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.snippets
    ADD CONSTRAINT snippets_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE SET NULL;


--
-- Name: snippets snippets_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.snippets
    ADD CONSTRAINT snippets_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: sso_registration_requests sso_registration_requests_identity_provider_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.sso_registration_requests
    ADD CONSTRAINT sso_registration_requests_identity_provider_id_foreign FOREIGN KEY (identity_provider_id) REFERENCES public.identity_providers(id) ON DELETE CASCADE;


--
-- Name: sso_registration_requests sso_registration_requests_registration_request_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.sso_registration_requests
    ADD CONSTRAINT sso_registration_requests_registration_request_id_foreign FOREIGN KEY (registration_request_id) REFERENCES public.registration_requests(id) ON DELETE CASCADE;


--
-- Name: team_user team_user_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.team_user
    ADD CONSTRAINT team_user_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE CASCADE;


--
-- Name: team_user team_user_team_id_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.team_user
    ADD CONSTRAINT team_user_team_id_workspace_id_foreign FOREIGN KEY (team_id, workspace_id) REFERENCES public.workspace_teams(id, workspace_id) ON DELETE CASCADE;


--
-- Name: team_user team_user_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.team_user
    ADD CONSTRAINT team_user_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: team_user team_user_user_id_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.team_user
    ADD CONSTRAINT team_user_user_id_workspace_id_foreign FOREIGN KEY (user_id, workspace_id) REFERENCES public.user_workspace(user_id, workspace_id) ON DELETE CASCADE;


--
-- Name: telescope_entries_tags telescope_entries_tags_entry_uuid_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.telescope_entries_tags
    ADD CONSTRAINT telescope_entries_tags_entry_uuid_foreign FOREIGN KEY (entry_uuid) REFERENCES public.telescope_entries(uuid) ON DELETE CASCADE;


--
-- Name: user_external_identities user_external_identities_identity_provider_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_external_identities
    ADD CONSTRAINT user_external_identities_identity_provider_id_foreign FOREIGN KEY (identity_provider_id) REFERENCES public.identity_providers(id) ON DELETE CASCADE;


--
-- Name: user_external_identities user_external_identities_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_external_identities
    ADD CONSTRAINT user_external_identities_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: user_variables user_variables_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_variables
    ADD CONSTRAINT user_variables_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE SET NULL;


--
-- Name: user_variables user_variables_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_variables
    ADD CONSTRAINT user_variables_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: user_variables user_variables_vault_integration_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_variables
    ADD CONSTRAINT user_variables_vault_integration_id_foreign FOREIGN KEY (vault_integration_id) REFERENCES public.integrations(id) ON DELETE SET NULL;


--
-- Name: user_variables user_variables_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_variables
    ADD CONSTRAINT user_variables_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: user_workspace user_workspace_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_workspace
    ADD CONSTRAINT user_workspace_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: user_workspace user_workspace_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_workspace
    ADD CONSTRAINT user_workspace_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: users users_last_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.users
    ADD CONSTRAINT users_last_workspace_id_foreign FOREIGN KEY (last_workspace_id) REFERENCES public.workspaces(id) ON DELETE SET NULL;


--
-- Name: workspace_invitations workspace_invitations_invited_by_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_invitations
    ADD CONSTRAINT workspace_invitations_invited_by_foreign FOREIGN KEY (invited_by) REFERENCES public.users(id) ON DELETE CASCADE;


--
-- Name: workspace_invitations workspace_invitations_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_invitations
    ADD CONSTRAINT workspace_invitations_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE CASCADE;


--
-- Name: workspace_invitations workspace_invitations_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_invitations
    ADD CONSTRAINT workspace_invitations_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: workspace_mcp_settings workspace_mcp_settings_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_mcp_settings
    ADD CONSTRAINT workspace_mcp_settings_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: workspace_proxies workspace_proxies_team_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_proxies
    ADD CONSTRAINT workspace_proxies_team_id_foreign FOREIGN KEY (team_id) REFERENCES public.workspace_teams(id) ON DELETE RESTRICT;


--
-- Name: workspace_proxies workspace_proxies_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_proxies
    ADD CONSTRAINT workspace_proxies_user_id_foreign FOREIGN KEY (user_id) REFERENCES public.users(id) ON DELETE SET NULL;


--
-- Name: workspace_proxies workspace_proxies_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_proxies
    ADD CONSTRAINT workspace_proxies_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: workspace_teams workspace_teams_workspace_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspace_teams
    ADD CONSTRAINT workspace_teams_workspace_id_foreign FOREIGN KEY (workspace_id) REFERENCES public.workspaces(id) ON DELETE CASCADE;


--
-- Name: workspaces workspaces_owner_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.workspaces
    ADD CONSTRAINT workspaces_owner_id_foreign FOREIGN KEY (owner_id) REFERENCES public.users(id) ON DELETE RESTRICT;


--
-- PostgreSQL database dump complete
--

\unrestrict Y1zeE4vev11Hzddz7cXqBEcYJGV0BLpQXJ2GErAJy9b01iyTBr7nHOwUweNUfer

--
-- PostgreSQL database dump
--

\restrict vhabdNWdFaQyU9x1EKF4kung5dUXvyEnEG55KQfI74PJ5ppWiGEjyOJepljXEKp

-- Dumped from database version 17.10
-- Dumped by pg_dump version 17.10

SET statement_timeout = 0;
SET lock_timeout = 0;
SET idle_in_transaction_session_timeout = 0;
SET transaction_timeout = 0;
SET client_encoding = 'UTF8';
SET standard_conforming_strings = on;
SELECT pg_catalog.set_config('search_path', '', false);
SET check_function_bodies = false;
SET xmloption = content;
SET client_min_messages = warning;
SET row_security = off;

--
-- Data for Name: migrations; Type: TABLE DATA; Schema: public; Owner: -
--

COPY public.migrations (id, migration, batch) FROM stdin;
1	000001_create_users_table	1
2	000002_create_cache_table	1
3	000003_create_jobs_table	1
4	000004_create_workspaces_table	1
5	000005_create_folders_table	1
6	000006_create_flows_table	1
7	000007_create_webhooks_table	1
8	000008_create_flow_runs_table	1
9	000009_create_settings_table	1
10	000010_add_execution_settings_to_flows_table	1
11	000011_add_timezone_to_users_table	1
12	000012_add_manual_input_to_flows_table	1
13	000013_add_headers_to_webhooks_table	1
14	000014_create_api_keys_table	1
15	000015_add_icon_fields_to_workspaces_table	1
16	000016_add_has_recording_to_flow_runs_table	1
17	000017_add_runs_retention_settings	1
18	000018_add_viewport_settings	1
19	000019_add_webhook_info_to_flow_runs_table	1
20	000020_add_default_inputs_to_flows_table	1
21	000021_add_resolved_secrets_to_flow_runs_table	1
22	000022_create_user_variables_table	1
23	000023_create_flow_triggers_table	1
24	000024_create_flow_actions_table	1
25	000025_update_flow_runs_for_triggers	1
26	000026_add_allow_trigger_advertising_to_workspaces	1
27	000027_drop_webhooks_table	1
28	000028_create_flow_user_inputs_table	1
29	000029_add_json_to_user_variables_type	1
30	000030_create_notification_channels_table	1
31	000031_add_artifacts_settings_to_flows_table	1
32	000032_add_export_artifacts_to_flow_actions_table	1
33	000033_add_cancelled_status_to_flow_runs_table	1
34	000034_add_icon_fields_to_flows_table	1
35	000035_add_flow_view_mode_to_users_table	1
36	000036_create_workspace_invitations_table	1
37	000037_add_icon_fields_to_users_table	1
38	000038_add_legend_to_flow_runs_table	1
39	000039_add_export_artifacts_recording_to_flows_and_actions	1
40	000040_create_integrations_table	1
41	000041_create_integration_repositories_table	1
42	000042_create_flow_repository_links_table	1
43	000043_add_source_type_to_flows_table	1
44	000044_add_sync_trigger_to_flow_repository_links_table	1
45	000045_add_vault_fields_to_user_variables_table	1
46	000046_add_vault_field_type_to_user_variables_table	1
47	000047_add_vault_names_to_user_variables_table	1
48	000048_add_integration_id_to_notification_channels_table	1
49	000049_create_mailbox_domains_table	1
50	000050_create_mailboxes_table	1
51	000051_create_mailbox_emails_table	1
52	000052_create_mailbox_watchers_table	1
53	000053_create_mailbox_watcher_rules_table	1
54	000054_add_integration_id_to_flow_repository_links_table	1
55	000055_add_scope_and_user_to_mailboxes_table	1
56	000056_add_scope_to_integrations_table	1
57	000057_add_manager_role_to_workspace_user	1
58	000058_add_owner_id_to_workspaces_table	1
59	000059_add_is_shared_to_folders_table	1
60	000060_add_two_factor_columns	1
61	000061_add_require_two_factor_to_workspaces	1
62	000062_add_owner_id_to_folders_table	1
63	000063_add_workspace_folder_id_to_flows_table	1
64	000064_add_can_create_workspace_to_users	1
65	000065_create_workspace_teams_table	1
66	000066_add_team_scope_to_resources	1
67	000067_add_team_visibility_to_flows	1
68	000068_add_team_id_to_integrations	1
69	000069_add_key_preview_to_api_keys_table	1
70	000070_add_scope_to_triggers_actions_watchers	1
71	000071_add_group_to_mailbox_watchers_table	1
72	000072_add_group_to_mailboxes_triggers_actions	1
73	000073_add_api_trigger_type_to_flow_runs_table	1
74	000074_add_include_input_in_output_to_flows_table	1
75	000075_add_include_context_in_output_to_flows_table	1
76	000076_add_meta_to_flow_runs_table	1
77	000077_add_readme_to_flows_table	1
78	000078_add_running_at_to_flow_runs_table	1
79	000079_add_cover_color_to_flows_table	1
80	000080_add_timeout_to_mailbox_watchers_table	1
81	000081_add_extract_mode_to_mailbox_watchers_table	1
82	000082_rename_extract_regex_to_extract_expression_in_mailbox_watchers	1
83	000083_create_snippets_table	1
84	000084_add_shared_scope_to_snippets	1
85	000085_add_args_to_snippets_table	1
86	000086_make_args_nullable_in_snippets_table	1
87	000087_add_group_to_snippets_table	1
88	000088_add_always_success_response_to_flows_table	1
89	000089_add_default_flow_code_to_workspaces_table	1
90	000090_add_action_logs_to_flow_runs_table	1
91	000091_add_disable_web_security_to_flows_table	1
92	000092_add_urgent_flow_settings	1
93	000093_add_operator_seconds_to_flows_table	1
94	000094_add_library_source_fields_to_flows_and_snippets	1
95	000095_remove_detached_from_library_sources	1
96	000096_add_flow_type_to_flows_table	1
97	000097_create_private_libraries_table	1
98	000098_add_stale_to_private_libraries	1
99	000099_add_nodal_graph_to_flows_table	1
100	000100_add_oauth_provider_ids_to_users_table	1
101	000101_create_oauth_auth_codes_table	1
102	000102_create_oauth_access_tokens_table	1
103	000103_create_oauth_refresh_tokens_table	1
104	000104_create_oauth_clients_table	1
105	000105_create_oauth_device_codes_table	1
106	000106_add_available_in_mcp_to_flows_table	1
107	000107_create_workspace_mcp_settings_table	1
108	000108_create_mcp_access_tokens_table	1
109	000109_add_enabled_tools_to_workspace_mcp_settings_table	1
110	000110_create_mcp_oauth_clients_table	1
111	000111_create_mcp_oauth_connections_table	1
112	000112_add_internal_meta_to_flow_runs_table	1
113	000113_add_last_workspace_id_to_users_table	1
114	000114_add_stale_to_feature_flagged_resources	1
115	000115_add_stale_to_variables_and_mailbox_resources	1
116	000116_add_flow_and_workspace_execution_state	1
117	000117_create_email_auth_challenges_table	1
118	000118_harden_workspace_identity_constraints	1
119	000119_create_mailbox_run_messages_table	1
120	000120_add_runtime_run_state_to_flow_runs_table	1
121	000121_create_sso_identity_tables	1
122	000122_add_registration_submission_to_workspace_invitations	1
123	000123_create_registration_requests_table	1
124	000124_create_sso_registration_requests_table	1
125	000125_add_origin_to_registration_requests	1
126	000126_add_type_and_nodal_graph_to_snippets_table	1
127	000127_backfill_sso_registration_request_origins	1
128	000128_add_default_flow_type_to_workspaces_table	1
129	000129_create_flow_run_artifacts_table	1
130	000130_add_unique_address_to_mailboxes_table	1
131	000131_add_onboarding_versions_to_users_table	1
132	000132_create_ai_models_table	1
133	000133_add_shared_scope_to_ai_models	1
134	000134_move_flow_debug_settings_to_workspaces	1
135	000135_create_flow_user_cookie_jars_table	1
136	000136_add_manual_run_scoring	1
137	000137_rename_is_active_to_is_published_on_flows_table	1
138	000138_migrate_to_indexed_queues	1
139	000139_add_webhook_id_to_integrations	1
140	000140_create_telescope_entries_table	1
141	000141_backfill_has_recording_on_flow_runs	1
142	000142_add_queue_index_to_flow_runs	1
143	000143_create_flow_versions	1
144	000144_add_expires_at_to_workspaces_table	1
145	000145_add_blueprint_input_definitions_to_flows_table	1
146	000146_add_team_id_to_workspace_invitations	1
147	000147_replace_runtime_references_with_ids	1
148	000148_add_keyboard_speed_settings	1
149	000149_add_runtime_validation_message_to_flow_runs	1
150	000150_add_workspace_proxy_routing	1
151	000151_create_data_tables	1
152	000152_add_group_to_data_tables	1
153	000153_create_snippet_versions	1
154	000154_increase_flow_content_timestamp_precision	1
155	000155_allow_dynamic_mcp_oauth_clients	1
156	000156_add_country_code_to_workspace_proxies	1
157	000157_add_managed_state_to_workspace_proxies	1
158	000158_add_proxy_filter_rules_to_flows	1
159	000159_allow_duplicate_data_table_names	1
160	000160_add_finally_enabled_to_flows	1
161	000161_add_storage_sizes_to_flow_runs	1
162	000162_create_mcp_broker_authorization_codes_table	1
163	000163_add_sniff_body_storage_size_to_flow_runs	1
164	000164_create_media_library_tables	1
165	000165_create_flow_run_sniff_bodies_table	1
166	000166_add_thumbnail_to_media_assets	1
167	000167_add_cookie_generation_to_flows	1
168	000168_create_storage_upload_reservations_table	1
169	000169_create_mcp_credentials_table	1
170	000170_mark_mcp_credential_variables	1
171	000171_recompile_nodal_flows_for_run_context	1
172	000172_add_user_agent_settings	1
173	000173_add_browser_language_settings	1
174	000174_add_proxy_override_to_flow_triggers	1
175	000175_add_instance_level_mcp_oauth	1
176	000176_backfill_workspace_mcp_settings	1
177	000177_add_flow_run_access_setting_to_workspaces	1
178	000178_add_click_markers_settings	1
\.


--
-- Name: migrations_id_seq; Type: SEQUENCE SET; Schema: public; Owner: -
--

SELECT pg_catalog.setval('public.migrations_id_seq', 178, true);


--
-- PostgreSQL database dump complete
--

\unrestrict vhabdNWdFaQyU9x1EKF4kung5dUXvyEnEG55KQfI74PJ5ppWiGEjyOJepljXEKp

