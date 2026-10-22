-- Phase2 Source28 -> 29. Only the synchronous transactional runner may execute this asset.
-- All authoritative conversion inputs were hash/ownership validated and staged before this DDL.

DROP TABLE cost_component;

DROP TABLE cost_component_schedule_ref;

DROP TABLE cost_fact;

DROP TABLE cost_issue;

DROP TABLE cost_line;

DROP TABLE cost_usd_component;

DROP TABLE cost_usd_fact;

DROP TABLE credit_account;

DROP TABLE credit_adjustment_receipt;

DROP TABLE credit_balance_projection;

DROP TABLE credit_replenishment_cycle;

DROP TABLE credit_replenishment_plan;

DROP TABLE credit_replenishment_plan_version;

DROP TABLE credit_settlement;

DROP TABLE credit_settlement_component;

DROP TABLE credit_transaction;

DROP TABLE fx_rate_fact;

DROP TABLE fx_rate_observation;

DROP TABLE fx_rate_source_state;

DROP TABLE rate_card;

DROP TABLE rate_card_version;

DROP TABLE request_artifact;

DROP TABLE request_channel_api_snapshot;

DROP TABLE request_diagnostic;

DROP TABLE request_execution_component;

DROP TABLE request_image_result;

DROP TABLE request_image_spec;

DROP TABLE request_record;

DROP TABLE request_record_detail;

DROP TABLE request_usage_fact;

DROP TABLE request_usage_quantity;

DROP TABLE system_setting;

CREATE TABLE credit_account (
    user_id INTEGER NOT NULL,
    currency_code TEXT NOT NULL,
    available_amount_picos INTEGER NOT NULL,
    consumed_amount_picos INTEGER NOT NULL,
    unknown_exposure_count INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK (typeof(user_id)='integer' AND user_id>0),
    CHECK (typeof(available_amount_picos)='integer'),
    CHECK (typeof(consumed_amount_picos)='integer' AND consumed_amount_picos>=0),
    CHECK (typeof(unknown_exposure_count)='integer' AND unknown_exposure_count>=0),
    CHECK (typeof(revision)='integer' AND revision>=0),
    CHECK (typeof(updated_at)='integer' AND updated_at>=0),
    PRIMARY KEY (user_id),
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT,
    CHECK (currency_code IN ('USD','CNY'))
);

CREATE TABLE credit_adjustment_receipt (
    operation_id TEXT NOT NULL,
    user_id INTEGER NOT NULL,
    operation TEXT NOT NULL,
    requested_amount_picos INTEGER NOT NULL,
    resulting_available_amount_picos INTEGER NOT NULL,
    balance_revision INTEGER NOT NULL,
    reason TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    CHECK (typeof(user_id)='integer' AND user_id>0),
    CHECK (typeof(requested_amount_picos)='integer' AND requested_amount_picos>=0),
    CHECK (typeof(resulting_available_amount_picos)='integer'),
    CHECK (typeof(balance_revision)='integer' AND balance_revision>=0),
    CHECK (typeof(created_at)='integer' AND created_at>=0),
    PRIMARY KEY (operation_id),
    FOREIGN KEY (user_id) REFERENCES credit_account(user_id) ON DELETE RESTRICT,
    CHECK (operation IN ('ADD','DEDUCT','SET_TO')),
    CHECK (length(operation_id)=36 AND operation_id=lower(operation_id) AND substr(operation_id,9,1)='-' AND substr(operation_id,14,1)='-' AND substr(operation_id,19,1)='-' AND substr(operation_id,24,1)='-' AND length(replace(operation_id,'-',''))=32 AND replace(operation_id,'-','') NOT GLOB '*[^0-9a-f]*'),
    CHECK ((operation IN ('ADD','DEDUCT') AND requested_amount_picos>0) OR (operation='SET_TO' AND requested_amount_picos>=0)),
    CHECK (length(reason) BETWEEN 1 AND 500 AND reason=trim(reason) AND instr(reason,char(0))=0)
);

CREATE TABLE credit_replenishment_cycle (
    id INTEGER NOT NULL,
    user_id INTEGER NOT NULL,
    plan_version_id INTEGER NOT NULL,
    local_cycle_key TEXT NOT NULL,
    balance_before_picos INTEGER NOT NULL,
    execution_reason TEXT NOT NULL,
    executed_at INTEGER NOT NULL,
    CHECK (typeof(id)='integer' AND id>0),
    CHECK (typeof(user_id)='integer' AND user_id>0),
    CHECK (typeof(plan_version_id)='integer' AND plan_version_id>0),
    CHECK (typeof(balance_before_picos)='integer'),
    CHECK (typeof(executed_at)='integer' AND executed_at>=0),
    PRIMARY KEY (id),
    FOREIGN KEY (user_id) REFERENCES credit_replenishment_plan(user_id) ON DELETE RESTRICT,
    FOREIGN KEY (user_id,plan_version_id) REFERENCES credit_replenishment_plan_version(user_id,id) ON DELETE RESTRICT,
    CHECK (execution_reason IN ('SCHEDULED','PLAN_ENABLED','USER_ENABLED')),
    CHECK (local_cycle_key IS NULL OR ((local_cycle_key GLOB 'DAILY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' OR local_cycle_key GLOB 'WEEKLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' OR local_cycle_key GLOB 'MONTHLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]')))
);

