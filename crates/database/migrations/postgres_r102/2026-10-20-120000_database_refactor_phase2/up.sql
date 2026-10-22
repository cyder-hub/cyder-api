-- Source28→29. The synchronous runner owns locks, preparation and the transaction.

CREATE FUNCTION phase2_setting_valid(key TEXT,value TEXT) RETURNS BOOLEAN LANGUAGE plpgsql IMMUTABLE STRICT AS $phase2$
DECLARE node JSONB; amount NUMERIC;
BEGIN
 node:=value::JSONB;
 IF key='fx.automatic_enabled' THEN RETURN jsonb_typeof(node)='boolean'; END IF;
 IF key='user.default_group_id' AND jsonb_typeof(node)='null' THEN RETURN TRUE; END IF;
 IF jsonb_typeof(node)<>'number' OR node::TEXT !~ '^-?[0-9]+$' THEN RETURN FALSE; END IF;
 amount:=(node::TEXT)::NUMERIC;
 RETURN CASE key WHEN 'user.max_keys_per_user' THEN amount BETWEEN 1 AND 2147483647
 WHEN 'user.default_group_id' THEN amount BETWEEN 1 AND 9223372036854775807 ELSE FALSE END;
EXCEPTION WHEN invalid_text_representation OR numeric_value_out_of_range THEN RETURN FALSE;
END
$phase2$;

CREATE FUNCTION phase2_date_valid(value TEXT) RETURNS BOOLEAN LANGUAGE plpgsql IMMUTABLE STRICT AS $phase2$
BEGIN
 RETURN length(value)=10 AND value ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$' AND to_char(value::DATE,'YYYY-MM-DD')=value;
EXCEPTION WHEN invalid_datetime_format OR datetime_field_overflow THEN RETURN FALSE;
END
$phase2$;

CREATE FUNCTION phase2_reject_fact_mutation() RETURNS trigger LANGUAGE plpgsql  AS $phase2$
BEGIN RAISE EXCEPTION 'phase2 fact is immutable'; END
$phase2$;

CREATE FUNCTION phase2_wallet_identity() RETURNS trigger LANGUAGE plpgsql  AS $phase2$
BEGIN IF NEW.user_id IS DISTINCT FROM OLD.user_id OR NEW.currency_code IS DISTINCT FROM OLD.currency_code THEN RAISE EXCEPTION 'phase2 wallet identity is immutable'; END IF; RETURN NEW; END
$phase2$;

CREATE FUNCTION phase2_plan_identity() RETURNS trigger LANGUAGE plpgsql  AS $phase2$
BEGIN IF NEW.user_id IS DISTINCT FROM OLD.user_id OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN RAISE EXCEPTION 'phase2 plan identity is immutable'; END IF; RETURN NEW; END
$phase2$;

CREATE FUNCTION phase2_artifact_mutation() RETURNS trigger LANGUAGE plpgsql  AS $phase2$
BEGIN IF NEW.request_record_id IS DISTINCT FROM OLD.request_record_id OR NEW.artifact_kind IS DISTINCT FROM OLD.artifact_kind OR NEW.storage_backend IS DISTINCT FROM OLD.storage_backend OR NEW.captured_at IS DISTINCT FROM OLD.captured_at OR NEW.partial_reason IS DISTINCT FROM OLD.partial_reason OR NEW.failure_code IS DISTINCT FROM OLD.failure_code OR NEW.content_type IS DISTINCT FROM OLD.content_type OR NEW.content_encoding IS DISTINCT FROM OLD.content_encoding OR NEW.original_size_bytes IS DISTINCT FROM OLD.original_size_bytes OR NEW.stored_size_bytes IS DISTINCT FROM OLD.stored_size_bytes OR NEW.content_sha256 IS DISTINCT FROM OLD.content_sha256 OR NEW.object_sha256 IS DISTINCT FROM OLD.object_sha256 THEN RAISE EXCEPTION 'phase2 capture fact is immutable'; END IF; IF (NEW.object_state IS NOT DISTINCT FROM OLD.object_state AND NEW.object_state_updated_at IS DISTINCT FROM OLD.object_state_updated_at) OR (NEW.object_state IS DISTINCT FROM OLD.object_state AND NEW.object_state_updated_at<OLD.object_state_updated_at) THEN RAISE EXCEPTION 'phase2 artifact state time mismatch'; END IF; RETURN NEW; END
$phase2$;

CREATE FUNCTION phase2_ledger_source_owner() RETURNS trigger LANGUAGE plpgsql  AS $phase2$
BEGIN
 IF (NEW.adjustment_operation_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM credit_adjustment_receipt r WHERE r.operation_id=NEW.adjustment_operation_id AND r.user_id=NEW.user_id AND ((NEW.kind='MANUAL_ADD' AND r.operation='ADD' AND NEW.amount_picos=r.requested_amount_picos) OR (NEW.kind='MANUAL_DEDUCT' AND r.operation='DEDUCT' AND NEW.amount_picos=-r.requested_amount_picos) OR (NEW.kind='MANUAL_SET' AND r.operation='SET_TO'))))
 OR (NEW.request_record_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM request_record r WHERE r.record_id=NEW.request_record_id AND r.user_id=NEW.user_id))
 OR (NEW.replenishment_cycle_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM credit_replenishment_cycle c WHERE c.id=NEW.replenishment_cycle_id AND c.user_id=NEW.user_id)) THEN RAISE EXCEPTION 'phase2 ledger source owner mismatch'; END IF;
 RETURN NEW;
END
$phase2$;

CREATE FUNCTION phase2_tool_provider() RETURNS trigger LANGUAGE plpgsql  AS $phase2$
BEGIN IF NOT EXISTS(SELECT 1 FROM request_record r JOIN model_version v ON v.id=NEW.tool_model_version_id AND v.provider_id=r.provider_id WHERE r.record_id=NEW.request_record_id) THEN RAISE EXCEPTION 'phase2 tool provider mismatch'; END IF; RETURN NEW; END
$phase2$;

ALTER TABLE api_key DROP CONSTRAINT "api_key_user_id_fkey";

ALTER TABLE api_key_credential DROP CONSTRAINT "api_key_credential_api_key_id_fkey";

ALTER TABLE cost_component DROP CONSTRAINT "cost_component_request_record_id_component_ordinal_fkey";

ALTER TABLE cost_component_schedule_ref DROP CONSTRAINT "cost_component_schedule_ref_rate_card_version_id_schedule__fkey";

ALTER TABLE cost_component_schedule_ref DROP CONSTRAINT "cost_component_schedule_ref_request_record_id_component_or_fkey";

ALTER TABLE cost_component_schedule_ref DROP CONSTRAINT "cost_component_schedule_ref_schedule_id_schedule_version_i_fkey";

ALTER TABLE cost_fact DROP CONSTRAINT "cost_fact_request_record_id_fkey";

ALTER TABLE cost_issue DROP CONSTRAINT "cost_issue_request_record_id_component_ordinal_fkey";

ALTER TABLE cost_line DROP CONSTRAINT "cost_line_request_record_id_component_ordinal_fkey";

ALTER TABLE cost_usd_component DROP CONSTRAINT "cost_usd_component_kind_fkey";

ALTER TABLE cost_usd_fact DROP CONSTRAINT "cost_usd_fact_request_record_id_fkey";

ALTER TABLE credit_account DROP CONSTRAINT "credit_account_user_id_fkey";

ALTER TABLE credit_adjustment_receipt DROP CONSTRAINT "credit_adjustment_receipt_credit_account_id_fkey";

ALTER TABLE credit_balance_projection DROP CONSTRAINT "credit_balance_projection_credit_account_id_fkey";

ALTER TABLE credit_replenishment_cycle DROP CONSTRAINT "credit_replenishment_cycle_credit_account_id_fkey";

ALTER TABLE credit_replenishment_cycle DROP CONSTRAINT "credit_replenishment_cycle_plan_version_id_fkey";

