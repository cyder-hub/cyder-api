-- Allow startup to adopt the first PRESET exchange-rate fact.
CREATE TEMP TABLE fx_rate_fact_before_preset AS
    SELECT id,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at
      FROM fx_rate_fact;

DROP TABLE fx_rate_fact;

CREATE TABLE fx_rate_fact (
    id INTEGER NOT NULL,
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
    CHECK (quote_currency='CNY'),
    CHECK ((source='ECB' AND provider_date IS NOT NULL AND manual_reason IS NULL) OR (source='MANUAL' AND provider_date IS NULL) OR (source='PRESET' AND provider_date IS NULL AND manual_reason IS NULL)),
    CHECK (provider_date IS NULL OR (length(provider_date)=10 AND provider_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' AND COALESCE(date(provider_date)=provider_date,0))),
    CHECK (manual_reason IS NULL OR (length(manual_reason) BETWEEN 1 AND 500 AND manual_reason=trim(manual_reason) AND instr(manual_reason,char(0))=0))
);

INSERT INTO fx_rate_fact(id,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at)
    SELECT id,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at
      FROM temp.fx_rate_fact_before_preset;
DROP TABLE temp.fx_rate_fact_before_preset;

CREATE INDEX idx_fx_rate_fact_quote_effective ON fx_rate_fact(quote_currency,effective_at DESC,id DESC);
CREATE TRIGGER trg_fx_rate_fact_immutable_delete BEFORE DELETE ON fx_rate_fact BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;
CREATE TRIGGER trg_fx_rate_fact_immutable_update BEFORE UPDATE ON fx_rate_fact BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

-- Record the management initiator and protect consumer-only associations.
-- Rebuild the connected evidence graph while foreign keys stay enabled.
-- Each staging table references the staging owners within this transaction.

CREATE TABLE diagnostic_identity_copy_request_record (
    record_id INTEGER NOT NULL,
    request_id TEXT NOT NULL,
    client_request_id TEXT,
    user_id INTEGER NOT NULL,
    api_key_id INTEGER,
    api_key_credential_id INTEGER,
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
    request_source TEXT NOT NULL CHECK (request_source IN ('STANDARD','ADMIN_DIAGNOSTIC')),
    upstream_request_sent_after_ms INTEGER CHECK (upstream_request_sent_after_ms IS NULL OR (typeof(upstream_request_sent_after_ms)='integer' AND upstream_request_sent_after_ms>=0)),
    CHECK (typeof(record_id)='integer' AND record_id>0),
    CHECK (typeof(user_id)='integer' AND user_id>0),
    CHECK (api_key_id IS NULL OR (typeof(api_key_id)='integer' AND api_key_id>0)),
    CHECK (api_key_credential_id IS NULL OR (typeof(api_key_credential_id)='integer' AND api_key_credential_id>0)),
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
    CHECK (api_id IS NULL OR length(api_id) BETWEEN 1 AND 64),
    CONSTRAINT request_record_consumer_identity_check CHECK (
        (api_key_id IS NOT NULL AND api_key_credential_id IS NOT NULL)
        OR (request_source='ADMIN_DIAGNOSTIC' AND api_key_id IS NULL AND api_key_credential_id IS NULL)
    ),
    CONSTRAINT request_record_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_api_key_user_fkey FOREIGN KEY (api_key_id, user_id) REFERENCES api_key(id, user_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_api_key_credential_fkey FOREIGN KEY (api_key_id, api_key_credential_id) REFERENCES api_key_credential(api_key_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_logical_model_version_fkey FOREIGN KEY (logical_model_id, logical_model_version_id) REFERENCES logical_model_version(logical_model_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_model_version_fkey FOREIGN KEY (model_id, model_version_id) REFERENCES model_version(model_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_model_provider_fkey FOREIGN KEY (model_version_id, provider_id) REFERENCES model_version(id, provider_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_provider_version_fkey FOREIGN KEY (provider_id, provider_version_id) REFERENCES provider_version(provider_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_provider_credential_fkey FOREIGN KEY (provider_id, provider_credential_id) REFERENCES provider_credential(provider_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_data_fkey FOREIGN KEY (record_id) REFERENCES diagnostic_identity_copy_request_record_data(request_record_id) ON DELETE RESTRICT ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED
);

CREATE TABLE diagnostic_identity_copy_request_record_data (
    request_record_id INTEGER NOT NULL CHECK (typeof(request_record_id)='integer' AND request_record_id>0),
    first_response_body_after_ms INTEGER CHECK (first_response_body_after_ms IS NULL OR (typeof(first_response_body_after_ms)='integer' AND first_response_body_after_ms>=0)),
    first_token_after_ms INTEGER CHECK (first_token_after_ms IS NULL OR (typeof(first_token_after_ms)='integer' AND first_token_after_ms>=0)),
    primary_usage_flags INTEGER NOT NULL DEFAULT 0 CHECK (typeof(primary_usage_flags)='integer' AND primary_usage_flags>=0),
    primary_token_lower_bound INTEGER NOT NULL DEFAULT 0 CHECK (typeof(primary_token_lower_bound)='integer' AND primary_token_lower_bound>=0),
    primary_input_tokens INTEGER NOT NULL DEFAULT 0 CHECK (typeof(primary_input_tokens)='integer' AND primary_input_tokens>=0),
    primary_output_tokens INTEGER NOT NULL DEFAULT 0 CHECK (typeof(primary_output_tokens)='integer' AND primary_output_tokens>=0),
    primary_uncached_input_tokens INTEGER NOT NULL DEFAULT 0 CHECK (typeof(primary_uncached_input_tokens)='integer' AND primary_uncached_input_tokens>=0),
    primary_cache_read_input_tokens INTEGER NOT NULL DEFAULT 0 CHECK (typeof(primary_cache_read_input_tokens)='integer' AND primary_cache_read_input_tokens>=0),
    primary_cache_write_input_tokens INTEGER NOT NULL DEFAULT 0 CHECK (typeof(primary_cache_write_input_tokens)='integer' AND primary_cache_write_input_tokens>=0),
    primary_input_images INTEGER NOT NULL DEFAULT 0 CHECK (typeof(primary_input_images)='integer' AND primary_input_images>=0),
    primary_output_images INTEGER NOT NULL DEFAULT 0 CHECK (typeof(primary_output_images)='integer' AND primary_output_images>=0),
    primary_pricing_currency_code TEXT CHECK (primary_pricing_currency_code IS NULL OR (primary_pricing_currency_code IN ('USD','CNY'))),
    wallet_currency_code TEXT CHECK (wallet_currency_code IS NULL OR (wallet_currency_code IN ('USD','CNY'))),
    primary_amount_picos INTEGER NOT NULL DEFAULT 0 CHECK (typeof(primary_amount_picos)='integer' AND primary_amount_picos>=0),
    primary_wallet_amount_picos INTEGER NOT NULL DEFAULT 0 CHECK (typeof(primary_wallet_amount_picos)='integer' AND primary_wallet_amount_picos>=0),
    primary_usd_amount_picos INTEGER NOT NULL DEFAULT 0 CHECK (typeof(primary_usd_amount_picos)='integer' AND primary_usd_amount_picos>=0),
    primary_pricing_status TEXT NOT NULL CHECK (primary_pricing_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    primary_cost_status TEXT NOT NULL CHECK (primary_cost_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    primary_wallet_settlement_status TEXT NOT NULL CHECK (primary_wallet_settlement_status IN ('NOT_REQUIRED','SETTLED','PARTIALLY_SETTLED','UNSETTLED')),
    accounting_flags INTEGER NOT NULL DEFAULT 0 CHECK (typeof(accounting_flags)='integer' AND accounting_flags>=0),
    pricing_flags INTEGER NOT NULL DEFAULT 0 CHECK (typeof(pricing_flags)='integer' AND pricing_flags>=0),
    rate_card_version_id INTEGER,
    pricing_adjustment_id INTEGER,
    request_transform_status TEXT NOT NULL CHECK (request_transform_status IN ('NOT_EXECUTED','PASSTHROUGH','CONVERTED','LOSSY','REJECTED','ERROR','UNKNOWN')),
    response_transform_status TEXT NOT NULL CHECK (response_transform_status IN ('NOT_EXECUTED','PASSTHROUGH','CONVERTED','LOSSY','REJECTED','ERROR','UNKNOWN')),
    detail_json TEXT NOT NULL CHECK (length(CAST(detail_json AS BLOB)) BETWEEN 2 AND 33554432 AND CASE WHEN json_valid(detail_json) THEN json_type(detail_json)='object' ELSE 0 END),
    billing_json TEXT NOT NULL CHECK (length(CAST(billing_json AS BLOB)) BETWEEN 2 AND 33554432 AND CASE WHEN json_valid(billing_json) THEN json_type(billing_json)='object' ELSE 0 END),
    diagnostic_json TEXT CHECK (diagnostic_json IS NULL OR (length(CAST(diagnostic_json AS BLOB)) BETWEEN 2 AND 33554432 AND CASE WHEN json_valid(diagnostic_json) THEN json_type(diagnostic_json)='object' ELSE 0 END)),
    PRIMARY KEY (request_record_id),
    CHECK (accounting_flags BETWEEN 0 AND 7),
    CHECK (pricing_flags BETWEEN 0 AND 7),
    CHECK (((accounting_flags & 4)<>0)=(primary_wallet_amount_picos>0)),
    CHECK ((accounting_flags & 4)=0 OR (accounting_flags & 2)<>0),
    CHECK ((primary_amount_picos=0 AND primary_usd_amount_picos=0) OR primary_pricing_currency_code IS NOT NULL),
    CHECK ((primary_usage_flags & ~524287)=0),
    CHECK ((primary_usage_flags & 3)<>0 OR (primary_usage_flags & 131068)=0),
    CHECK ((primary_usage_flags & 65536)=0 OR ((primary_usage_flags & 3) IN (2,3) AND (primary_usage_flags & 16)<>0)),
    CHECK ((primary_usage_flags & 32768)=0 OR ((primary_usage_flags & 16392)=16392 AND (primary_usage_flags & 64)<>0 AND primary_cache_read_input_tokens<=primary_input_tokens)),
    CHECK ((primary_usage_flags & 4)<>0 OR primary_token_lower_bound=0),
    CHECK ((primary_usage_flags & 8)<>0 OR primary_input_tokens=0),
    CHECK ((primary_usage_flags & 16)<>0 OR primary_output_tokens=0),
    CHECK ((primary_usage_flags & 32)<>0 OR primary_uncached_input_tokens=0),
    CHECK ((primary_usage_flags & 64)<>0 OR primary_cache_read_input_tokens=0),
    CHECK ((primary_usage_flags & 128)<>0 OR primary_cache_write_input_tokens=0),
    CHECK ((primary_usage_flags & 256)<>0 OR primary_input_images=0),
    CHECK ((primary_usage_flags & 512)<>0 OR primary_output_images=0),
    CHECK (primary_wallet_amount_picos=0 OR wallet_currency_code IS NOT NULL),
    CONSTRAINT request_record_data_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES diagnostic_identity_copy_request_record(record_id) ON DELETE CASCADE ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_data_rate_card_version_id_fkey FOREIGN KEY (rate_card_version_id) REFERENCES rate_card_version(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_data_pricing_adjustment_id_fkey FOREIGN KEY (pricing_adjustment_id) REFERENCES pricing_adjustment(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

CREATE TABLE diagnostic_identity_copy_request_record_tool (
    request_record_id INTEGER NOT NULL CHECK (typeof(request_record_id)='integer' AND request_record_id>0),
    tool_ordinal INTEGER NOT NULL CHECK (typeof(tool_ordinal)='integer' AND tool_ordinal>=0 AND tool_ordinal<=2147483647),
    tool_kind TEXT NOT NULL CHECK (tool_kind IN ('IMAGE_MODEL','ADVISOR_MODEL','SEARCH')),
    model_version_id INTEGER CHECK (model_version_id IS NULL OR (typeof(model_version_id)='integer' AND model_version_id>0)),
    upstream_reported_model TEXT,
    call_count INTEGER NOT NULL DEFAULT 0 CHECK (typeof(call_count)='integer' AND call_count>=0),
    usage_flags INTEGER NOT NULL DEFAULT 0 CHECK (typeof(usage_flags)='integer' AND usage_flags>=0),
    token_lower_bound INTEGER NOT NULL DEFAULT 0 CHECK (typeof(token_lower_bound)='integer' AND token_lower_bound>=0),
    input_tokens INTEGER NOT NULL DEFAULT 0 CHECK (typeof(input_tokens)='integer' AND input_tokens>=0),
    output_tokens INTEGER NOT NULL DEFAULT 0 CHECK (typeof(output_tokens)='integer' AND output_tokens>=0),
    uncached_input_tokens INTEGER NOT NULL DEFAULT 0 CHECK (typeof(uncached_input_tokens)='integer' AND uncached_input_tokens>=0),
    cache_read_input_tokens INTEGER NOT NULL DEFAULT 0 CHECK (typeof(cache_read_input_tokens)='integer' AND cache_read_input_tokens>=0),
    cache_write_input_tokens INTEGER NOT NULL DEFAULT 0 CHECK (typeof(cache_write_input_tokens)='integer' AND cache_write_input_tokens>=0),
    input_images INTEGER NOT NULL DEFAULT 0 CHECK (typeof(input_images)='integer' AND input_images>=0),
    output_images INTEGER NOT NULL DEFAULT 0 CHECK (typeof(output_images)='integer' AND output_images>=0),
    pricing_currency_code TEXT CHECK (pricing_currency_code IS NULL OR (pricing_currency_code IN ('USD','CNY'))),
    amount_picos INTEGER NOT NULL DEFAULT 0 CHECK (typeof(amount_picos)='integer' AND amount_picos>=0),
    wallet_amount_picos INTEGER NOT NULL DEFAULT 0 CHECK (typeof(wallet_amount_picos)='integer' AND wallet_amount_picos>=0),
    usd_amount_picos INTEGER NOT NULL DEFAULT 0 CHECK (typeof(usd_amount_picos)='integer' AND usd_amount_picos>=0),
    pricing_status TEXT NOT NULL CHECK (pricing_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    cost_status TEXT NOT NULL CHECK (cost_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    wallet_settlement_status TEXT NOT NULL CHECK (wallet_settlement_status IN ('NOT_REQUIRED','SETTLED','PARTIALLY_SETTLED','UNSETTLED')),
    accounting_flags INTEGER NOT NULL DEFAULT 0 CHECK (typeof(accounting_flags)='integer' AND accounting_flags>=0),
    pricing_flags INTEGER NOT NULL DEFAULT 0 CHECK (typeof(pricing_flags)='integer' AND pricing_flags>=0),
    rate_card_version_id INTEGER,
    pricing_adjustment_id INTEGER,
    detail_json TEXT NOT NULL CHECK (length(CAST(detail_json AS BLOB)) BETWEEN 2 AND 33554432 AND CASE WHEN json_valid(detail_json) THEN json_type(detail_json)='object' ELSE 0 END),
    billing_json TEXT NOT NULL CHECK (length(CAST(billing_json AS BLOB)) BETWEEN 2 AND 33554432 AND CASE WHEN json_valid(billing_json) THEN json_type(billing_json)='object' ELSE 0 END),
    PRIMARY KEY (request_record_id,tool_ordinal),
    CHECK (accounting_flags BETWEEN 0 AND 7),
    CHECK (pricing_flags BETWEEN 0 AND 7),
    CHECK (((accounting_flags & 4)<>0)=(wallet_amount_picos>0)),
    CHECK ((accounting_flags & 4)=0 OR (accounting_flags & 2)<>0),
    CHECK ((amount_picos=0 AND usd_amount_picos=0) OR pricing_currency_code IS NOT NULL),
    CHECK ((usage_flags & ~655359)=0),
    CHECK ((usage_flags & 3)<>0 OR (usage_flags & 131068)=0),
    CHECK ((usage_flags & 65536)=0 OR ((usage_flags & 3) IN (2,3) AND (usage_flags & 16)<>0)),
    CHECK ((usage_flags & 32768)=0 OR ((usage_flags & 16392)=16392 AND (usage_flags & 64)<>0 AND cache_read_input_tokens<=input_tokens)),
    CHECK ((usage_flags & 4)<>0 OR token_lower_bound=0),
    CHECK ((usage_flags & 8)<>0 OR input_tokens=0),
    CHECK ((usage_flags & 16)<>0 OR output_tokens=0),
    CHECK ((usage_flags & 32)<>0 OR uncached_input_tokens=0),
    CHECK ((usage_flags & 64)<>0 OR cache_read_input_tokens=0),
    CHECK ((usage_flags & 128)<>0 OR cache_write_input_tokens=0),
    CHECK ((usage_flags & 256)<>0 OR input_images=0),
    CHECK ((usage_flags & 512)<>0 OR output_images=0),
    CHECK (tool_kind='SEARCH' OR model_version_id IS NOT NULL),
    CHECK ((usage_flags & 524288)<>0 OR call_count=0),
    CONSTRAINT request_record_tool_model_version_id_fkey FOREIGN KEY (model_version_id) REFERENCES model_version(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_tool_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES diagnostic_identity_copy_request_record(record_id) ON DELETE CASCADE ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_tool_rate_card_version_id_fkey FOREIGN KEY (rate_card_version_id) REFERENCES rate_card_version(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_tool_pricing_adjustment_id_fkey FOREIGN KEY (pricing_adjustment_id) REFERENCES pricing_adjustment(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

CREATE TABLE diagnostic_identity_copy_request_artifact (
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
    CHECK ((failure_code IS NOT NULL AND partial_reason IS NULL AND object_state='NOT_CREATED' AND storage_backend IS NULL AND stored_size_bytes IS NULL AND content_sha256 IS NULL AND object_sha256 IS NULL) OR (failure_code IS NULL AND object_state IN ('PRESENT','MISSING','CORRUPT') AND storage_backend IS NOT NULL AND original_size_bytes IS NOT NULL AND stored_size_bytes IS NOT NULL AND content_sha256 IS NOT NULL AND object_sha256 IS NOT NULL)),
    CONSTRAINT request_artifact_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES diagnostic_identity_copy_request_record(record_id) ON DELETE CASCADE ON UPDATE NO ACTION NOT DEFERRABLE
);

CREATE TABLE diagnostic_identity_copy_request_sensitive_content_summary (
    request_record_id INTEGER PRIMARY KEY,
    summary_payload TEXT NOT NULL CHECK (length(CAST(summary_payload AS BLOB)) BETWEEN 1 AND 65536 AND CASE WHEN json_valid(summary_payload) THEN COALESCE(json_type(summary_payload)='object',0) ELSE 0 END),
    CONSTRAINT request_sensitive_content_summary_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES diagnostic_identity_copy_request_record(record_id) ON DELETE CASCADE ON UPDATE NO ACTION NOT DEFERRABLE
);

CREATE TABLE diagnostic_identity_copy_credit_transaction (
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
    CHECK (kind IN ('OPENING_GRANT','PERIODIC_GRANT','MANUAL_ADD','MANUAL_DEDUCT','MANUAL_SET','COST_DEBIT')),
    CHECK ((kind='OPENING_GRANT' AND amount_picos>0 AND adjustment_operation_id IS NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='PERIODIC_GRANT' AND amount_picos>0 AND adjustment_operation_id IS NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NOT NULL) OR (kind='MANUAL_ADD' AND amount_picos>0 AND adjustment_operation_id IS NOT NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='MANUAL_DEDUCT' AND amount_picos<0 AND adjustment_operation_id IS NOT NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='MANUAL_SET' AND amount_picos<>0 AND adjustment_operation_id IS NOT NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='COST_DEBIT' AND amount_picos<0 AND adjustment_operation_id IS NULL AND request_record_id IS NOT NULL AND replenishment_cycle_id IS NULL)),
    CONSTRAINT credit_transaction_user_id_fkey FOREIGN KEY (user_id) REFERENCES credit_account(user_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT credit_transaction_adjustment_operation_id_fkey FOREIGN KEY (adjustment_operation_id) REFERENCES credit_adjustment_receipt(operation_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT credit_transaction_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES diagnostic_identity_copy_request_record(record_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT credit_transaction_replenishment_cycle_id_fkey FOREIGN KEY (replenishment_cycle_id) REFERENCES credit_replenishment_cycle(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- Preserve every ordinary column, including the identity of each historical debit.
INSERT INTO diagnostic_identity_copy_request_record(
    record_id,request_id,client_request_id,user_id,api_key_id,api_key_credential_id,
    logical_model_id,logical_model_version_id,model_id,model_version_id,provider_id,
    provider_version_id,provider_credential_id,api_id,requested_model_name,resolved_patch_suffix,
    upstream_reported_model,operation,downstream_protocol,status,visibility,error_code,
    upstream_outcome,actual_response_mode,upstream_http_status,received_at,persisted_at,
    total_duration_ms,request_source,upstream_request_sent_after_ms
)
SELECT
    record_id,request_id,client_request_id,user_id,api_key_id,api_key_credential_id,
    logical_model_id,logical_model_version_id,model_id,model_version_id,provider_id,
    provider_version_id,provider_credential_id,api_id,requested_model_name,resolved_patch_suffix,
    upstream_reported_model,operation,downstream_protocol,status,visibility,error_code,
    upstream_outcome,actual_response_mode,upstream_http_status,received_at,persisted_at,
    total_duration_ms,request_source,upstream_request_sent_after_ms
  FROM request_record;

INSERT INTO diagnostic_identity_copy_request_record_data(
    request_record_id,first_response_body_after_ms,first_token_after_ms,primary_usage_flags,
    primary_token_lower_bound,primary_input_tokens,primary_output_tokens,
    primary_uncached_input_tokens,primary_cache_read_input_tokens,
    primary_cache_write_input_tokens,primary_input_images,primary_output_images,
    primary_pricing_currency_code,wallet_currency_code,primary_amount_picos,
    primary_wallet_amount_picos,primary_usd_amount_picos,primary_pricing_status,
    primary_cost_status,primary_wallet_settlement_status,accounting_flags,pricing_flags,
    rate_card_version_id,pricing_adjustment_id,request_transform_status,
    response_transform_status,detail_json,billing_json,diagnostic_json
)
SELECT
    request_record_id,first_response_body_after_ms,first_token_after_ms,primary_usage_flags,
    primary_token_lower_bound,primary_input_tokens,primary_output_tokens,
    primary_uncached_input_tokens,primary_cache_read_input_tokens,
    primary_cache_write_input_tokens,primary_input_images,primary_output_images,
    primary_pricing_currency_code,wallet_currency_code,primary_amount_picos,
    primary_wallet_amount_picos,primary_usd_amount_picos,primary_pricing_status,
    primary_cost_status,primary_wallet_settlement_status,accounting_flags,pricing_flags,
    rate_card_version_id,pricing_adjustment_id,request_transform_status,
    response_transform_status,detail_json,billing_json,diagnostic_json
  FROM request_record_data;

INSERT INTO diagnostic_identity_copy_request_record_tool(
    request_record_id,tool_ordinal,tool_kind,model_version_id,upstream_reported_model,call_count,
    usage_flags,token_lower_bound,input_tokens,output_tokens,uncached_input_tokens,
    cache_read_input_tokens,cache_write_input_tokens,input_images,output_images,
    pricing_currency_code,amount_picos,wallet_amount_picos,usd_amount_picos,pricing_status,
    cost_status,wallet_settlement_status,accounting_flags,pricing_flags,rate_card_version_id,
    pricing_adjustment_id,detail_json,billing_json
)
SELECT
    request_record_id,tool_ordinal,tool_kind,model_version_id,upstream_reported_model,call_count,
    usage_flags,token_lower_bound,input_tokens,output_tokens,uncached_input_tokens,
    cache_read_input_tokens,cache_write_input_tokens,input_images,output_images,
    pricing_currency_code,amount_picos,wallet_amount_picos,usd_amount_picos,pricing_status,
    cost_status,wallet_settlement_status,accounting_flags,pricing_flags,rate_card_version_id,
    pricing_adjustment_id,detail_json,billing_json
  FROM request_record_tool;

INSERT INTO diagnostic_identity_copy_request_artifact(
    request_record_id,artifact_kind,storage_backend,object_state,object_state_updated_at,
    captured_at,partial_reason,failure_code,content_type,content_encoding,original_size_bytes,
    stored_size_bytes,content_sha256,object_sha256
)
SELECT
    request_record_id,artifact_kind,storage_backend,object_state,object_state_updated_at,
    captured_at,partial_reason,failure_code,content_type,content_encoding,original_size_bytes,
    stored_size_bytes,content_sha256,object_sha256
  FROM request_artifact;

INSERT INTO diagnostic_identity_copy_request_sensitive_content_summary(
    request_record_id,summary_payload
)
SELECT
    request_record_id,summary_payload
  FROM request_sensitive_content_summary;

INSERT INTO diagnostic_identity_copy_credit_transaction(
    id,user_id,kind,amount_picos,adjustment_operation_id,request_record_id,
    replenishment_cycle_id,created_at
)
SELECT
    id,user_id,kind,amount_picos,adjustment_operation_id,request_record_id,
    replenishment_cycle_id,created_at
  FROM credit_transaction;

CREATE TEMP TABLE diagnostic_identity_copy_guard (mismatch INTEGER NOT NULL CHECK (mismatch=0));
INSERT INTO temp.diagnostic_identity_copy_guard
SELECT EXISTS(SELECT * FROM request_record EXCEPT SELECT * FROM diagnostic_identity_copy_request_record)
    OR EXISTS(SELECT * FROM diagnostic_identity_copy_request_record EXCEPT SELECT * FROM request_record);
INSERT INTO temp.diagnostic_identity_copy_guard
SELECT EXISTS(SELECT * FROM request_record_data EXCEPT SELECT * FROM diagnostic_identity_copy_request_record_data)
    OR EXISTS(SELECT * FROM diagnostic_identity_copy_request_record_data EXCEPT SELECT * FROM request_record_data);
INSERT INTO temp.diagnostic_identity_copy_guard
SELECT EXISTS(SELECT * FROM request_record_tool EXCEPT SELECT * FROM diagnostic_identity_copy_request_record_tool)
    OR EXISTS(SELECT * FROM diagnostic_identity_copy_request_record_tool EXCEPT SELECT * FROM request_record_tool);
INSERT INTO temp.diagnostic_identity_copy_guard
SELECT EXISTS(SELECT * FROM request_artifact EXCEPT SELECT * FROM diagnostic_identity_copy_request_artifact)
    OR EXISTS(SELECT * FROM diagnostic_identity_copy_request_artifact EXCEPT SELECT * FROM request_artifact);
INSERT INTO temp.diagnostic_identity_copy_guard
SELECT EXISTS(SELECT * FROM request_sensitive_content_summary EXCEPT SELECT * FROM diagnostic_identity_copy_request_sensitive_content_summary)
    OR EXISTS(SELECT * FROM diagnostic_identity_copy_request_sensitive_content_summary EXCEPT SELECT * FROM request_sensitive_content_summary);
INSERT INTO temp.diagnostic_identity_copy_guard
SELECT EXISTS(SELECT * FROM credit_transaction EXCEPT SELECT * FROM diagnostic_identity_copy_credit_transaction)
    OR EXISTS(SELECT * FROM diagnostic_identity_copy_credit_transaction EXCEPT SELECT * FROM credit_transaction);

-- The old root may cascade into its dependent data row. The verified staging graph owns its own copy.
DROP TABLE credit_transaction;
DROP TABLE request_record_tool;
DROP TABLE request_artifact;
DROP TABLE request_sensitive_content_summary;
DROP TRIGGER trg_request_record_immutable_delete;
DROP TRIGGER trg_request_record_data_immutable_delete;
DROP TABLE request_record;
DROP TABLE request_record_data;

ALTER TABLE diagnostic_identity_copy_request_record RENAME TO request_record;
ALTER TABLE diagnostic_identity_copy_request_record_data RENAME TO request_record_data;
ALTER TABLE diagnostic_identity_copy_request_record_tool RENAME TO request_record_tool;
ALTER TABLE diagnostic_identity_copy_request_artifact RENAME TO request_artifact;
ALTER TABLE diagnostic_identity_copy_request_sensitive_content_summary RENAME TO request_sensitive_content_summary;
ALTER TABLE diagnostic_identity_copy_credit_transaction RENAME TO credit_transaction;

CREATE INDEX idx_credit_transaction_user_created ON credit_transaction(user_id,created_at,id);

CREATE INDEX idx_request_artifact_present ON request_artifact(request_record_id,artifact_kind) WHERE object_state='PRESENT';

CREATE INDEX idx_request_record_api_key_time ON request_record(api_key_id,received_at DESC,record_id DESC);

CREATE INDEX idx_request_record_data_pricing_adjustment ON request_record_data(pricing_adjustment_id) WHERE pricing_adjustment_id IS NOT NULL;

CREATE INDEX idx_request_record_data_pricing_issue ON request_record_data(request_record_id) WHERE (pricing_flags & 3)<>0;

CREATE INDEX idx_request_record_data_rate_card_version ON request_record_data(rate_card_version_id) WHERE rate_card_version_id IS NOT NULL;

CREATE INDEX idx_request_record_end_time ON request_record((received_at+total_duration_ms),record_id);

CREATE INDEX idx_request_record_logical_model_time ON request_record(logical_model_id,received_at DESC,record_id DESC);

CREATE INDEX idx_request_record_model_time ON request_record(model_id,received_at DESC,record_id DESC);

CREATE INDEX idx_request_record_provider_time ON request_record(provider_id,received_at DESC,record_id DESC);

CREATE INDEX idx_request_record_time ON request_record(received_at DESC,record_id DESC);

CREATE INDEX idx_request_record_tool_model ON request_record_tool(model_version_id,request_record_id,tool_ordinal);

CREATE INDEX idx_request_record_tool_pricing_adjustment ON request_record_tool(pricing_adjustment_id) WHERE pricing_adjustment_id IS NOT NULL;

CREATE INDEX idx_request_record_tool_pricing_issue ON request_record_tool(request_record_id) WHERE (pricing_flags & 3)<>0;

CREATE INDEX idx_request_record_tool_rate_card_version ON request_record_tool(rate_card_version_id) WHERE rate_card_version_id IS NOT NULL;

CREATE INDEX idx_request_record_user_time ON request_record(user_id,received_at DESC,record_id DESC);

CREATE INDEX request_record_data_request_transform ON request_record_data(request_transform_status,request_record_id);

CREATE INDEX request_record_data_response_transform ON request_record_data(response_transform_status,request_record_id);

CREATE INDEX request_record_source_time ON request_record(request_source,received_at DESC,record_id DESC);

CREATE UNIQUE INDEX uq_credit_transaction_adjustment ON credit_transaction(adjustment_operation_id) WHERE adjustment_operation_id IS NOT NULL;

CREATE UNIQUE INDEX uq_credit_transaction_cycle ON credit_transaction(replenishment_cycle_id) WHERE replenishment_cycle_id IS NOT NULL;

CREATE UNIQUE INDEX uq_credit_transaction_request ON credit_transaction(request_record_id) WHERE request_record_id IS NOT NULL;

CREATE UNIQUE INDEX uq_request_record_request_id ON request_record(request_id);

CREATE TRIGGER trg_credit_transaction_immutable_delete BEFORE DELETE ON credit_transaction BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_credit_transaction_immutable_update BEFORE UPDATE ON credit_transaction BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_credit_transaction_source_owner BEFORE INSERT ON credit_transaction WHEN (NEW.adjustment_operation_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM credit_adjustment_receipt r WHERE r.operation_id=NEW.adjustment_operation_id AND r.user_id=NEW.user_id AND ((NEW.kind='MANUAL_ADD' AND r.operation='ADD' AND NEW.amount_picos=r.requested_amount_picos) OR (NEW.kind='MANUAL_DEDUCT' AND r.operation='DEDUCT' AND NEW.amount_picos=-r.requested_amount_picos) OR (NEW.kind='MANUAL_SET' AND r.operation='SET_TO')))) OR (NEW.request_record_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM request_record r WHERE r.record_id=NEW.request_record_id AND r.user_id=NEW.user_id AND r.api_key_id IS NOT NULL)) OR (NEW.replenishment_cycle_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM credit_replenishment_cycle c WHERE c.id=NEW.replenishment_cycle_id AND c.user_id=NEW.user_id)) BEGIN SELECT RAISE(ABORT,'ledger source owner mismatch'); END;

CREATE TRIGGER trg_immutable_sensitive_summary_update BEFORE UPDATE ON request_sensitive_content_summary
BEGIN SELECT RAISE(ABORT, 'sensitive summary is immutable'); END;

CREATE TRIGGER trg_request_artifact_capture_immutable BEFORE UPDATE ON request_artifact WHEN NEW.request_record_id IS NOT OLD.request_record_id OR NEW.artifact_kind IS NOT OLD.artifact_kind OR NEW.storage_backend IS NOT OLD.storage_backend OR NEW.captured_at IS NOT OLD.captured_at OR NEW.partial_reason IS NOT OLD.partial_reason OR NEW.failure_code IS NOT OLD.failure_code OR NEW.content_type IS NOT OLD.content_type OR NEW.content_encoding IS NOT OLD.content_encoding OR NEW.original_size_bytes IS NOT OLD.original_size_bytes OR NEW.stored_size_bytes IS NOT OLD.stored_size_bytes OR NEW.content_sha256 IS NOT OLD.content_sha256 OR NEW.object_sha256 IS NOT OLD.object_sha256 BEGIN SELECT RAISE(ABORT,'identity or capture is immutable'); END;

CREATE TRIGGER trg_request_artifact_state_time BEFORE UPDATE ON request_artifact WHEN (NEW.object_state IS OLD.object_state AND NEW.object_state_updated_at IS NOT OLD.object_state_updated_at) OR (NEW.object_state IS NOT OLD.object_state AND NEW.object_state_updated_at<OLD.object_state_updated_at) BEGIN SELECT RAISE(ABORT,'artifact state time mismatch'); END;

CREATE TRIGGER trg_request_record_data_immutable_delete BEFORE DELETE ON request_record_data BEGIN SELECT RAISE(ABORT,'V24 fact is immutable'); END;

CREATE TRIGGER trg_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'V24 fact is immutable'); END;

CREATE TRIGGER trg_request_record_immutable_delete BEFORE DELETE ON request_record BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_request_record_immutable_update BEFORE UPDATE ON request_record BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_request_record_tool_immutable_delete BEFORE DELETE ON request_record_tool BEGIN SELECT RAISE(ABORT,'V24 fact is immutable'); END;

CREATE TRIGGER trg_request_record_tool_immutable_update BEFORE UPDATE ON request_record_tool BEGIN SELECT RAISE(ABORT,'V24 fact is immutable'); END;

CREATE TRIGGER trg_request_record_tool_owner BEFORE INSERT ON request_record_tool WHEN (NEW.model_version_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM request_record r JOIN model_version v ON v.id=NEW.model_version_id AND v.provider_id=r.provider_id WHERE r.record_id=NEW.request_record_id)) OR (NEW.wallet_amount_picos>0 AND NOT EXISTS(SELECT 1 FROM request_record_data d WHERE d.request_record_id=NEW.request_record_id AND d.wallet_currency_code IS NOT NULL)) BEGIN SELECT RAISE(ABORT,'tool owner mismatch'); END;

CREATE TRIGGER trg_sensitive_summary_matches_record BEFORE INSERT ON request_sensitive_content_summary
WHEN NOT EXISTS (
    SELECT 1 FROM request_record r WHERE r.record_id = NEW.request_record_id
    AND r.api_key_id IS NOT NULL
    AND r.request_id = json_extract(NEW.summary_payload, '$.request_id')
    AND r.user_id = json_extract(NEW.summary_payload, '$.user_id')
)
BEGIN SELECT RAISE(ABORT, 'sensitive summary does not match request ownership'); END;

INSERT INTO temp.diagnostic_identity_copy_guard
SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_check)
    OR EXISTS(SELECT 1 FROM main.sqlite_schema WHERE instr(sql, 'diagnostic_identity_copy_') > 0);
DROP TABLE temp.diagnostic_identity_copy_guard;

-- Retire the diagnostic consumer setting.
CREATE TABLE diagnostic_setting_upgrade (
    setting_key TEXT PRIMARY KEY NOT NULL CHECK (setting_key IN ('user.max_keys_per_user','user.default_group_id','fx.automatic_enabled')),
    value_json TEXT NOT NULL CHECK (length(value_json) <= 128 AND json_valid(value_json)),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
    CHECK (CASE WHEN json_valid(value_json) THEN ((setting_key='fx.automatic_enabled' AND json_type(value_json) IN ('true','false')) OR (setting_key='user.max_keys_per_user' AND json_type(value_json)='integer' AND json_extract(value_json,'$') BETWEEN 1 AND 2147483647) OR (setting_key='user.default_group_id' AND (json_type(value_json)='null' OR (json_type(value_json)='integer' AND json_extract(value_json,'$') BETWEEN 1 AND 9223372036854775807)))) ELSE 0 END),
    CHECK (revision IS NULL OR typeof(revision)='integer'),
    CHECK (updated_at IS NULL OR typeof(updated_at)='integer')
);

INSERT INTO diagnostic_setting_upgrade (setting_key,value_json,revision,updated_at)
SELECT setting_key,value_json,revision,updated_at FROM system_setting
WHERE setting_key <> 'diagnostic.consumer_key_id';

DROP TABLE system_setting;
ALTER TABLE diagnostic_setting_upgrade RENAME TO system_setting;