CREATE TABLE credit_replenishment_plan (
    user_id INTEGER NOT NULL,
    current_version_id INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    enabled BOOLEAN NOT NULL,
    last_processed_cycle_key TEXT,
    next_scheduled_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK (typeof(user_id)='integer' AND user_id>0),
    CHECK (typeof(current_version_id)='integer' AND current_version_id>0),
    CHECK (typeof(revision)='integer' AND revision>=0),
    CHECK (typeof(enabled)='integer' AND enabled IN (0,1)),
    CHECK (next_scheduled_at IS NULL OR (typeof(next_scheduled_at)='integer' AND next_scheduled_at>=0)),
    CHECK (typeof(created_at)='integer' AND created_at>=0),
    CHECK (typeof(updated_at)='integer' AND updated_at>=0),
    PRIMARY KEY (user_id),
    FOREIGN KEY (user_id) REFERENCES credit_account(user_id) ON DELETE RESTRICT,
    FOREIGN KEY (user_id,current_version_id) REFERENCES credit_replenishment_plan_version(user_id,id) ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED,
    CHECK (enabled OR next_scheduled_at IS NULL),
    CHECK (updated_at>=created_at),
    CHECK (last_processed_cycle_key IS NULL OR ((last_processed_cycle_key GLOB 'DAILY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' OR last_processed_cycle_key GLOB 'WEEKLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' OR last_processed_cycle_key GLOB 'MONTHLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]')))
);

CREATE TABLE credit_replenishment_plan_version (
    id INTEGER NOT NULL,
    user_id INTEGER NOT NULL,
    mode TEXT NOT NULL,
    amount_picos INTEGER NOT NULL,
    cap_amount_picos INTEGER,
    interval_kind TEXT NOT NULL,
    timezone TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    CHECK (typeof(id)='integer' AND id>0),
    CHECK (typeof(user_id)='integer' AND user_id>0),
    CHECK (typeof(amount_picos)='integer' AND amount_picos>0),
    CHECK (cap_amount_picos IS NULL OR (typeof(cap_amount_picos)='integer' AND cap_amount_picos>=0)),
    CHECK (typeof(created_at)='integer' AND created_at>=0),
    PRIMARY KEY (id),
    FOREIGN KEY (user_id) REFERENCES credit_replenishment_plan(user_id) ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED,
    CHECK (mode IN ('FIXED_GRANT','TOP_UP_TO')),
    CHECK (interval_kind IN ('DAILY','WEEKLY','MONTHLY')),
    CHECK ((mode='FIXED_GRANT' AND (cap_amount_picos IS NULL OR cap_amount_picos>0)) OR (mode='TOP_UP_TO' AND cap_amount_picos IS NULL)),
    CHECK (length(timezone) BETWEEN 1 AND 128)
);

CREATE TABLE credit_transaction (
    id INTEGER NOT NULL,
    user_id INTEGER NOT NULL,
    kind TEXT NOT NULL,
    amount_picos INTEGER NOT NULL,
    adjustment_operation_id TEXT,
    request_record_id INTEGER,
    replenishment_cycle_id INTEGER,
    created_at INTEGER NOT NULL,
    CHECK (typeof(id)='integer' AND id>0),
    CHECK (typeof(user_id)='integer' AND user_id>0),
    CHECK (typeof(amount_picos)='integer'),
    CHECK (request_record_id IS NULL OR (typeof(request_record_id)='integer' AND request_record_id>0)),
    CHECK (replenishment_cycle_id IS NULL OR (typeof(replenishment_cycle_id)='integer' AND replenishment_cycle_id>=0)),
    CHECK (typeof(created_at)='integer' AND created_at>=0),
    PRIMARY KEY (id),
    FOREIGN KEY (user_id) REFERENCES credit_account(user_id) ON DELETE RESTRICT,
    FOREIGN KEY (adjustment_operation_id) REFERENCES credit_adjustment_receipt(operation_id) ON DELETE RESTRICT,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE RESTRICT,
    FOREIGN KEY (replenishment_cycle_id) REFERENCES credit_replenishment_cycle(id) ON DELETE RESTRICT,
    CHECK (kind IN ('OPENING_GRANT','PERIODIC_GRANT','MANUAL_ADD','MANUAL_DEDUCT','MANUAL_SET','COST_DEBIT')),
    CHECK ((kind='OPENING_GRANT' AND amount_picos>0 AND adjustment_operation_id IS NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='PERIODIC_GRANT' AND amount_picos>0 AND adjustment_operation_id IS NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NOT NULL) OR (kind='MANUAL_ADD' AND amount_picos>0 AND adjustment_operation_id IS NOT NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='MANUAL_DEDUCT' AND amount_picos<0 AND adjustment_operation_id IS NOT NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='MANUAL_SET' AND amount_picos<>0 AND adjustment_operation_id IS NOT NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='COST_DEBIT' AND amount_picos<0 AND adjustment_operation_id IS NULL AND request_record_id IS NOT NULL AND replenishment_cycle_id IS NULL))
);