ALTER TABLE credit_replenishment_plan DROP CONSTRAINT "credit_replenishment_plan_credit_account_id_fkey";

ALTER TABLE credit_replenishment_plan_version DROP CONSTRAINT "credit_replenishment_plan_version_plan_id_fkey";

ALTER TABLE credit_settlement DROP CONSTRAINT "credit_settlement_credit_account_id_fkey";

ALTER TABLE credit_settlement DROP CONSTRAINT "credit_settlement_request_record_id_fkey";

ALTER TABLE credit_settlement_component DROP CONSTRAINT "credit_settlement_component_request_record_id_component_or_fkey";

ALTER TABLE credit_settlement_component DROP CONSTRAINT "credit_settlement_component_request_record_id_fkey";

ALTER TABLE credit_transaction DROP CONSTRAINT "credit_transaction_credit_account_id_fkey";

ALTER TABLE credit_transaction DROP CONSTRAINT "credit_transaction_request_record_id_fkey";

ALTER TABLE diagnostic_settings DROP CONSTRAINT "diagnostic_settings_default_api_key_id_fkey";

ALTER TABLE fx_rate_fact DROP CONSTRAINT "fx_rate_fact_observation_id_fkey";

ALTER TABLE logical_model DROP CONSTRAINT "fk_logical_current_version";

ALTER TABLE logical_model_version DROP CONSTRAINT "logical_model_version_logical_model_id_fkey";

ALTER TABLE logical_model_version DROP CONSTRAINT "logical_model_version_target_model_id_fkey";

ALTER TABLE logical_model_version_capability DROP CONSTRAINT "logical_model_version_capability_logical_model_version_id_fkey";

ALTER TABLE model DROP CONSTRAINT "fk_model_current_version";

ALTER TABLE model DROP CONSTRAINT "model_provider_id_fkey";

ALTER TABLE model_billing_profile DROP CONSTRAINT "fk_billing_profile_current_version";

ALTER TABLE model_billing_profile DROP CONSTRAINT "model_billing_profile_model_id_fkey";

ALTER TABLE model_billing_profile_version DROP CONSTRAINT "model_billing_profile_version_model_id_profile_id_fkey";

ALTER TABLE model_billing_profile_version DROP CONSTRAINT "model_billing_profile_version_rate_card_id_fkey";

ALTER TABLE model_version DROP CONSTRAINT "model_version_provider_id_default_image_tool_model_id_fkey";

ALTER TABLE model_version DROP CONSTRAINT "model_version_provider_id_model_id_fkey";

ALTER TABLE model_version_capability DROP CONSTRAINT "model_version_capability_model_version_id_fkey";

ALTER TABLE operation_audit DROP CONSTRAINT "operation_audit_first_stage";

ALTER TABLE operation_audit DROP CONSTRAINT "operation_audit_parent_operation_id_fkey";

ALTER TABLE operation_audit_stage DROP CONSTRAINT "operation_audit_stage_operation_id_fkey";

ALTER TABLE operations_event_stage DROP CONSTRAINT "operations_event_stage_event_id_fkey";

ALTER TABLE operations_notification_admission DROP CONSTRAINT "operations_notification_admission_event_id_fkey";

ALTER TABLE operations_notification_attempt DROP CONSTRAINT "operations_notification_attempt_notification_id_fkey";

ALTER TABLE operations_notification_outbox DROP CONSTRAINT "operations_notification_outbox_event_id_fkey";

ALTER TABLE operations_notification_outbox DROP CONSTRAINT "operations_notification_outbox_id_fkey";

ALTER TABLE pricing_adjustment DROP CONSTRAINT "pricing_adjustment_model_id_fkey";

ALTER TABLE pricing_schedule_version DROP CONSTRAINT "pricing_schedule_version_schedule_id_fkey";

ALTER TABLE provider DROP CONSTRAINT "provider_id_current_version_id_fkey";

ALTER TABLE provider_credential DROP CONSTRAINT "provider_credential_provider_id_fkey";

ALTER TABLE provider_version DROP CONSTRAINT "provider_version_provider_id_fkey";

ALTER TABLE rate_card_version DROP CONSTRAINT "rate_card_version_rate_card_id_fkey";

ALTER TABLE rate_card_version DROP CONSTRAINT "rate_card_version_schedule_id_fkey";

ALTER TABLE request_artifact DROP CONSTRAINT "request_artifact_request_record_id_fkey";

ALTER TABLE request_channel_api_snapshot DROP CONSTRAINT "request_channel_api_snapshot_provider_id_provider_credenti_fkey";

ALTER TABLE request_channel_api_snapshot DROP CONSTRAINT "request_channel_api_snapshot_provider_id_provider_version__fkey";

ALTER TABLE request_channel_api_snapshot DROP CONSTRAINT "request_channel_api_snapshot_request_record_id_fkey";

ALTER TABLE request_diagnostic DROP CONSTRAINT "request_diagnostic_request_record_id_fkey";

ALTER TABLE request_diagnostic_context DROP CONSTRAINT "request_diagnostic_context_model_id_model_version_id_fkey";

ALTER TABLE request_diagnostic_context DROP CONSTRAINT "request_diagnostic_context_provider_id_provider_credential_fkey";

ALTER TABLE request_diagnostic_context DROP CONSTRAINT "request_diagnostic_context_provider_id_provider_version_id_fkey";

ALTER TABLE request_diagnostic_context DROP CONSTRAINT "request_diagnostic_context_request_record_id_fkey";

ALTER TABLE request_execution_component DROP CONSTRAINT "request_execution_component_billing_profile_id_billing_pro_fkey";

ALTER TABLE request_execution_component DROP CONSTRAINT "request_execution_component_model_id_model_version_id_fkey";

ALTER TABLE request_execution_component DROP CONSTRAINT "request_execution_component_request_record_id_fkey";

ALTER TABLE request_image_result DROP CONSTRAINT "request_image_result_request_record_id_component_ordinal_fkey";

ALTER TABLE request_image_spec DROP CONSTRAINT "request_image_spec_request_record_id_component_ordinal_res_fkey";

ALTER TABLE request_patch_variant DROP CONSTRAINT "request_patch_variant_id_current_version_id_fkey";

ALTER TABLE request_patch_variant DROP CONSTRAINT "request_patch_variant_provider_id_fkey";

ALTER TABLE request_patch_variant DROP CONSTRAINT "request_patch_variant_provider_id_model_id_fkey";

ALTER TABLE request_patch_variant_version DROP CONSTRAINT "request_patch_variant_version_variant_id_fkey";

ALTER TABLE request_record DROP CONSTRAINT "request_record_api_key_id_api_key_credential_id_fkey";

ALTER TABLE request_record DROP CONSTRAINT "request_record_api_key_id_user_id_fkey";

ALTER TABLE request_record DROP CONSTRAINT "request_record_logical_model_id_logical_model_version_id_fkey";

ALTER TABLE request_record DROP CONSTRAINT "request_record_user_id_fkey";

ALTER TABLE request_record DROP CONSTRAINT "request_record_user_id_username_snapshot_fkey";

ALTER TABLE request_record_detail DROP CONSTRAINT "request_record_detail_request_record_id_fkey";

ALTER TABLE request_sensitive_content_summary DROP CONSTRAINT "request_sensitive_content_summary_request_record_id_fkey";

ALTER TABLE request_transform_issue_projection DROP CONSTRAINT "request_transform_issue_projection_request_record_id_fkey";

ALTER TABLE request_transform_segment_projection DROP CONSTRAINT "request_transform_segment_projection_request_record_id_fkey";

ALTER TABLE request_usage_fact DROP CONSTRAINT "request_usage_fact_request_record_id_fkey";

ALTER TABLE request_usage_quantity DROP CONSTRAINT "request_usage_quantity_request_record_id_component_ordinal_fkey";

ALTER TABLE user_admission_policy DROP CONSTRAINT "user_admission_policy_user_id_fkey";

ALTER TABLE user_auth_session DROP CONSTRAINT "user_auth_session_user_id_fkey";

ALTER TABLE user_group_member DROP CONSTRAINT "user_group_member_group_id_fkey";

ALTER TABLE user_group_member DROP CONSTRAINT "user_group_member_user_id_fkey";

ALTER TABLE user_group_model_rule DROP CONSTRAINT "user_group_model_rule_group_id_fkey";

ALTER TABLE user_group_model_rule DROP CONSTRAINT "user_group_model_rule_logical_model_id_fkey";

ALTER TABLE user_group_model_rule DROP CONSTRAINT "user_group_model_rule_model_id_fkey";

ALTER TABLE user_group_model_rule DROP CONSTRAINT "user_group_model_rule_provider_id_fkey";

ALTER TABLE user_sensitive_content_policy DROP CONSTRAINT "user_sensitive_content_policy_user_id_fkey";

ALTER TABLE user_totp DROP CONSTRAINT "user_totp_user_id_fkey";

ALTER TABLE user_totp_recovery_code DROP CONSTRAINT "user_totp_recovery_code_user_id_fkey";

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
    user_id BIGINT NOT NULL,
    currency_code TEXT NOT NULL,
    available_amount_picos BIGINT NOT NULL,
    consumed_amount_picos BIGINT NOT NULL,
    unknown_exposure_count BIGINT NOT NULL,
    revision BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY(user_id),
    CHECK(user_id>0),
    CHECK(consumed_amount_picos>=0),
    CHECK(unknown_exposure_count>=0),
    CHECK(revision>=0),
    CHECK(updated_at>=0),
    CHECK(currency_code IN ('USD','CNY'))
);

CREATE TABLE credit_adjustment_receipt (
    operation_id TEXT NOT NULL,
    user_id BIGINT NOT NULL,
    operation TEXT NOT NULL,
    requested_amount_picos BIGINT NOT NULL,
    resulting_available_amount_picos BIGINT NOT NULL,
    balance_revision BIGINT NOT NULL,
    reason TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY(operation_id),
    CHECK(user_id>0),
    CHECK(requested_amount_picos>=0),
    CHECK(balance_revision>=0),
    CHECK(created_at>=0),
    CHECK(operation IN ('ADD','DEDUCT','SET_TO')),
    CHECK(length(operation_id)=36 AND operation_id=lower(operation_id) AND substr(operation_id,9,1)='-' AND substr(operation_id,14,1)='-' AND substr(operation_id,19,1)='-' AND substr(operation_id,24,1)='-' AND length(replace(operation_id,'-',''))=32 AND replace(operation_id,'-','') !~ '[^0-9a-f]'),
    CHECK((operation IN ('ADD','DEDUCT') AND requested_amount_picos>0) OR (operation='SET_TO' AND requested_amount_picos>=0)),
    CHECK(length(reason) BETWEEN 1 AND 500 AND reason=trim(reason) AND TRUE)
);

CREATE TABLE credit_replenishment_cycle (
    id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    plan_version_id BIGINT NOT NULL,
    local_cycle_key TEXT NOT NULL,
    balance_before_picos BIGINT NOT NULL,
    execution_reason TEXT NOT NULL,
    executed_at BIGINT NOT NULL,
    PRIMARY KEY(id),
    CHECK(id>0),
    CHECK(user_id>0),
    CHECK(plan_version_id>0),
    CHECK(executed_at>=0),
    CHECK(execution_reason IN ('SCHEDULED','PLAN_ENABLED','USER_ENABLED')),
    CHECK(local_cycle_key IS NULL OR ((local_cycle_key ~ '^DAILY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$' OR local_cycle_key ~ '^WEEKLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$' OR local_cycle_key ~ '^MONTHLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$')))
);

CREATE TABLE credit_replenishment_plan (
    user_id BIGINT NOT NULL,
    current_version_id BIGINT NOT NULL,
    revision BIGINT NOT NULL,
    enabled BOOLEAN NOT NULL,
    last_processed_cycle_key TEXT,
    next_scheduled_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY(user_id),
    CHECK(user_id>0),
    CHECK(current_version_id>0),
    CHECK(revision>=0),
    CHECK(next_scheduled_at>=0),
    CHECK(created_at>=0),
    CHECK(updated_at>=0),
    CHECK(enabled OR next_scheduled_at IS NULL),
    CHECK(updated_at>=created_at),
    CHECK(last_processed_cycle_key IS NULL OR ((last_processed_cycle_key ~ '^DAILY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$' OR last_processed_cycle_key ~ '^WEEKLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$' OR last_processed_cycle_key ~ '^MONTHLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$')))
);

CREATE TABLE credit_replenishment_plan_version (
    id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    mode TEXT NOT NULL,
    amount_picos BIGINT NOT NULL,
    cap_amount_picos BIGINT,
    interval_kind TEXT NOT NULL,
    timezone TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY(id),
    CHECK(id>0),
    CHECK(user_id>0),
    CHECK(amount_picos>0),
    CHECK(cap_amount_picos>=0),
    CHECK(created_at>=0),
    CHECK(mode IN ('FIXED_GRANT','TOP_UP_TO')),
    CHECK(interval_kind IN ('DAILY','WEEKLY','MONTHLY')),
    CHECK((mode='FIXED_GRANT' AND (cap_amount_picos IS NULL OR cap_amount_picos>0)) OR (mode='TOP_UP_TO' AND cap_amount_picos IS NULL)),
    CHECK(length(timezone) BETWEEN 1 AND 128)
);

CREATE TABLE credit_transaction (
    id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    kind TEXT NOT NULL,
    amount_picos BIGINT NOT NULL,
    adjustment_operation_id TEXT,
    request_record_id BIGINT,
    replenishment_cycle_id BIGINT,
    created_at BIGINT NOT NULL,
    PRIMARY KEY(id),
    CHECK(id>0),
    CHECK(user_id>0),
    CHECK(request_record_id>0),
    CHECK(replenishment_cycle_id>=0),
    CHECK(created_at>=0),
    CHECK(kind IN ('OPENING_GRANT','PERIODIC_GRANT','MANUAL_ADD','MANUAL_DEDUCT','MANUAL_SET','COST_DEBIT')),
    CHECK((kind='OPENING_GRANT' AND amount_picos>0 AND adjustment_operation_id IS NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='PERIODIC_GRANT' AND amount_picos>0 AND adjustment_operation_id IS NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NOT NULL) OR (kind='MANUAL_ADD' AND amount_picos>0 AND adjustment_operation_id IS NOT NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='MANUAL_DEDUCT' AND amount_picos<0 AND adjustment_operation_id IS NOT NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='MANUAL_SET' AND amount_picos<>0 AND adjustment_operation_id IS NOT NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='COST_DEBIT' AND amount_picos<0 AND adjustment_operation_id IS NULL AND request_record_id IS NOT NULL AND replenishment_cycle_id IS NULL))
);

CREATE TABLE fx_rate_fact (
    id BIGINT NOT NULL,
    base_currency TEXT NOT NULL,
    quote_currency TEXT NOT NULL,
    rate_numerator BIGINT NOT NULL,
    rate_denominator BIGINT NOT NULL,
    source TEXT NOT NULL,
    provider_date TEXT,
    manual_reason TEXT,
    effective_at BIGINT NOT NULL,
    PRIMARY KEY(id),
    CHECK(id>0),
    CHECK(rate_numerator>0),
    CHECK(rate_denominator>0),
    CHECK(effective_at>=0),
    CHECK(base_currency='USD' AND quote_currency='CNY'),
    CHECK((source='ECB' AND provider_date IS NOT NULL AND manual_reason IS NULL) OR (source='MANUAL' AND provider_date IS NULL)),
    CHECK(provider_date IS NULL OR phase2_date_valid(provider_date)),
    CHECK(manual_reason IS NULL OR (length(manual_reason) BETWEEN 1 AND 500 AND manual_reason=trim(manual_reason) AND TRUE))
);