CREATE TABLE fx_rate_fact (
    id INTEGER NOT NULL,
    base_currency TEXT NOT NULL,
    quote_currency TEXT NOT NULL,
    rate_numerator INTEGER NOT NULL,
    rate_denominator INTEGER NOT NULL,
    source TEXT NOT NULL,
    provider_date TEXT,
    manual_reason TEXT,
    effective_at INTEGER NOT NULL,
    CHECK (typeof(id)='integer' AND id>0),
    CHECK (typeof(rate_numerator)='integer' AND rate_numerator>0),
    CHECK (typeof(rate_denominator)='integer' AND rate_denominator>0),
    CHECK (typeof(effective_at)='integer' AND effective_at>=0),
    PRIMARY KEY (id),
    CHECK (base_currency='USD' AND quote_currency='CNY'),
    CHECK ((source='ECB' AND provider_date IS NOT NULL AND manual_reason IS NULL) OR (source='MANUAL' AND provider_date IS NULL)),
    CHECK (provider_date IS NULL OR (length(provider_date)=10 AND provider_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' AND COALESCE(date(provider_date)=provider_date,0))),
    CHECK (manual_reason IS NULL OR (length(manual_reason) BETWEEN 1 AND 500 AND manual_reason=trim(manual_reason) AND instr(manual_reason,char(0))=0))
);

CREATE TABLE request_artifact (
    request_record_id INTEGER NOT NULL,
    artifact_kind TEXT NOT NULL,
    storage_backend TEXT,
    object_state TEXT NOT NULL,
    object_state_updated_at INTEGER NOT NULL,
    captured_at INTEGER NOT NULL,
    partial_reason TEXT,
    failure_code TEXT,
    content_type TEXT NOT NULL,
    content_encoding TEXT NOT NULL,
    original_size_bytes INTEGER,
    stored_size_bytes INTEGER,
    content_sha256 TEXT,
    object_sha256 TEXT,
    CHECK (typeof(request_record_id)='integer' AND request_record_id>0),
    CHECK (typeof(object_state_updated_at)='integer' AND object_state_updated_at>=0),
    CHECK (typeof(captured_at)='integer' AND captured_at>=0),
    CHECK (original_size_bytes IS NULL OR (typeof(original_size_bytes)='integer' AND original_size_bytes>=0)),
    CHECK (stored_size_bytes IS NULL OR (typeof(stored_size_bytes)='integer' AND stored_size_bytes>=0)),
    PRIMARY KEY (request_record_id,artifact_kind),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    CHECK (artifact_kind IN ('DOWNSTREAM_REQUEST','UPSTREAM_REQUEST','UPSTREAM_RESPONSE','DOWNSTREAM_RESPONSE')),
    CHECK (storage_backend IN ('LOCAL','S3')),
    CHECK (object_state IN ('PRESENT','NOT_CREATED','MISSING','CORRUPT')),
    CHECK (content_type IN ('JSON','TEXT','BINARY','UNKNOWN')),
    CHECK (content_encoding IN ('IDENTITY','GZIP','OTHER')),
    CHECK (partial_reason IN ('EXECUTION_INTERRUPTED','CLIENT_CANCELLED','TIMEOUT','BODY_LIMIT_EXCEEDED','CAPTURE_CAPACITY_EXHAUSTED','CAPTURE_STORAGE_INTERRUPTED','SHUTDOWN_INTERRUPTED')),
    CHECK (failure_code IN ('BODY_READ_FAILED','BODY_DECODE_FAILED','BODY_LIMIT_EXCEEDED','BODY_BUILD_FAILED','ITEM_CAPACITY_EXHAUSTED','BYTE_CAPACITY_EXHAUSTED','DISK_RESERVE_EXHAUSTED','WRITER_UNAVAILABLE','COMPRESSION_FAILED','OBJECT_WRITE_FAILED','OBJECT_FINALIZE_FAILED','OBJECT_CONFLICT','COMPLETION_TIMEOUT','SHUTDOWN_INTERRUPTED')),
    CHECK (content_sha256 IS NULL OR (length(content_sha256)=64 AND content_sha256 NOT GLOB '*[^0-9a-f]*')),
    CHECK (object_sha256 IS NULL OR (length(object_sha256)=64 AND object_sha256 NOT GLOB '*[^0-9a-f]*')),
    CHECK (object_state_updated_at>=captured_at),
    CHECK ((failure_code IS NOT NULL AND partial_reason IS NULL AND object_state='NOT_CREATED' AND storage_backend IS NULL AND stored_size_bytes IS NULL AND content_sha256 IS NULL AND object_sha256 IS NULL) OR (failure_code IS NULL AND object_state IN ('PRESENT','MISSING','CORRUPT') AND storage_backend IS NOT NULL AND original_size_bytes IS NOT NULL AND stored_size_bytes IS NOT NULL AND content_sha256 IS NOT NULL AND object_sha256 IS NOT NULL))
);

CREATE TABLE request_record (
    record_id INTEGER NOT NULL,
    request_id TEXT NOT NULL,
    client_request_id TEXT,
    user_id INTEGER NOT NULL,
    api_key_id INTEGER NOT NULL,
    api_key_credential_id INTEGER NOT NULL,
    logical_model_id INTEGER,
    logical_model_version_id INTEGER,
    model_id INTEGER,
    model_version_id INTEGER,
    provider_id INTEGER,
    provider_version_id INTEGER,
    provider_credential_id INTEGER,
    api_id TEXT,
    requested_model_name TEXT,
    resolved_patch_suffix TEXT,
    upstream_reported_model TEXT,
    operation TEXT NOT NULL,
    downstream_protocol TEXT NOT NULL,
    status TEXT NOT NULL,
    visibility TEXT NOT NULL,
    error_code TEXT,
    upstream_outcome TEXT NOT NULL,
    actual_response_mode TEXT NOT NULL,
    upstream_http_status INTEGER,
    received_at INTEGER NOT NULL,
    persisted_at INTEGER NOT NULL,
    total_duration_ms INTEGER NOT NULL,
    CHECK (typeof(record_id)='integer' AND record_id>0),
    CHECK (typeof(user_id)='integer' AND user_id>0),
    CHECK (typeof(api_key_id)='integer' AND api_key_id>0),
    CHECK (typeof(api_key_credential_id)='integer' AND api_key_credential_id>0),
    CHECK (logical_model_id IS NULL OR (typeof(logical_model_id)='integer' AND logical_model_id>0)),
    CHECK (logical_model_version_id IS NULL OR (typeof(logical_model_version_id)='integer' AND logical_model_version_id>0)),
    CHECK (model_id IS NULL OR (typeof(model_id)='integer' AND model_id>0)),
    CHECK (model_version_id IS NULL OR (typeof(model_version_id)='integer' AND model_version_id>0)),
    CHECK (provider_id IS NULL OR (typeof(provider_id)='integer' AND provider_id>0)),
    CHECK (provider_version_id IS NULL OR (typeof(provider_version_id)='integer' AND provider_version_id>0)),
    CHECK (provider_credential_id IS NULL OR (typeof(provider_credential_id)='integer' AND provider_credential_id>0)),
    CHECK (upstream_http_status IS NULL OR (typeof(upstream_http_status)='integer' AND upstream_http_status>=0)),
    CHECK (typeof(received_at)='integer' AND received_at>=0),
    CHECK (typeof(persisted_at)='integer' AND persisted_at>=0),
    CHECK (typeof(total_duration_ms)='integer' AND total_duration_ms>=0),
    PRIMARY KEY (record_id),
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT,
    FOREIGN KEY (api_key_id,user_id) REFERENCES api_key(id,user_id) ON DELETE RESTRICT,
    FOREIGN KEY (api_key_id,api_key_credential_id) REFERENCES api_key_credential(api_key_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (logical_model_id,logical_model_version_id) REFERENCES logical_model_version(logical_model_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (model_id,model_version_id) REFERENCES model_version(model_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (model_version_id,provider_id) REFERENCES model_version(id,provider_id) ON DELETE RESTRICT,
    FOREIGN KEY (provider_id,provider_version_id) REFERENCES provider_version(provider_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (provider_id,provider_credential_id) REFERENCES provider_credential(provider_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (record_id) REFERENCES request_record_data(request_record_id) ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED,
    CHECK (operation IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS')),
    CHECK (downstream_protocol IN ('OPENAI','RESPONSES','ANTHROPIC','GEMINI')),
    CHECK (status IN ('SUCCESS','ERROR','CANCELLED')),
    CHECK (visibility IN ('not_visible','headers_committed','body_started','unknown')),
    CHECK (upstream_outcome IN ('NOT_DISPATCHED','SUCCEEDED','FAILED','INDETERMINATE')),
    CHECK (actual_response_mode IN ('NOT_FORMED','NON_STREAMING','STREAMING')),
    CHECK (length(request_id)=36 AND request_id=lower(request_id) AND substr(request_id,9,1)='-' AND substr(request_id,14,1)='-' AND substr(request_id,19,1)='-' AND substr(request_id,24,1)='-' AND length(replace(request_id,'-',''))=32 AND replace(request_id,'-','') NOT GLOB '*[^0-9a-f]*'),
    CHECK ((logical_model_id IS NULL)=(logical_model_version_id IS NULL)),
    CHECK ((model_id IS NULL)=(model_version_id IS NULL)),
    CHECK ((provider_id IS NULL)=(provider_version_id IS NULL)),
    CHECK ((model_id IS NULL AND provider_credential_id IS NULL AND api_id IS NULL) OR provider_id IS NOT NULL),
    CHECK (upstream_http_status IS NULL OR upstream_http_status BETWEEN 100 AND 599),
    CHECK (api_id IS NULL OR length(api_id) BETWEEN 1 AND 64)
);

CREATE TABLE request_record_data (
    request_record_id INTEGER NOT NULL,
    record_format_version INTEGER NOT NULL,
    upstream_request_sent_after_ms INTEGER,
    first_response_body_after_ms INTEGER,
    first_token_after_ms INTEGER,
    usage_status TEXT,
    known_token_lower_bound INTEGER,
    known_input_tokens INTEGER,
    known_cache_read_input_tokens INTEGER,
    known_output_tokens INTEGER,
    known_input_images INTEGER,
    known_output_images INTEGER,
    primary_output_tokens INTEGER,
    pricing_currency_code TEXT,
    wallet_currency_code TEXT,
    pricing_amount_picos INTEGER,
    cost_amount_picos INTEGER,
    wallet_amount_picos INTEGER NOT NULL,
    pricing_usd_amount_picos INTEGER,
    cost_usd_amount_picos INTEGER,
    wallet_usd_amount_picos INTEGER,
    pricing_status TEXT NOT NULL,
    cost_status TEXT NOT NULL,
    wallet_settlement_status TEXT NOT NULL,
    has_pricing_adjustment BOOLEAN NOT NULL,
    primary_pricing_issue_flags INTEGER NOT NULL,
    detail_json TEXT NOT NULL,
    billing_json TEXT NOT NULL,
    CHECK (typeof(request_record_id)='integer' AND request_record_id>0),
    CHECK (typeof(record_format_version)='integer' AND record_format_version>=0),
    CHECK (upstream_request_sent_after_ms IS NULL OR (typeof(upstream_request_sent_after_ms)='integer' AND upstream_request_sent_after_ms>=0)),
    CHECK (first_response_body_after_ms IS NULL OR (typeof(first_response_body_after_ms)='integer' AND first_response_body_after_ms>=0)),
    CHECK (first_token_after_ms IS NULL OR (typeof(first_token_after_ms)='integer' AND first_token_after_ms>=0)),
    CHECK (known_token_lower_bound IS NULL OR (typeof(known_token_lower_bound)='integer' AND known_token_lower_bound>=0)),
    CHECK (known_input_tokens IS NULL OR (typeof(known_input_tokens)='integer' AND known_input_tokens>=0)),
    CHECK (known_cache_read_input_tokens IS NULL OR (typeof(known_cache_read_input_tokens)='integer' AND known_cache_read_input_tokens>=0)),
    CHECK (known_output_tokens IS NULL OR (typeof(known_output_tokens)='integer' AND known_output_tokens>=0)),
    CHECK (known_input_images IS NULL OR (typeof(known_input_images)='integer' AND known_input_images>=0)),
    CHECK (known_output_images IS NULL OR (typeof(known_output_images)='integer' AND known_output_images>=0)),
    CHECK (primary_output_tokens IS NULL OR (typeof(primary_output_tokens)='integer' AND primary_output_tokens>=0)),
    CHECK (pricing_amount_picos IS NULL OR (typeof(pricing_amount_picos)='integer' AND pricing_amount_picos>=0)),
    CHECK (cost_amount_picos IS NULL OR (typeof(cost_amount_picos)='integer' AND cost_amount_picos>=0)),
    CHECK (typeof(wallet_amount_picos)='integer' AND wallet_amount_picos>=0),
    CHECK (pricing_usd_amount_picos IS NULL OR (typeof(pricing_usd_amount_picos)='integer' AND pricing_usd_amount_picos>=0)),
    CHECK (cost_usd_amount_picos IS NULL OR (typeof(cost_usd_amount_picos)='integer' AND cost_usd_amount_picos>=0)),
    CHECK (wallet_usd_amount_picos IS NULL OR (typeof(wallet_usd_amount_picos)='integer' AND wallet_usd_amount_picos>=0)),
    CHECK (typeof(has_pricing_adjustment)='integer' AND has_pricing_adjustment IN (0,1)),
    CHECK (typeof(primary_pricing_issue_flags)='integer' AND primary_pricing_issue_flags>=0),
    PRIMARY KEY (request_record_id),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    CHECK (usage_status IN ('FINAL_COMPLETE','FINAL_PARTIAL','NON_FINAL')),
    CHECK (pricing_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    CHECK (cost_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    CHECK (wallet_settlement_status IN ('NOT_REQUIRED','SETTLED','PARTIALLY_SETTLED','UNSETTLED')),
    CHECK (record_format_version=22),
    CHECK (primary_pricing_issue_flags BETWEEN 0 AND 3),
    CHECK (pricing_currency_code IN ('USD','CNY')),
    CHECK (wallet_currency_code IN ('USD','CNY')),
    CHECK (length(CAST(detail_json AS BLOB)) BETWEEN 2 AND 33554432 AND CASE WHEN json_valid(detail_json) THEN json_type(detail_json)='object' ELSE 0 END),
    CHECK (length(CAST(billing_json AS BLOB)) BETWEEN 2 AND 33554432 AND CASE WHEN json_valid(billing_json) THEN json_type(billing_json)='object' ELSE 0 END),
    CHECK ((pricing_status IN ('RATED','PARTIALLY_RATED') AND pricing_amount_picos IS NOT NULL) OR (pricing_status='NOT_BILLABLE' AND pricing_amount_picos IS NOT NULL AND pricing_amount_picos=0) OR (pricing_status IN ('UNRATED','RATING_FAILED') AND pricing_amount_picos IS NULL)),
    CHECK ((cost_status IN ('RATED','PARTIALLY_RATED') AND cost_amount_picos IS NOT NULL) OR (cost_status='NOT_BILLABLE' AND cost_amount_picos IS NOT NULL AND cost_amount_picos=0) OR (cost_status IN ('UNRATED','RATING_FAILED') AND cost_amount_picos IS NULL))
);

CREATE TABLE request_record_tool (
    request_record_id INTEGER NOT NULL,
    tool_model_version_id INTEGER NOT NULL,
    tool_pricing_usd_amount_picos INTEGER,
    tool_cost_usd_amount_picos INTEGER,
    tool_wallet_usd_amount_picos INTEGER,
    primary_pricing_status TEXT NOT NULL,
    tool_pricing_status TEXT NOT NULL,
    primary_cost_status TEXT NOT NULL,
    tool_cost_status TEXT NOT NULL,
    primary_wallet_settlement_status TEXT NOT NULL,
    tool_wallet_settlement_status TEXT NOT NULL,
    tool_pricing_issue_flags INTEGER NOT NULL,
    CHECK (typeof(request_record_id)='integer' AND request_record_id>0),
    CHECK (typeof(tool_model_version_id)='integer' AND tool_model_version_id>0),
    CHECK (tool_pricing_usd_amount_picos IS NULL OR (typeof(tool_pricing_usd_amount_picos)='integer' AND tool_pricing_usd_amount_picos>=0)),
    CHECK (tool_cost_usd_amount_picos IS NULL OR (typeof(tool_cost_usd_amount_picos)='integer' AND tool_cost_usd_amount_picos>=0)),
    CHECK (tool_wallet_usd_amount_picos IS NULL OR (typeof(tool_wallet_usd_amount_picos)='integer' AND tool_wallet_usd_amount_picos>=0)),
    CHECK (typeof(tool_pricing_issue_flags)='integer' AND tool_pricing_issue_flags>=0),
    PRIMARY KEY (request_record_id),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    FOREIGN KEY (tool_model_version_id) REFERENCES model_version(id) ON DELETE RESTRICT,
    CHECK (primary_pricing_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    CHECK (tool_pricing_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    CHECK (primary_cost_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    CHECK (tool_cost_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    CHECK (primary_wallet_settlement_status IN ('NOT_REQUIRED','SETTLED','PARTIALLY_SETTLED','UNSETTLED')),
    CHECK (tool_wallet_settlement_status IN ('NOT_REQUIRED','SETTLED','PARTIALLY_SETTLED','UNSETTLED')),
    CHECK (tool_pricing_issue_flags BETWEEN 0 AND 3)
);

CREATE TABLE "rate_card" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    name_key TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    description TEXT,
    billing_scene TEXT NOT NULL CHECK (billing_scene IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','HOSTED_IMAGE_TOOL')),
    currency_code TEXT NOT NULL CHECK (currency_code IN ('USD','CNY')),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    archived_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
,
 CHECK (id IS NULL OR typeof(id)='integer'),
 CHECK (revision IS NULL OR typeof(revision)='integer'),
 CHECK (archived_at IS NULL OR typeof(archived_at)='integer'),
 CHECK (created_at IS NULL OR typeof(created_at)='integer'),
 CHECK (updated_at IS NULL OR typeof(updated_at)='integer')
);

CREATE TABLE "rate_card_version" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    rate_card_id INTEGER NOT NULL,
    effective_from INTEGER NOT NULL CHECK (effective_from >= 0),
    pricing_schema_version INTEGER NOT NULL CHECK (pricing_schema_version = 5),
    pricing_payload TEXT NOT NULL CHECK (length(CAST(pricing_payload AS BLOB)) <= 3145728 AND json_valid(pricing_payload) AND json_type(pricing_payload)='object'),
    schedule_id INTEGER REFERENCES pricing_schedule(id) ON DELETE RESTRICT,
    canonical_sha256 BLOB NOT NULL CHECK (length(canonical_sha256)=32),
    cancelled_at INTEGER,
    cancellation_reason TEXT,
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    UNIQUE (rate_card_id,id),
    FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT,
    CHECK (created_at <= effective_from),
    CHECK ((cancelled_at IS NULL AND cancellation_reason IS NULL) OR (cancelled_at IS NOT NULL AND cancellation_reason IS NOT NULL AND cancelled_at >= created_at AND cancelled_at < effective_from AND length(cancellation_reason) BETWEEN 1 AND 500)),
    CHECK (COALESCE(CASE WHEN json_valid(pricing_payload) THEN ((schedule_id IS NULL AND json_type(pricing_payload,'$.standard')='object' AND json_type(pricing_payload,'$.scheduled')='null') OR (schedule_id IS NOT NULL AND json_type(pricing_payload,'$.standard')='null' AND json_type(pricing_payload,'$.scheduled')='object')) ELSE 0 END,0)),
    UNIQUE (id,schedule_id)
,
 CHECK (id IS NULL OR typeof(id)='integer'),
 CHECK (rate_card_id IS NULL OR typeof(rate_card_id)='integer'),
 CHECK (effective_from IS NULL OR typeof(effective_from)='integer'),
 CHECK (pricing_schema_version IS NULL OR typeof(pricing_schema_version)='integer'),
 CHECK (schedule_id IS NULL OR typeof(schedule_id)='integer'),
 CHECK (cancelled_at IS NULL OR typeof(cancelled_at)='integer'),
 CHECK (created_at IS NULL OR typeof(created_at)='integer')
);

CREATE TABLE system_setting (setting_key TEXT PRIMARY KEY NOT NULL CHECK (setting_key IN ('user.max_keys_per_user','user.default_group_id','fx.automatic_enabled')),
 value_json TEXT NOT NULL CHECK (length(value_json) <= 128 AND json_valid(value_json)),schema_version INTEGER NOT NULL CHECK (schema_version=1),
 revision INTEGER NOT NULL CHECK (revision >= 0),updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
 CHECK (CASE WHEN json_valid(value_json) THEN ((setting_key='fx.automatic_enabled' AND json_type(value_json) IN ('true','false')) OR (setting_key='user.max_keys_per_user' AND json_type(value_json)='integer' AND json_extract(value_json,'$') BETWEEN 1 AND 2147483647) OR (setting_key='user.default_group_id' AND (json_type(value_json)='null' OR (json_type(value_json)='integer' AND json_extract(value_json,'$') BETWEEN 1 AND 9223372036854775807)))) ELSE 0 END),
 CHECK (schema_version IS NULL OR typeof(schema_version)='integer'),
 CHECK (revision IS NULL OR typeof(revision)='integer'),
 CHECK (updated_at IS NULL OR typeof(updated_at)='integer')
);

INSERT INTO credit_account(user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at) SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at FROM phase2_keep_credit_account;

INSERT INTO credit_replenishment_plan(user_id,current_version_id,revision,enabled,last_processed_cycle_key,next_scheduled_at,created_at,updated_at) SELECT user_id,current_version_id,revision,enabled,last_processed_cycle_key,next_scheduled_at,created_at,updated_at FROM phase2_keep_credit_replenishment_plan;

INSERT INTO credit_replenishment_plan_version(id,user_id,mode,amount_picos,cap_amount_picos,interval_kind,timezone,created_at) SELECT id,user_id,mode,amount_picos,cap_amount_picos,interval_kind,timezone,created_at FROM phase2_keep_credit_replenishment_plan_version;

INSERT INTO fx_rate_fact(id,base_currency,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at) SELECT id,base_currency,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at FROM phase2_keep_fx_rate_fact;

INSERT INTO rate_card(id,name_key,name,description,billing_scene,currency_code,revision,archived_at,created_at,updated_at) SELECT id,name_key,name,description,billing_scene,currency_code,revision,archived_at,created_at,updated_at FROM phase2_keep_rate_card;

INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,cancelled_at,cancellation_reason,created_at) SELECT id,rate_card_id,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,cancelled_at,cancellation_reason,created_at FROM phase2_keep_rate_card_version;

INSERT INTO system_setting(setting_key,value_json,schema_version,revision,updated_at) SELECT setting_key,value_json,schema_version,revision,updated_at FROM phase2_keep_system_setting;

UPDATE user_auth_session SET revoked_at=(SELECT p.revoked_at FROM phase2_keep_user_auth_session p WHERE p.id=user_auth_session.id),revoked_reason=(SELECT p.revoked_reason FROM phase2_keep_user_auth_session p WHERE p.id=user_auth_session.id);

-- PHASE2_RESTORE_CONSTRAINTS

CREATE TRIGGER trg_phase2_credit_account_wallet_identity_immutable BEFORE UPDATE ON credit_account WHEN NEW.user_id IS NOT OLD.user_id OR NEW.currency_code IS NOT OLD.currency_code BEGIN SELECT RAISE(ABORT,'phase2 identity or capture is immutable'); END;

CREATE TRIGGER trg_phase2_credit_adjustment_receipt_immutable_update BEFORE UPDATE ON credit_adjustment_receipt BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE TRIGGER trg_phase2_credit_adjustment_receipt_immutable_delete BEFORE DELETE ON credit_adjustment_receipt BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE UNIQUE INDEX idx_phase2_credit_replenishment_cycle_0 ON credit_replenishment_cycle(user_id,local_cycle_key);

CREATE INDEX idx_phase2_credit_replenishment_cycle_1 ON credit_replenishment_cycle(user_id,executed_at,id);

CREATE TRIGGER trg_phase2_credit_replenishment_cycle_immutable_update BEFORE UPDATE ON credit_replenishment_cycle BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE TRIGGER trg_phase2_credit_replenishment_cycle_immutable_delete BEFORE DELETE ON credit_replenishment_cycle BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE INDEX idx_phase2_credit_replenishment_plan_0 ON credit_replenishment_plan(enabled,next_scheduled_at,user_id);

CREATE TRIGGER trg_phase2_credit_replenishment_plan_plan_owner_immutable BEFORE UPDATE ON credit_replenishment_plan WHEN NEW.user_id IS NOT OLD.user_id OR NEW.created_at IS NOT OLD.created_at BEGIN SELECT RAISE(ABORT,'phase2 identity or capture is immutable'); END;

CREATE UNIQUE INDEX idx_phase2_credit_replenishment_plan_version_0 ON credit_replenishment_plan_version(user_id,id);

CREATE TRIGGER trg_phase2_credit_replenishment_plan_version_immutable_update BEFORE UPDATE ON credit_replenishment_plan_version BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE TRIGGER trg_phase2_credit_replenishment_plan_version_immutable_delete BEFORE DELETE ON credit_replenishment_plan_version BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE INDEX idx_phase2_credit_transaction_0 ON credit_transaction(user_id,created_at,id);

CREATE UNIQUE INDEX idx_phase2_credit_transaction_1 ON credit_transaction(adjustment_operation_id) WHERE adjustment_operation_id IS NOT NULL;

CREATE UNIQUE INDEX idx_phase2_credit_transaction_2 ON credit_transaction(request_record_id) WHERE request_record_id IS NOT NULL;

CREATE UNIQUE INDEX idx_phase2_credit_transaction_3 ON credit_transaction(replenishment_cycle_id) WHERE replenishment_cycle_id IS NOT NULL;

CREATE TRIGGER trg_phase2_credit_transaction_immutable_update BEFORE UPDATE ON credit_transaction BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE TRIGGER trg_phase2_credit_transaction_immutable_delete BEFORE DELETE ON credit_transaction BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE TRIGGER trg_phase2_credit_transaction_source_owner BEFORE INSERT ON credit_transaction WHEN (NEW.adjustment_operation_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM credit_adjustment_receipt r WHERE r.operation_id=NEW.adjustment_operation_id AND r.user_id=NEW.user_id AND ((NEW.kind='MANUAL_ADD' AND r.operation='ADD' AND NEW.amount_picos=r.requested_amount_picos) OR (NEW.kind='MANUAL_DEDUCT' AND r.operation='DEDUCT' AND NEW.amount_picos=-r.requested_amount_picos) OR (NEW.kind='MANUAL_SET' AND r.operation='SET_TO')))) OR (NEW.request_record_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM request_record r WHERE r.record_id=NEW.request_record_id AND r.user_id=NEW.user_id)) OR (NEW.replenishment_cycle_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM credit_replenishment_cycle c WHERE c.id=NEW.replenishment_cycle_id AND c.user_id=NEW.user_id)) BEGIN SELECT RAISE(ABORT,'phase2 ledger source owner mismatch'); END;

CREATE INDEX idx_phase2_fx_rate_fact_0 ON fx_rate_fact(base_currency,quote_currency,effective_at DESC,id DESC);

CREATE TRIGGER trg_phase2_fx_rate_fact_immutable_update BEFORE UPDATE ON fx_rate_fact BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE TRIGGER trg_phase2_fx_rate_fact_immutable_delete BEFORE DELETE ON fx_rate_fact BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE INDEX idx_phase2_request_artifact_0 ON request_artifact(request_record_id,artifact_kind) WHERE object_state='PRESENT';

CREATE TRIGGER trg_phase2_request_artifact_artifact_fact_immutable BEFORE UPDATE ON request_artifact WHEN NEW.request_record_id IS NOT OLD.request_record_id OR NEW.artifact_kind IS NOT OLD.artifact_kind OR NEW.storage_backend IS NOT OLD.storage_backend OR NEW.captured_at IS NOT OLD.captured_at OR NEW.partial_reason IS NOT OLD.partial_reason OR NEW.failure_code IS NOT OLD.failure_code OR NEW.content_type IS NOT OLD.content_type OR NEW.content_encoding IS NOT OLD.content_encoding OR NEW.original_size_bytes IS NOT OLD.original_size_bytes OR NEW.stored_size_bytes IS NOT OLD.stored_size_bytes OR NEW.content_sha256 IS NOT OLD.content_sha256 OR NEW.object_sha256 IS NOT OLD.object_sha256 BEGIN SELECT RAISE(ABORT,'phase2 identity or capture is immutable'); END;

CREATE TRIGGER trg_phase2_artifact_state_time BEFORE UPDATE ON request_artifact WHEN (NEW.object_state IS OLD.object_state AND NEW.object_state_updated_at IS NOT OLD.object_state_updated_at) OR (NEW.object_state IS NOT OLD.object_state AND NEW.object_state_updated_at<OLD.object_state_updated_at) BEGIN SELECT RAISE(ABORT,'phase2 artifact state time mismatch'); END;

CREATE UNIQUE INDEX idx_phase2_request_record_0 ON request_record(request_id);

CREATE INDEX idx_phase2_request_record_1 ON request_record(received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_2 ON request_record(user_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_3 ON request_record(api_key_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_4 ON request_record(provider_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_5 ON request_record(model_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_6 ON request_record(logical_model_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_7 ON request_record((received_at+total_duration_ms),record_id);

CREATE TRIGGER trg_phase2_request_record_immutable_update BEFORE UPDATE ON request_record BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE TRIGGER trg_phase2_request_record_immutable_delete BEFORE DELETE ON request_record BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE INDEX idx_phase2_request_record_data_0 ON request_record_data(request_record_id) WHERE primary_pricing_issue_flags<>0;

CREATE TRIGGER trg_phase2_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE TRIGGER trg_phase2_request_record_data_immutable_delete BEFORE DELETE ON request_record_data BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE INDEX idx_phase2_request_record_tool_0 ON request_record_tool(request_record_id) WHERE tool_pricing_issue_flags<>0;

CREATE INDEX idx_phase2_request_record_tool_1 ON request_record_tool(tool_model_version_id,request_record_id);

CREATE TRIGGER trg_phase2_request_record_tool_immutable_update BEFORE UPDATE ON request_record_tool BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE TRIGGER trg_phase2_request_record_tool_immutable_delete BEFORE DELETE ON request_record_tool BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END;

CREATE TRIGGER trg_phase1_rate_card_identity BEFORE UPDATE ON rate_card WHEN NEW.id IS NOT OLD.id OR NEW.billing_scene IS NOT OLD.billing_scene OR NEW.currency_code IS NOT OLD.currency_code OR NEW.created_at IS NOT OLD.created_at BEGIN SELECT RAISE(ABORT,'Rate Card identity is immutable'); END;

CREATE TRIGGER trg_phase1_rate_card_version_immutable_update BEFORE UPDATE ON rate_card_version WHEN NEW.id IS NOT OLD.id OR NEW.rate_card_id IS NOT OLD.rate_card_id OR NEW.effective_from IS NOT OLD.effective_from OR NEW.pricing_schema_version IS NOT OLD.pricing_schema_version OR NEW.pricing_payload IS NOT OLD.pricing_payload OR NEW.schedule_id IS NOT OLD.schedule_id OR NEW.canonical_sha256 IS NOT OLD.canonical_sha256 OR NEW.created_at IS NOT OLD.created_at OR OLD.cancelled_at IS NOT NULL OR NEW.cancelled_at IS NULL OR NEW.cancellation_reason IS NULL BEGIN SELECT RAISE(ABORT,'configuration version is immutable'); END;

CREATE TRIGGER trg_phase1_rate_card_version_immutable_delete BEFORE DELETE ON rate_card_version BEGIN SELECT RAISE(ABORT,'configuration version is immutable'); END;

CREATE UNIQUE INDEX uq_rate_card_effective_live ON rate_card_version(rate_card_id,effective_from) WHERE cancelled_at IS NULL;

CREATE INDEX idx_rate_card_effective ON rate_card_version(rate_card_id,effective_from DESC,created_at DESC,id DESC);

CREATE TRIGGER trg_phase2_request_tool_provider BEFORE INSERT ON request_record_tool WHEN NOT EXISTS(SELECT 1 FROM request_record r JOIN model_version v ON v.id=NEW.tool_model_version_id AND v.provider_id=r.provider_id WHERE r.record_id=NEW.request_record_id) BEGIN SELECT RAISE(ABORT,'phase2 tool provider mismatch'); END;

CREATE TRIGGER trg_immutable_request_diagnostic_context_update BEFORE UPDATE ON request_diagnostic_context
BEGIN SELECT RAISE(ABORT, 'request_diagnostic_context is immutable'); END;

CREATE TRIGGER trg_request_diagnostic_context_matches_record BEFORE INSERT ON request_diagnostic_context
WHEN NOT EXISTS (
    SELECT 1 FROM request_record AS r
    WHERE r.record_id = NEW.request_record_id
      AND json_extract(NEW.context_payload, '$.request_id') = r.request_id
      AND NEW.operation = r.operation
      AND NOT EXISTS (
          SELECT 1 FROM request_record_data AS d
          WHERE d.request_record_id = r.record_id
            AND json_extract(d.detail_json, '$.selection_reason') <> 'ADMIN_DIAGNOSTIC'
      )
)
BEGIN SELECT RAISE(ABORT, 'diagnostic context does not match immutable request record'); END;

CREATE TRIGGER trg_immutable_sensitive_summary_update BEFORE UPDATE ON request_sensitive_content_summary
BEGIN SELECT RAISE(ABORT, 'sensitive summary is immutable'); END;

CREATE TRIGGER trg_sensitive_summary_matches_record BEFORE INSERT ON request_sensitive_content_summary
WHEN NOT EXISTS (
    SELECT 1 FROM request_record r WHERE r.record_id = NEW.request_record_id
    AND r.request_id = json_extract(NEW.summary_payload, '$.request_id')
    AND r.user_id = json_extract(NEW.summary_payload, '$.user_id')
)
BEGIN SELECT RAISE(ABORT, 'sensitive summary does not match request ownership'); END;