CREATE TABLE request_artifact (
    request_record_id BIGINT NOT NULL,
    artifact_kind TEXT NOT NULL,
    storage_backend TEXT,
    object_state TEXT NOT NULL,
    object_state_updated_at BIGINT NOT NULL,
    captured_at BIGINT NOT NULL,
    partial_reason TEXT,
    failure_code TEXT,
    content_type TEXT NOT NULL,
    content_encoding TEXT NOT NULL,
    original_size_bytes BIGINT,
    stored_size_bytes BIGINT,
    content_sha256 TEXT,
    object_sha256 TEXT,
    PRIMARY KEY(request_record_id,artifact_kind),
    CHECK(request_record_id>0),
    CHECK(object_state_updated_at>=0),
    CHECK(captured_at>=0),
    CHECK(original_size_bytes>=0),
    CHECK(stored_size_bytes>=0),
    CHECK(artifact_kind IN ('DOWNSTREAM_REQUEST','UPSTREAM_REQUEST','UPSTREAM_RESPONSE','DOWNSTREAM_RESPONSE')),
    CHECK(storage_backend IN ('LOCAL','S3')),
    CHECK(object_state IN ('PRESENT','NOT_CREATED','MISSING','CORRUPT')),
    CHECK(content_type IN ('JSON','TEXT','BINARY','UNKNOWN')),
    CHECK(content_encoding IN ('IDENTITY','GZIP','OTHER')),
    CHECK(partial_reason IN ('EXECUTION_INTERRUPTED','CLIENT_CANCELLED','TIMEOUT','BODY_LIMIT_EXCEEDED','CAPTURE_CAPACITY_EXHAUSTED','CAPTURE_STORAGE_INTERRUPTED','SHUTDOWN_INTERRUPTED')),
    CHECK(failure_code IN ('BODY_READ_FAILED','BODY_DECODE_FAILED','BODY_LIMIT_EXCEEDED','BODY_BUILD_FAILED','ITEM_CAPACITY_EXHAUSTED','BYTE_CAPACITY_EXHAUSTED','DISK_RESERVE_EXHAUSTED','WRITER_UNAVAILABLE','COMPRESSION_FAILED','OBJECT_WRITE_FAILED','OBJECT_FINALIZE_FAILED','OBJECT_CONFLICT','COMPLETION_TIMEOUT','SHUTDOWN_INTERRUPTED')),
    CHECK(content_sha256 IS NULL OR (length(content_sha256)=64 AND content_sha256 !~ '[^0-9a-f]')),
    CHECK(object_sha256 IS NULL OR (length(object_sha256)=64 AND object_sha256 !~ '[^0-9a-f]')),
    CHECK(object_state_updated_at>=captured_at),
    CHECK((failure_code IS NOT NULL AND partial_reason IS NULL AND object_state='NOT_CREATED' AND storage_backend IS NULL AND stored_size_bytes IS NULL AND content_sha256 IS NULL AND object_sha256 IS NULL) OR (failure_code IS NULL AND object_state IN ('PRESENT','MISSING','CORRUPT') AND storage_backend IS NOT NULL AND original_size_bytes IS NOT NULL AND stored_size_bytes IS NOT NULL AND content_sha256 IS NOT NULL AND object_sha256 IS NOT NULL))
);

CREATE TABLE request_record (
    record_id BIGINT NOT NULL,
    request_id TEXT NOT NULL,
    client_request_id TEXT,
    user_id BIGINT NOT NULL,
    api_key_id BIGINT NOT NULL,
    api_key_credential_id BIGINT NOT NULL,
    logical_model_id BIGINT,
    logical_model_version_id BIGINT,
    model_id BIGINT,
    model_version_id BIGINT,
    provider_id BIGINT,
    provider_version_id BIGINT,
    provider_credential_id BIGINT,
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
    upstream_http_status BIGINT,
    received_at BIGINT NOT NULL,
    persisted_at BIGINT NOT NULL,
    total_duration_ms BIGINT NOT NULL,
    PRIMARY KEY(record_id),
    CHECK(record_id>0),
    CHECK(user_id>0),
    CHECK(api_key_id>0),
    CHECK(api_key_credential_id>0),
    CHECK(logical_model_id>0),
    CHECK(logical_model_version_id>0),
    CHECK(model_id>0),
    CHECK(model_version_id>0),
    CHECK(provider_id>0),
    CHECK(provider_version_id>0),
    CHECK(provider_credential_id>0),
    CHECK(upstream_http_status>=0),
    CHECK(received_at>=0),
    CHECK(persisted_at>=0),
    CHECK(total_duration_ms>=0),
    CHECK(operation IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS')),
    CHECK(downstream_protocol IN ('OPENAI','RESPONSES','ANTHROPIC','GEMINI')),
    CHECK(status IN ('SUCCESS','ERROR','CANCELLED')),
    CHECK(visibility IN ('not_visible','headers_committed','body_started','unknown')),
    CHECK(upstream_outcome IN ('NOT_DISPATCHED','SUCCEEDED','FAILED','INDETERMINATE')),
    CHECK(actual_response_mode IN ('NOT_FORMED','NON_STREAMING','STREAMING')),
    CHECK(length(request_id)=36 AND request_id=lower(request_id) AND substr(request_id,9,1)='-' AND substr(request_id,14,1)='-' AND substr(request_id,19,1)='-' AND substr(request_id,24,1)='-' AND length(replace(request_id,'-',''))=32 AND replace(request_id,'-','') !~ '[^0-9a-f]'),
    CHECK((logical_model_id IS NULL)=(logical_model_version_id IS NULL)),
    CHECK((model_id IS NULL)=(model_version_id IS NULL)),
    CHECK((provider_id IS NULL)=(provider_version_id IS NULL)),
    CHECK((model_id IS NULL AND provider_credential_id IS NULL AND api_id IS NULL) OR provider_id IS NOT NULL),
    CHECK(upstream_http_status IS NULL OR upstream_http_status BETWEEN 100 AND 599),
    CHECK(api_id IS NULL OR length(api_id) BETWEEN 1 AND 64)
);

CREATE TABLE request_record_data (
    request_record_id BIGINT NOT NULL,
    record_format_version BIGINT NOT NULL,
    upstream_request_sent_after_ms BIGINT,
    first_response_body_after_ms BIGINT,
    first_token_after_ms BIGINT,
    usage_status TEXT,
    known_token_lower_bound BIGINT,
    known_input_tokens BIGINT,
    known_cache_read_input_tokens BIGINT,
    known_output_tokens BIGINT,
    known_input_images BIGINT,
    known_output_images BIGINT,
    primary_output_tokens BIGINT,
    pricing_currency_code TEXT,
    wallet_currency_code TEXT,
    pricing_amount_picos BIGINT,
    cost_amount_picos BIGINT,
    wallet_amount_picos BIGINT NOT NULL,
    pricing_usd_amount_picos BIGINT,
    cost_usd_amount_picos BIGINT,
    wallet_usd_amount_picos BIGINT,
    pricing_status TEXT NOT NULL,
    cost_status TEXT NOT NULL,
    wallet_settlement_status TEXT NOT NULL,
    has_pricing_adjustment BOOLEAN NOT NULL,
    primary_pricing_issue_flags BIGINT NOT NULL,
    detail_json TEXT NOT NULL,
    billing_json TEXT NOT NULL,
    PRIMARY KEY(request_record_id),
    CHECK(request_record_id>0),
    CHECK(record_format_version>=0),
    CHECK(upstream_request_sent_after_ms>=0),
    CHECK(first_response_body_after_ms>=0),
    CHECK(first_token_after_ms>=0),
    CHECK(known_token_lower_bound>=0),
    CHECK(known_input_tokens>=0),
    CHECK(known_cache_read_input_tokens>=0),
    CHECK(known_output_tokens>=0),
    CHECK(known_input_images>=0),
    CHECK(known_output_images>=0),
    CHECK(primary_output_tokens>=0),
    CHECK(pricing_amount_picos>=0),
    CHECK(cost_amount_picos>=0),
    CHECK(wallet_amount_picos>=0),
    CHECK(pricing_usd_amount_picos>=0),
    CHECK(cost_usd_amount_picos>=0),
    CHECK(wallet_usd_amount_picos>=0),
    CHECK(primary_pricing_issue_flags>=0),
    CHECK(usage_status IN ('FINAL_COMPLETE','FINAL_PARTIAL','NON_FINAL')),
    CHECK(pricing_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    CHECK(cost_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    CHECK(wallet_settlement_status IN ('NOT_REQUIRED','SETTLED','PARTIALLY_SETTLED','UNSETTLED')),
    CHECK(record_format_version=22),
    CHECK(primary_pricing_issue_flags BETWEEN 0 AND 3),
    CHECK(pricing_currency_code IN ('USD','CNY')),
    CHECK(wallet_currency_code IN ('USD','CNY')),
    CHECK(octet_length(detail_json) BETWEEN 2 AND 33554432 AND CASE WHEN phase1_json_valid(detail_json) THEN phase1_json_type(detail_json)='object' ELSE FALSE END),
    CHECK(octet_length(billing_json) BETWEEN 2 AND 33554432 AND CASE WHEN phase1_json_valid(billing_json) THEN phase1_json_type(billing_json)='object' ELSE FALSE END),
    CHECK((pricing_status IN ('RATED','PARTIALLY_RATED') AND pricing_amount_picos IS NOT NULL) OR (pricing_status='NOT_BILLABLE' AND pricing_amount_picos IS NOT NULL AND pricing_amount_picos=0) OR (pricing_status IN ('UNRATED','RATING_FAILED') AND pricing_amount_picos IS NULL)),
    CHECK((cost_status IN ('RATED','PARTIALLY_RATED') AND cost_amount_picos IS NOT NULL) OR (cost_status='NOT_BILLABLE' AND cost_amount_picos IS NOT NULL AND cost_amount_picos=0) OR (cost_status IN ('UNRATED','RATING_FAILED') AND cost_amount_picos IS NULL))
);

CREATE TABLE request_record_tool (
    request_record_id BIGINT NOT NULL,
    tool_model_version_id BIGINT NOT NULL,
    tool_pricing_usd_amount_picos BIGINT,
    tool_cost_usd_amount_picos BIGINT,
    tool_wallet_usd_amount_picos BIGINT,
    primary_pricing_status TEXT NOT NULL,
    tool_pricing_status TEXT NOT NULL,
    primary_cost_status TEXT NOT NULL,
    tool_cost_status TEXT NOT NULL,
    primary_wallet_settlement_status TEXT NOT NULL,
    tool_wallet_settlement_status TEXT NOT NULL,
    tool_pricing_issue_flags BIGINT NOT NULL,
    PRIMARY KEY(request_record_id),
    CHECK(request_record_id>0),
    CHECK(tool_model_version_id>0),
    CHECK(tool_pricing_usd_amount_picos>=0),
    CHECK(tool_cost_usd_amount_picos>=0),
    CHECK(tool_wallet_usd_amount_picos>=0),
    CHECK(tool_pricing_issue_flags>=0),
    CHECK(primary_pricing_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    CHECK(tool_pricing_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    CHECK(primary_cost_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    CHECK(tool_cost_status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED','NOT_BILLABLE')),
    CHECK(primary_wallet_settlement_status IN ('NOT_REQUIRED','SETTLED','PARTIALLY_SETTLED','UNSETTLED')),
    CHECK(tool_wallet_settlement_status IN ('NOT_REQUIRED','SETTLED','PARTIALLY_SETTLED','UNSETTLED')),
    CHECK(tool_pricing_issue_flags BETWEEN 0 AND 3)
);

CREATE TABLE rate_card (
    id BIGINT NOT NULL,
    name_key TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    billing_scene TEXT NOT NULL,
    currency_code TEXT NOT NULL,
    revision BIGINT NOT NULL,
    archived_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT rate_card_billing_scene_check CHECK ((billing_scene = ANY (ARRAY['CONVERSATION'::text, 'IMAGE_GENERATION'::text, 'IMAGE_EDIT'::text, 'EMBEDDING'::text, 'RERANK'::text, 'COUNT_TOKENS'::text, 'HOSTED_IMAGE_TOOL'::text]))),
    CONSTRAINT rate_card_currency_code_check CHECK(currency_code IN ('USD','CNY')),
    CONSTRAINT rate_card_id_check CHECK ((id > 0)),
    CONSTRAINT rate_card_name_key_key UNIQUE (name_key),
    CONSTRAINT rate_card_pkey PRIMARY KEY (id),
    CONSTRAINT rate_card_revision_check CHECK ((revision >= 0))
);

CREATE TABLE rate_card_version (
    id BIGINT NOT NULL,
    rate_card_id BIGINT NOT NULL,
    effective_from BIGINT NOT NULL,
    pricing_schema_version BIGINT NOT NULL,
    pricing_payload TEXT NOT NULL,
    schedule_id BIGINT,
    canonical_sha256 BYTEA NOT NULL,
    cancelled_at BIGINT,
    cancellation_reason TEXT,
    created_at BIGINT NOT NULL,
    CONSTRAINT rate_card_version_canonical_sha256_check CHECK ((octet_length(canonical_sha256) = 32)),
    CONSTRAINT rate_card_version_check CHECK ((created_at <= effective_from)),
    CONSTRAINT rate_card_version_check1 CHECK ((((cancelled_at IS NULL) AND (cancellation_reason IS NULL)) OR ((cancelled_at IS NOT NULL) AND (cancellation_reason IS NOT NULL) AND (cancelled_at >= created_at) AND (cancelled_at < effective_from) AND ((length(cancellation_reason) >= 1) AND (length(cancellation_reason) <= 500))))),
    CONSTRAINT rate_card_version_check2 CHECK (COALESCE(
CASE
    WHEN phase1_json_valid(pricing_payload) THEN (((schedule_id IS NULL) AND (phase1_json_type(pricing_payload, '$.standard'::text) = 'object'::text) AND (phase1_json_type(pricing_payload, '$.scheduled'::text) = 'null'::text)) OR ((schedule_id IS NOT NULL) AND (phase1_json_type(pricing_payload, '$.standard'::text) = 'null'::text) AND (phase1_json_type(pricing_payload, '$.scheduled'::text) = 'object'::text)))
    ELSE false
END, false)),
    CONSTRAINT rate_card_version_created_at_check CHECK ((created_at >= 0)),
    CONSTRAINT rate_card_version_effective_from_check CHECK ((effective_from >= 0)),
    CONSTRAINT rate_card_version_id_check CHECK ((id > 0)),
    CONSTRAINT rate_card_version_id_schedule_id_key UNIQUE (id, schedule_id),
    CONSTRAINT rate_card_version_pkey PRIMARY KEY (id),
    CONSTRAINT rate_card_version_pricing_payload_check CHECK (((octet_length(pricing_payload) <= 3145728) AND phase1_json_valid(pricing_payload) AND (phase1_json_type(pricing_payload) = 'object'::text))),
    CONSTRAINT rate_card_version_pricing_schema_version_check CHECK(pricing_schema_version=5),
    CONSTRAINT rate_card_version_rate_card_id_id_key UNIQUE (rate_card_id, id)
);

CREATE TABLE system_setting (
    setting_key TEXT NOT NULL,
    value_json TEXT NOT NULL,
    schema_version INTEGER NOT NULL,
    revision BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT system_setting_check CHECK(phase2_setting_valid(setting_key,value_json)),
    CONSTRAINT system_setting_pkey PRIMARY KEY (setting_key),
    CONSTRAINT system_setting_revision_check CHECK ((revision >= 0)),
    CONSTRAINT system_setting_schema_version_check CHECK ((schema_version = 1)),
    CONSTRAINT system_setting_setting_key_check CHECK(setting_key IN ('user.max_keys_per_user','user.default_group_id','fx.automatic_enabled')),
    CONSTRAINT system_setting_updated_at_check CHECK ((updated_at >= 0)),
    CONSTRAINT system_setting_value_json_check CHECK (((octet_length(value_json) <= 128) AND phase1_json_valid(value_json)))
);

INSERT INTO credit_account(user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at) SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at FROM phase2_keep_credit_account;

INSERT INTO credit_replenishment_plan(user_id,current_version_id,revision,enabled,last_processed_cycle_key,next_scheduled_at,created_at,updated_at) SELECT user_id,current_version_id,revision,enabled,last_processed_cycle_key,next_scheduled_at,created_at,updated_at FROM phase2_keep_credit_replenishment_plan;

INSERT INTO credit_replenishment_plan_version(id,user_id,mode,amount_picos,cap_amount_picos,interval_kind,timezone,created_at) SELECT id,user_id,mode,amount_picos,cap_amount_picos,interval_kind,timezone,created_at FROM phase2_keep_credit_replenishment_plan_version;

INSERT INTO fx_rate_fact(id,base_currency,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at) SELECT id,base_currency,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at FROM phase2_keep_fx_rate_fact;

INSERT INTO rate_card(id,name_key,name,description,billing_scene,currency_code,revision,archived_at,created_at,updated_at) SELECT id,name_key,name,description,billing_scene,currency_code,revision,archived_at,created_at,updated_at FROM phase2_keep_rate_card;

INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,cancelled_at,cancellation_reason,created_at) SELECT id,rate_card_id,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,cancelled_at,cancellation_reason,created_at FROM phase2_keep_rate_card_version;

INSERT INTO system_setting(setting_key,value_json,schema_version,revision,updated_at) SELECT setting_key,value_json,schema_version,revision,updated_at FROM phase2_keep_system_setting;

UPDATE user_auth_session s SET revoked_at=p.revoked_at,revoked_reason=p.revoked_reason FROM phase2_keep_user_auth_session p WHERE p.id=s.id;

-- PHASE2_RESTORE_CONSTRAINTS

CREATE OR REPLACE FUNCTION public.r109_diagnostic_context_matches_record()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM request_record AS r
        WHERE r.record_id = NEW.request_record_id
          AND NEW.context_payload::jsonb ->> 'request_id' = r.request_id
          AND NEW.operation = r.operation
          AND NOT EXISTS (
              SELECT 1 FROM request_record_data AS d
              WHERE d.request_record_id = r.record_id
                AND d.detail_json::jsonb ->> 'selection_reason' <> 'ADMIN_DIAGNOSTIC'
          )
    ) THEN
        RAISE EXCEPTION 'diagnostic context does not match immutable request record';
    END IF;
    RETURN NEW;
END;
$function$
;

CREATE TRIGGER trg_phase2_credit_adjustment_receipt_immutable BEFORE UPDATE OR DELETE ON credit_adjustment_receipt FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation();

CREATE UNIQUE INDEX idx_phase2_credit_replenishment_cycle_0 ON credit_replenishment_cycle(user_id,local_cycle_key);

CREATE INDEX idx_phase2_credit_replenishment_cycle_1 ON credit_replenishment_cycle(user_id,executed_at,id);

CREATE TRIGGER trg_phase2_credit_replenishment_cycle_immutable BEFORE UPDATE OR DELETE ON credit_replenishment_cycle FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation();

CREATE INDEX idx_phase2_credit_replenishment_plan_0 ON credit_replenishment_plan(enabled,next_scheduled_at,user_id);

CREATE UNIQUE INDEX idx_phase2_credit_replenishment_plan_version_0 ON credit_replenishment_plan_version(user_id,id);

CREATE TRIGGER trg_phase2_credit_replenishment_plan_version_immutable BEFORE UPDATE OR DELETE ON credit_replenishment_plan_version FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation();

CREATE INDEX idx_phase2_credit_transaction_0 ON credit_transaction(user_id,created_at,id);

CREATE UNIQUE INDEX idx_phase2_credit_transaction_1 ON credit_transaction(adjustment_operation_id) WHERE adjustment_operation_id IS NOT NULL;

CREATE UNIQUE INDEX idx_phase2_credit_transaction_2 ON credit_transaction(request_record_id) WHERE request_record_id IS NOT NULL;

CREATE UNIQUE INDEX idx_phase2_credit_transaction_3 ON credit_transaction(replenishment_cycle_id) WHERE replenishment_cycle_id IS NOT NULL;

CREATE TRIGGER trg_phase2_credit_transaction_immutable BEFORE UPDATE OR DELETE ON credit_transaction FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation();

CREATE INDEX idx_phase2_fx_rate_fact_0 ON fx_rate_fact(base_currency,quote_currency,effective_at DESC,id DESC);

CREATE TRIGGER trg_phase2_fx_rate_fact_immutable BEFORE UPDATE OR DELETE ON fx_rate_fact FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation();

CREATE INDEX idx_phase2_request_artifact_0 ON request_artifact(request_record_id,artifact_kind) WHERE object_state='PRESENT';

CREATE UNIQUE INDEX idx_phase2_request_record_0 ON request_record(request_id);

CREATE INDEX idx_phase2_request_record_1 ON request_record(received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_2 ON request_record(user_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_3 ON request_record(api_key_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_4 ON request_record(provider_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_5 ON request_record(model_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_6 ON request_record(logical_model_id,received_at DESC,record_id DESC);

CREATE INDEX idx_phase2_request_record_7 ON request_record((received_at+total_duration_ms),record_id);

CREATE TRIGGER trg_phase2_request_record_immutable BEFORE UPDATE OR DELETE ON request_record FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation();

CREATE INDEX idx_phase2_request_record_data_0 ON request_record_data(request_record_id) WHERE primary_pricing_issue_flags<>0;

CREATE TRIGGER trg_phase2_request_record_data_immutable BEFORE UPDATE OR DELETE ON request_record_data FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation();

CREATE INDEX idx_phase2_request_record_tool_0 ON request_record_tool(request_record_id) WHERE tool_pricing_issue_flags<>0;

CREATE INDEX idx_phase2_request_record_tool_1 ON request_record_tool(tool_model_version_id,request_record_id);

CREATE TRIGGER trg_phase2_request_record_tool_immutable BEFORE UPDATE OR DELETE ON request_record_tool FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation();

CREATE TRIGGER trg_phase1_rate_card_identity BEFORE UPDATE ON public.rate_card FOR EACH ROW EXECUTE FUNCTION guard_phase1_rate_card_identity();

CREATE INDEX idx_rate_card_effective ON public.rate_card_version USING btree (rate_card_id, effective_from DESC, created_at DESC, id DESC);

CREATE UNIQUE INDEX uq_rate_card_effective_live ON public.rate_card_version USING btree (rate_card_id, effective_from) WHERE (cancelled_at IS NULL);

CREATE TRIGGER trg_phase1_rate_card_version_immutable BEFORE DELETE OR UPDATE ON public.rate_card_version FOR EACH ROW EXECUTE FUNCTION guard_phase1_rate_version_mutation();

CREATE TRIGGER trg_phase2_wallet_identity BEFORE UPDATE ON credit_account FOR EACH ROW EXECUTE FUNCTION phase2_wallet_identity();

CREATE TRIGGER trg_phase2_plan_identity BEFORE UPDATE ON credit_replenishment_plan FOR EACH ROW EXECUTE FUNCTION phase2_plan_identity();

CREATE TRIGGER trg_phase2_artifact_mutation BEFORE UPDATE ON request_artifact FOR EACH ROW EXECUTE FUNCTION phase2_artifact_mutation();

CREATE TRIGGER trg_phase2_ledger_source_owner BEFORE INSERT ON credit_transaction FOR EACH ROW EXECUTE FUNCTION phase2_ledger_source_owner();

CREATE TRIGGER trg_phase2_tool_provider BEFORE INSERT ON request_record_tool FOR EACH ROW EXECUTE FUNCTION phase2_tool_provider();

CREATE TRIGGER trg_immutable_request_diagnostic_context BEFORE UPDATE ON public.request_diagnostic_context FOR EACH ROW EXECUTE FUNCTION r109_reject_diagnostic_context_mutation();

CREATE TRIGGER trg_request_diagnostic_context_matches_record BEFORE INSERT ON public.request_diagnostic_context FOR EACH ROW EXECUTE FUNCTION r109_diagnostic_context_matches_record();

CREATE TRIGGER trg_immutable_sensitive_summary_update BEFORE UPDATE ON public.request_sensitive_content_summary FOR EACH ROW EXECUTE FUNCTION reject_sensitive_summary_update();

CREATE TRIGGER trg_sensitive_summary_matches_record BEFORE INSERT ON public.request_sensitive_content_summary FOR EACH ROW EXECUTE FUNCTION check_sensitive_summary_matches_record();

ALTER TABLE credit_account ADD CONSTRAINT fk_phase2_credit_account_0 FOREIGN KEY(user_id) REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE credit_adjustment_receipt ADD CONSTRAINT fk_phase2_credit_adjustment_receipt_0 FOREIGN KEY(user_id) REFERENCES credit_account(user_id) ON DELETE RESTRICT;

ALTER TABLE credit_replenishment_cycle ADD CONSTRAINT fk_phase2_credit_replenishment_cycle_0 FOREIGN KEY(user_id) REFERENCES credit_replenishment_plan(user_id) ON DELETE RESTRICT;

ALTER TABLE credit_replenishment_cycle ADD CONSTRAINT fk_phase2_credit_replenishment_cycle_1 FOREIGN KEY(user_id,plan_version_id) REFERENCES credit_replenishment_plan_version(user_id,id) ON DELETE RESTRICT;

ALTER TABLE credit_replenishment_plan ADD CONSTRAINT fk_phase2_credit_replenishment_plan_0 FOREIGN KEY(user_id) REFERENCES credit_account(user_id) ON DELETE RESTRICT;

ALTER TABLE credit_replenishment_plan ADD CONSTRAINT fk_phase2_credit_replenishment_plan_1 FOREIGN KEY(user_id,current_version_id) REFERENCES credit_replenishment_plan_version(user_id,id) ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE credit_replenishment_plan_version ADD CONSTRAINT fk_phase2_credit_replenishment_plan_version_0 FOREIGN KEY(user_id) REFERENCES credit_replenishment_plan(user_id) ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE credit_transaction ADD CONSTRAINT fk_phase2_credit_transaction_0 FOREIGN KEY(user_id) REFERENCES credit_account(user_id) ON DELETE RESTRICT;

ALTER TABLE credit_transaction ADD CONSTRAINT fk_phase2_credit_transaction_1 FOREIGN KEY(adjustment_operation_id) REFERENCES credit_adjustment_receipt(operation_id) ON DELETE RESTRICT;

ALTER TABLE credit_transaction ADD CONSTRAINT fk_phase2_credit_transaction_2 FOREIGN KEY(request_record_id) REFERENCES request_record(record_id) ON DELETE RESTRICT;

ALTER TABLE credit_transaction ADD CONSTRAINT fk_phase2_credit_transaction_3 FOREIGN KEY(replenishment_cycle_id) REFERENCES credit_replenishment_cycle(id) ON DELETE RESTRICT;

ALTER TABLE request_artifact ADD CONSTRAINT fk_phase2_request_artifact_0 FOREIGN KEY(request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE request_record ADD CONSTRAINT fk_phase2_request_record_0 FOREIGN KEY(user_id) REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE request_record ADD CONSTRAINT fk_phase2_request_record_1 FOREIGN KEY(api_key_id,user_id) REFERENCES api_key(id,user_id) ON DELETE RESTRICT;

ALTER TABLE request_record ADD CONSTRAINT fk_phase2_request_record_2 FOREIGN KEY(api_key_id,api_key_credential_id) REFERENCES api_key_credential(api_key_id,id) ON DELETE RESTRICT;

ALTER TABLE request_record ADD CONSTRAINT fk_phase2_request_record_3 FOREIGN KEY(logical_model_id,logical_model_version_id) REFERENCES logical_model_version(logical_model_id,id) ON DELETE RESTRICT;

ALTER TABLE request_record ADD CONSTRAINT fk_phase2_request_record_4 FOREIGN KEY(model_id,model_version_id) REFERENCES model_version(model_id,id) ON DELETE RESTRICT;

ALTER TABLE request_record ADD CONSTRAINT fk_phase2_request_record_5 FOREIGN KEY(model_version_id,provider_id) REFERENCES model_version(id,provider_id) ON DELETE RESTRICT;

ALTER TABLE request_record ADD CONSTRAINT fk_phase2_request_record_6 FOREIGN KEY(provider_id,provider_version_id) REFERENCES provider_version(provider_id,id) ON DELETE RESTRICT;

ALTER TABLE request_record ADD CONSTRAINT fk_phase2_request_record_7 FOREIGN KEY(provider_id,provider_credential_id) REFERENCES provider_credential(provider_id,id) ON DELETE RESTRICT;

ALTER TABLE request_record ADD CONSTRAINT fk_phase2_request_record_8 FOREIGN KEY(record_id) REFERENCES request_record_data(request_record_id) ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE request_record_data ADD CONSTRAINT fk_phase2_request_record_data_0 FOREIGN KEY(request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE request_record_tool ADD CONSTRAINT fk_phase2_request_record_tool_0 FOREIGN KEY(request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE request_record_tool ADD CONSTRAINT fk_phase2_request_record_tool_1 FOREIGN KEY(tool_model_version_id) REFERENCES model_version(id) ON DELETE RESTRICT;

ALTER TABLE rate_card_version ADD CONSTRAINT "rate_card_version_rate_card_id_fkey" FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT;

ALTER TABLE rate_card_version ADD CONSTRAINT "rate_card_version_schedule_id_fkey" FOREIGN KEY (schedule_id) REFERENCES pricing_schedule(id) ON DELETE RESTRICT;

ALTER TABLE api_key ADD CONSTRAINT "api_key_user_id_fkey" FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE api_key_credential ADD CONSTRAINT "api_key_credential_api_key_id_fkey" FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT;

ALTER TABLE diagnostic_settings ADD CONSTRAINT "diagnostic_settings_default_api_key_id_fkey" FOREIGN KEY (default_api_key_id) REFERENCES api_key(id) ON DELETE SET NULL;

ALTER TABLE logical_model ADD CONSTRAINT "fk_logical_current_version" FOREIGN KEY (id, current_version_id) REFERENCES logical_model_version(logical_model_id, id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE logical_model_version ADD CONSTRAINT "logical_model_version_logical_model_id_fkey" FOREIGN KEY (logical_model_id) REFERENCES logical_model(id) ON DELETE RESTRICT;

ALTER TABLE logical_model_version ADD CONSTRAINT "logical_model_version_target_model_id_fkey" FOREIGN KEY (target_model_id) REFERENCES model(id) ON DELETE RESTRICT;

ALTER TABLE logical_model_version_capability ADD CONSTRAINT "logical_model_version_capability_logical_model_version_id_fkey" FOREIGN KEY (logical_model_version_id) REFERENCES logical_model_version(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE model ADD CONSTRAINT "fk_model_current_version" FOREIGN KEY (id, current_version_id) REFERENCES model_version(model_id, id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE model ADD CONSTRAINT "model_provider_id_fkey" FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT;

ALTER TABLE model_billing_profile ADD CONSTRAINT "fk_billing_profile_current_version" FOREIGN KEY (id, current_version_id) REFERENCES model_billing_profile_version(profile_id, id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE model_billing_profile ADD CONSTRAINT "model_billing_profile_model_id_fkey" FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT;

ALTER TABLE model_billing_profile_version ADD CONSTRAINT "model_billing_profile_version_model_id_profile_id_fkey" FOREIGN KEY (model_id, profile_id) REFERENCES model_billing_profile(model_id, id) ON DELETE RESTRICT;

ALTER TABLE model_billing_profile_version ADD CONSTRAINT "model_billing_profile_version_rate_card_id_fkey" FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT;

ALTER TABLE model_version ADD CONSTRAINT "model_version_provider_id_default_image_tool_model_id_fkey" FOREIGN KEY (provider_id, default_image_tool_model_id) REFERENCES model(provider_id, id) ON DELETE RESTRICT;

ALTER TABLE model_version ADD CONSTRAINT "model_version_provider_id_model_id_fkey" FOREIGN KEY (provider_id, model_id) REFERENCES model(provider_id, id) ON DELETE RESTRICT;

ALTER TABLE model_version_capability ADD CONSTRAINT "model_version_capability_model_version_id_fkey" FOREIGN KEY (model_version_id) REFERENCES model_version(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE operation_audit ADD CONSTRAINT "operation_audit_first_stage" FOREIGN KEY (id, first_stage_sequence) REFERENCES operation_audit_stage(operation_id, sequence) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE operation_audit ADD CONSTRAINT "operation_audit_parent_operation_id_fkey" FOREIGN KEY (parent_operation_id) REFERENCES operation_audit(id);

ALTER TABLE operation_audit_stage ADD CONSTRAINT "operation_audit_stage_operation_id_fkey" FOREIGN KEY (operation_id) REFERENCES operation_audit(id);

ALTER TABLE operations_event_stage ADD CONSTRAINT "operations_event_stage_event_id_fkey" FOREIGN KEY (event_id) REFERENCES operations_event(id) ON DELETE CASCADE;

ALTER TABLE operations_notification_admission ADD CONSTRAINT "operations_notification_admission_event_id_fkey" FOREIGN KEY (event_id) REFERENCES operations_event(id) ON DELETE CASCADE;

ALTER TABLE operations_notification_attempt ADD CONSTRAINT "operations_notification_attempt_notification_id_fkey" FOREIGN KEY (notification_id) REFERENCES operations_notification_outbox(id) ON DELETE CASCADE;

ALTER TABLE operations_notification_outbox ADD CONSTRAINT "operations_notification_outbox_event_id_fkey" FOREIGN KEY (event_id) REFERENCES operations_event(id);

ALTER TABLE operations_notification_outbox ADD CONSTRAINT "operations_notification_outbox_id_fkey" FOREIGN KEY (id) REFERENCES operations_notification_admission(id) ON DELETE CASCADE;

ALTER TABLE pricing_adjustment ADD CONSTRAINT "pricing_adjustment_model_id_fkey" FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT;

ALTER TABLE pricing_schedule_version ADD CONSTRAINT "pricing_schedule_version_schedule_id_fkey" FOREIGN KEY (schedule_id) REFERENCES pricing_schedule(id) ON DELETE RESTRICT;

ALTER TABLE provider ADD CONSTRAINT "provider_id_current_version_id_fkey" FOREIGN KEY (id, current_version_id) REFERENCES provider_version(provider_id, id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE provider_credential ADD CONSTRAINT "provider_credential_provider_id_fkey" FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT;

ALTER TABLE provider_version ADD CONSTRAINT "provider_version_provider_id_fkey" FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT;

ALTER TABLE request_diagnostic_context ADD CONSTRAINT "request_diagnostic_context_model_id_model_version_id_fkey" FOREIGN KEY (model_id, model_version_id) REFERENCES model_version(model_id, id);

ALTER TABLE request_diagnostic_context ADD CONSTRAINT "request_diagnostic_context_provider_id_provider_credential_fkey" FOREIGN KEY (provider_id, provider_credential_id, credential_form) REFERENCES provider_credential(provider_id, id, credential_form);

ALTER TABLE request_diagnostic_context ADD CONSTRAINT "request_diagnostic_context_provider_id_provider_version_id_fkey" FOREIGN KEY (provider_id, provider_version_id, channel_type) REFERENCES provider_version(provider_id, id, channel_type);

ALTER TABLE request_diagnostic_context ADD CONSTRAINT "request_diagnostic_context_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE request_patch_variant ADD CONSTRAINT "request_patch_variant_id_current_version_id_fkey" FOREIGN KEY (id, current_version_id) REFERENCES request_patch_variant_version(variant_id, id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE request_patch_variant ADD CONSTRAINT "request_patch_variant_provider_id_fkey" FOREIGN KEY (provider_id) REFERENCES provider(id);

ALTER TABLE request_patch_variant ADD CONSTRAINT "request_patch_variant_provider_id_model_id_fkey" FOREIGN KEY (provider_id, model_id) REFERENCES model(provider_id, id);

ALTER TABLE request_patch_variant_version ADD CONSTRAINT "request_patch_variant_version_variant_id_fkey" FOREIGN KEY (variant_id) REFERENCES request_patch_variant(id) ON DELETE RESTRICT;

ALTER TABLE request_sensitive_content_summary ADD CONSTRAINT "request_sensitive_content_summary_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE request_transform_issue_projection ADD CONSTRAINT "request_transform_issue_projection_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE request_transform_segment_projection ADD CONSTRAINT "request_transform_segment_projection_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE user_admission_policy ADD CONSTRAINT "user_admission_policy_user_id_fkey" FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE user_auth_session ADD CONSTRAINT "user_auth_session_user_id_fkey" FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE user_group_member ADD CONSTRAINT "user_group_member_group_id_fkey" FOREIGN KEY (group_id) REFERENCES user_group(id) ON DELETE RESTRICT;

ALTER TABLE user_group_member ADD CONSTRAINT "user_group_member_user_id_fkey" FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE user_group_model_rule ADD CONSTRAINT "user_group_model_rule_group_id_fkey" FOREIGN KEY (group_id) REFERENCES user_group(id) ON DELETE RESTRICT;

ALTER TABLE user_group_model_rule ADD CONSTRAINT "user_group_model_rule_logical_model_id_fkey" FOREIGN KEY (logical_model_id) REFERENCES logical_model(id) ON DELETE RESTRICT;

ALTER TABLE user_group_model_rule ADD CONSTRAINT "user_group_model_rule_model_id_fkey" FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT;

ALTER TABLE user_group_model_rule ADD CONSTRAINT "user_group_model_rule_provider_id_fkey" FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT;

ALTER TABLE user_sensitive_content_policy ADD CONSTRAINT "user_sensitive_content_policy_user_id_fkey" FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE user_totp ADD CONSTRAINT "user_totp_user_id_fkey" FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE user_totp_recovery_code ADD CONSTRAINT "user_totp_recovery_code_user_id_fkey" FOREIGN KEY (user_id) REFERENCES user_totp(user_id) ON DELETE RESTRICT;

DROP FUNCTION enforce_credit_replenishment_cycle_contract();

DROP FUNCTION guard_accounting_cost_component_graph();

DROP FUNCTION guard_accounting_credit_settlement_component_graph();

DROP FUNCTION guard_accounting_credit_settlement_graph();

DROP FUNCTION guard_accounting_immutable_cost_component();

DROP FUNCTION guard_accounting_immutable_cost_fact();

DROP FUNCTION guard_accounting_immutable_cost_issue();

DROP FUNCTION guard_accounting_immutable_cost_line();

DROP FUNCTION guard_accounting_immutable_credit_settlement();

DROP FUNCTION guard_accounting_immutable_credit_settlement_component();

DROP FUNCTION guard_accounting_immutable_request_record();

DROP FUNCTION guard_cost_component_schedule_ref_v5();

DROP FUNCTION guard_cost_fact_evidence_version();

DROP FUNCTION guard_immutable_pricing_schedule_child();

DROP FUNCTION guard_user_account_owner_immutable();

DROP FUNCTION guard_user_replenishment_cycle_immutable();

DROP FUNCTION guard_user_request_owner_immutable();

DROP FUNCTION phase1_setting_valid(text, text);

DROP FUNCTION r10407_channel_snapshot_matches_record();

DROP FUNCTION r10407_reject_channel_snapshot_mutation();

DROP FUNCTION r109_diagnostic_component_matches_context();

SET CONSTRAINTS ALL IMMEDIATE;
