-- Phase1 source27 -> target28; synchronous hook owns the transaction/staging.
-- JSON remains canonical TEXT, with bounded, exception-safe checks.
CREATE FUNCTION phase1_json_valid(value TEXT) RETURNS BOOLEAN LANGUAGE plpgsql IMMUTABLE STRICT AS $$
BEGIN PERFORM value::JSONB; RETURN TRUE; EXCEPTION WHEN invalid_text_representation THEN RETURN FALSE; END $$;
CREATE FUNCTION phase1_json_type(value TEXT, path TEXT DEFAULT '$') RETURNS TEXT LANGUAGE plpgsql IMMUTABLE STRICT AS $$
DECLARE node JSONB; kind TEXT;
BEGIN
 node:=value::JSONB;
 IF path<>'$' THEN node:=node #> string_to_array(substr(path,3),'.'); END IF;
 kind:=jsonb_typeof(node);
 IF kind='number' THEN RETURN CASE WHEN node::TEXT ~ '^-?[0-9]+$' THEN 'integer' ELSE 'real' END; END IF;
 IF kind='boolean' THEN RETURN node::TEXT; END IF;
 RETURN kind;
EXCEPTION WHEN invalid_text_representation THEN RETURN NULL;
END $$;
CREATE FUNCTION phase1_setting_valid(key TEXT, value TEXT) RETURNS BOOLEAN LANGUAGE plpgsql IMMUTABLE STRICT AS $$
DECLARE node JSONB; amount NUMERIC;
BEGIN
 node:=value::JSONB;
 IF key='user.default_group_id' AND jsonb_typeof(node)='null' THEN RETURN TRUE; END IF;
 IF jsonb_typeof(node)<>'number' OR node::TEXT !~ '^-?[0-9]+$' THEN RETURN FALSE; END IF;
 amount:=(node::TEXT)::NUMERIC;
 RETURN CASE key WHEN 'user.max_keys_per_user' THEN amount BETWEEN 1 AND 2147483647
 WHEN 'user.default_group_id' THEN amount BETWEEN 1 AND 9223372036854775807 ELSE FALSE END;
EXCEPTION WHEN invalid_text_representation OR numeric_value_out_of_range THEN RETURN FALSE;
END $$;


ALTER TABLE "api_key" DROP CONSTRAINT "api_key_user_id_fkey";

ALTER TABLE "api_key" DROP CONSTRAINT "fk_api_key_current_version";

ALTER TABLE "api_key_credential" DROP CONSTRAINT "api_key_credential_api_key_id_fkey";

ALTER TABLE "api_key_version" DROP CONSTRAINT "api_key_version_api_key_id_fkey";

ALTER TABLE "api_key_version_acl_rule" DROP CONSTRAINT "api_key_version_acl_rule_api_key_version_id_fkey";

ALTER TABLE "api_key_version_acl_rule" DROP CONSTRAINT "api_key_version_acl_rule_logical_model_id_fkey";

ALTER TABLE "api_key_version_acl_rule" DROP CONSTRAINT "api_key_version_acl_rule_model_id_fkey";

ALTER TABLE "api_key_version_acl_rule" DROP CONSTRAINT "api_key_version_acl_rule_provider_id_fkey";

ALTER TABLE "cost_component" DROP CONSTRAINT "cost_component_request_record_id_component_ordinal_fkey";

ALTER TABLE "cost_component_schedule_ref" DROP CONSTRAINT "cost_component_schedule_ref_rate_card_version_id_schedule__fkey";

ALTER TABLE "cost_component_schedule_ref" DROP CONSTRAINT "cost_component_schedule_ref_request_record_id_component_or_fkey";

ALTER TABLE "cost_component_schedule_ref" DROP CONSTRAINT "cost_component_schedule_ref_schedule_id_schedule_version_i_fkey";

ALTER TABLE "cost_fact" DROP CONSTRAINT "cost_fact_request_record_id_fkey";

ALTER TABLE "cost_issue" DROP CONSTRAINT "cost_issue_request_record_id_component_ordinal_fkey";

ALTER TABLE "cost_line" DROP CONSTRAINT "cost_line_request_record_id_component_ordinal_fkey";

ALTER TABLE "cost_usd_component" DROP CONSTRAINT "cost_usd_component_kind_fkey";

ALTER TABLE "cost_usd_fact" DROP CONSTRAINT "cost_usd_fact_request_record_id_fkey";

ALTER TABLE "credit_account" DROP CONSTRAINT "credit_account_user_id_fkey";

ALTER TABLE "credit_adjustment_receipt" DROP CONSTRAINT "credit_adjustment_receipt_credit_account_id_fkey";

ALTER TABLE "credit_balance_projection" DROP CONSTRAINT "credit_balance_projection_credit_account_id_fkey";

ALTER TABLE "credit_replenishment_cycle" DROP CONSTRAINT "credit_replenishment_cycle_credit_account_id_fkey";

ALTER TABLE "credit_replenishment_cycle" DROP CONSTRAINT "credit_replenishment_cycle_plan_version_id_fkey";

ALTER TABLE "credit_replenishment_plan" DROP CONSTRAINT "credit_replenishment_plan_credit_account_id_fkey";

ALTER TABLE "credit_replenishment_plan_version" DROP CONSTRAINT "credit_replenishment_plan_version_plan_id_fkey";

ALTER TABLE "credit_settlement" DROP CONSTRAINT "credit_settlement_credit_account_id_fkey";

ALTER TABLE "credit_settlement" DROP CONSTRAINT "credit_settlement_request_record_id_fkey";

ALTER TABLE "credit_settlement_component" DROP CONSTRAINT "credit_settlement_component_request_record_id_component_or_fkey";

ALTER TABLE "credit_settlement_component" DROP CONSTRAINT "credit_settlement_component_request_record_id_fkey";

ALTER TABLE "credit_transaction" DROP CONSTRAINT "credit_transaction_credit_account_id_fkey";

ALTER TABLE "credit_transaction" DROP CONSTRAINT "credit_transaction_request_record_id_fkey";

ALTER TABLE "diagnostic_settings" DROP CONSTRAINT "diagnostic_settings_default_api_key_id_fkey";

ALTER TABLE "fx_rate_fact" DROP CONSTRAINT "fx_rate_fact_observation_id_fkey";

ALTER TABLE "logical_model" DROP CONSTRAINT "fk_logical_current_version";

ALTER TABLE "logical_model_version" DROP CONSTRAINT "logical_model_version_logical_model_id_fkey";

ALTER TABLE "logical_model_version" DROP CONSTRAINT "logical_model_version_target_model_id_fkey";

ALTER TABLE "logical_model_version_capability" DROP CONSTRAINT "logical_model_version_capability_logical_model_version_id_fkey";

ALTER TABLE "model" DROP CONSTRAINT "fk_model_current_version";

ALTER TABLE "model" DROP CONSTRAINT "model_provider_id_fkey";

ALTER TABLE "model_billing_profile" DROP CONSTRAINT "fk_billing_profile_current_version";

ALTER TABLE "model_billing_profile" DROP CONSTRAINT "model_billing_profile_model_id_fkey";

ALTER TABLE "model_billing_profile_version" DROP CONSTRAINT "fk_model_billing_profile_rate_card";

ALTER TABLE "model_billing_profile_version" DROP CONSTRAINT "model_billing_profile_version_model_id_profile_id_fkey";

ALTER TABLE "model_version" DROP CONSTRAINT "model_version_provider_id_default_image_tool_model_id_fkey";

ALTER TABLE "model_version" DROP CONSTRAINT "model_version_provider_id_model_id_fkey";

ALTER TABLE "model_version_capability" DROP CONSTRAINT "model_version_capability_model_version_id_fkey";

ALTER TABLE "operation_audit" DROP CONSTRAINT "operation_audit_first_stage";

ALTER TABLE "operation_audit" DROP CONSTRAINT "operation_audit_parent_operation_id_fkey";

ALTER TABLE "operation_audit_stage" DROP CONSTRAINT "operation_audit_stage_operation_id_fkey";

ALTER TABLE "operations_event_stage" DROP CONSTRAINT "operations_event_stage_event_id_fkey";

ALTER TABLE "operations_notification_admission" DROP CONSTRAINT "operations_notification_admission_event_id_fkey";

ALTER TABLE "operations_notification_attempt" DROP CONSTRAINT "operations_notification_attempt_notification_id_fkey";

ALTER TABLE "operations_notification_outbox" DROP CONSTRAINT "operations_notification_outbox_event_id_fkey";

ALTER TABLE "operations_notification_outbox" DROP CONSTRAINT "operations_notification_outbox_id_fkey";

ALTER TABLE "pricing_adjustment" DROP CONSTRAINT "pricing_adjustment_model_id_fkey";

ALTER TABLE "pricing_schedule" DROP CONSTRAINT "fk_pricing_schedule_current_version";

ALTER TABLE "pricing_schedule_exclude_date" DROP CONSTRAINT "pricing_schedule_exclude_date_schedule_version_id_fkey";

ALTER TABLE "pricing_schedule_include_date" DROP CONSTRAINT "pricing_schedule_include_date_schedule_version_id_rule_key_fkey";

ALTER TABLE "pricing_schedule_interval" DROP CONSTRAINT "pricing_schedule_interval_schedule_version_id_rule_key_fkey";

ALTER TABLE "pricing_schedule_rule" DROP CONSTRAINT "pricing_schedule_rule_schedule_version_id_fkey";

ALTER TABLE "pricing_schedule_version" DROP CONSTRAINT "pricing_schedule_version_schedule_id_fkey";

ALTER TABLE "provider" DROP CONSTRAINT "fk_provider_current_version";

ALTER TABLE "provider_credential" DROP CONSTRAINT "provider_credential_provider_id_fkey";

ALTER TABLE "provider_version" DROP CONSTRAINT "provider_version_provider_id_fkey";

ALTER TABLE "rate_card" DROP CONSTRAINT "fk_rate_card_current_version";

ALTER TABLE "rate_card_schedule_ref" DROP CONSTRAINT "rate_card_schedule_ref_rate_card_id_rate_card_version_id_fkey";

ALTER TABLE "rate_card_schedule_ref" DROP CONSTRAINT "rate_card_schedule_ref_schedule_id_fkey";

ALTER TABLE "rate_card_version" DROP CONSTRAINT "rate_card_version_rate_card_id_fkey";

ALTER TABLE "rate_image_spec_price" DROP CONSTRAINT "rate_image_spec_price_price_item_id_fkey";

ALTER TABLE "rate_price_band" DROP CONSTRAINT "rate_price_band_price_profile_id_fkey";

ALTER TABLE "rate_price_item" DROP CONSTRAINT "rate_price_item_price_band_id_fkey";

ALTER TABLE "rate_price_profile" DROP CONSTRAINT "rate_price_profile_rate_card_version_id_fkey";

ALTER TABLE "rate_schedule_window" DROP CONSTRAINT "rate_schedule_window_price_profile_id_fkey";

ALTER TABLE "request_artifact" DROP CONSTRAINT "request_artifact_request_record_id_fkey";

ALTER TABLE "request_channel_api_snapshot" DROP CONSTRAINT "request_channel_api_snapshot_provider_id_provider_credenti_fkey";

ALTER TABLE "request_channel_api_snapshot" DROP CONSTRAINT "request_channel_api_snapshot_provider_id_provider_version__fkey";

ALTER TABLE "request_channel_api_snapshot" DROP CONSTRAINT "request_channel_api_snapshot_request_record_id_fkey";

ALTER TABLE "request_diagnostic" DROP CONSTRAINT "request_diagnostic_request_record_id_fkey";

ALTER TABLE "request_diagnostic_context" DROP CONSTRAINT "request_diagnostic_context_model_id_model_version_id_fkey";

ALTER TABLE "request_diagnostic_context" DROP CONSTRAINT "request_diagnostic_context_provider_id_provider_credential_fkey";

ALTER TABLE "request_diagnostic_context" DROP CONSTRAINT "request_diagnostic_context_provider_id_provider_version_id_fkey";

ALTER TABLE "request_diagnostic_context" DROP CONSTRAINT "request_diagnostic_context_request_record_id_fkey";

ALTER TABLE "request_execution_component" DROP CONSTRAINT "request_execution_component_billing_profile_id_billing_pro_fkey";

ALTER TABLE "request_execution_component" DROP CONSTRAINT "request_execution_component_model_id_model_version_id_fkey";

ALTER TABLE "request_execution_component" DROP CONSTRAINT "request_execution_component_request_record_id_fkey";

ALTER TABLE "request_image_result" DROP CONSTRAINT "request_image_result_request_record_id_component_ordinal_fkey";

ALTER TABLE "request_image_spec" DROP CONSTRAINT "request_image_spec_request_record_id_component_ordinal_res_fkey";

ALTER TABLE "request_patch_variant" DROP CONSTRAINT "fk_patch_current_version";

ALTER TABLE "request_patch_variant" DROP CONSTRAINT "request_patch_variant_provider_id_fkey";

ALTER TABLE "request_patch_variant" DROP CONSTRAINT "request_patch_variant_provider_id_model_id_fkey";

ALTER TABLE "request_patch_variant_version" DROP CONSTRAINT "request_patch_variant_version_variant_id_fkey";

ALTER TABLE "request_record" DROP CONSTRAINT "request_record_api_key_id_api_key_credential_id_fkey";

ALTER TABLE "request_record" DROP CONSTRAINT "request_record_api_key_id_api_key_version_id_fkey";

ALTER TABLE "request_record" DROP CONSTRAINT "request_record_api_key_user_fkey";

ALTER TABLE "request_record" DROP CONSTRAINT "request_record_logical_model_id_logical_model_version_id_fkey";

ALTER TABLE "request_record" DROP CONSTRAINT "request_record_user_id_fkey";

ALTER TABLE "request_record" DROP CONSTRAINT "request_record_user_snapshot_fkey";

ALTER TABLE "request_record_detail" DROP CONSTRAINT "request_record_detail_request_record_id_fkey";

ALTER TABLE "request_sensitive_content_summary" DROP CONSTRAINT "request_sensitive_content_summary_request_record_id_fkey";

ALTER TABLE "request_transform_issue_projection" DROP CONSTRAINT "request_transform_issue_projection_request_record_id_fkey";

ALTER TABLE "request_transform_segment_projection" DROP CONSTRAINT "request_transform_segment_projection_request_record_id_fkey";

ALTER TABLE "request_usage_fact" DROP CONSTRAINT "request_usage_fact_request_record_id_fkey";

ALTER TABLE "request_usage_quantity" DROP CONSTRAINT "request_usage_quantity_request_record_id_component_ordinal_fkey";

ALTER TABLE "user_auth_session" DROP CONSTRAINT "user_auth_session_user_id_fkey";

ALTER TABLE "user_group_member" DROP CONSTRAINT "user_group_member_group_id_fkey";

ALTER TABLE "user_group_member" DROP CONSTRAINT "user_group_member_user_id_fkey";

ALTER TABLE "user_group_model_rule" DROP CONSTRAINT "user_group_model_rule_group_id_fkey";

ALTER TABLE "user_group_model_rule" DROP CONSTRAINT "user_group_model_rule_logical_model_id_fkey";

ALTER TABLE "user_group_model_rule" DROP CONSTRAINT "user_group_model_rule_model_id_fkey";

ALTER TABLE "user_group_model_rule" DROP CONSTRAINT "user_group_model_rule_provider_id_fkey";

ALTER TABLE "user_model_access_policy" DROP CONSTRAINT "user_model_access_policy_default_group_id_fkey";

ALTER TABLE "user_sensitive_content_policy" DROP CONSTRAINT "user_sensitive_content_policy_user_id_fkey";

ALTER TABLE "user_totp" DROP CONSTRAINT "user_totp_user_id_fkey";

ALTER TABLE "user_totp_recovery_code" DROP CONSTRAINT "user_totp_recovery_code_user_id_fkey";

DROP TABLE IF EXISTS "cost_component";

CREATE TABLE "cost_component" (
    request_record_id BIGINT NOT NULL,
    component_ordinal BIGINT NOT NULL,
    status TEXT NOT NULL,
    billing_mode TEXT NOT NULL CHECK (billing_mode IN ('VALUATION_ONLY','WALLET_ONLY','COST_ONLY','WALLET_AND_COST')),
    billing_scene TEXT NOT NULL,
    currency_code TEXT,
    known_subtotal_picos BIGINT,
    adjusted_subtotal_picos BIGINT,
    rate_card_id BIGINT,
    rate_card_version_id BIGINT,
    price_profile TEXT,
    pricing_adjustment_id BIGINT,
    adjustment_factor_ppm BIGINT,
    PRIMARY KEY (request_record_id,component_ordinal)
);

DROP TABLE IF EXISTS "api_key";

CREATE TABLE "api_key" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    user_id BIGINT NOT NULL CHECK (user_id > 0),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    description TEXT,
    is_enabled BOOLEAN NOT NULL CHECK (is_enabled IN (FALSE,TRUE)),
    expires_at BIGINT CHECK (expires_at IS NULL OR expires_at >= 0),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    revoked_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    UNIQUE (id,user_id)
);

INSERT INTO "api_key"("id","user_id","name","description","is_enabled","expires_at","revision","revoked_at","created_at","updated_at") SELECT "id","user_id","name","description","is_enabled","expires_at","revision","revoked_at","created_at","updated_at" FROM phase1_keep_api_key;

DROP TABLE IF EXISTS "api_key_credential";

CREATE TABLE "api_key_credential" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    api_key_id BIGINT NOT NULL,
    api_key_hash TEXT,
    key_mask TEXT NOT NULL CHECK (length(key_mask) BETWEEN 1 AND 128),
    secret_ciphertext BYTEA,
    secret_nonce BYTEA,
    secret_format_version INTEGER,
    secret_key_fingerprint TEXT,
    created_at BIGINT NOT NULL,
    revoked_at BIGINT,
    UNIQUE (api_key_id,id),
    CHECK ((revoked_at IS NULL AND api_key_hash IS NOT NULL) OR (revoked_at IS NOT NULL AND api_key_hash IS NULL AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL))
);

INSERT INTO "api_key_credential"("id","api_key_id","api_key_hash","key_mask","secret_ciphertext","secret_nonce","secret_format_version","secret_key_fingerprint","created_at","revoked_at") SELECT "id","api_key_id","api_key_hash","key_mask","secret_ciphertext","secret_nonce","secret_format_version","secret_key_fingerprint","created_at","revoked_at" FROM phase1_keep_api_key_credential;

DROP TABLE IF EXISTS "cost_component_schedule_ref";

CREATE TABLE "cost_component_schedule_ref" (
    request_record_id BIGINT NOT NULL,
    component_ordinal BIGINT NOT NULL,
    rate_card_id BIGINT NOT NULL,
    rate_card_version_id BIGINT NOT NULL,
    schedule_id BIGINT NOT NULL,
    schedule_version_id BIGINT NOT NULL,
    schedule_sha256 BYTEA NOT NULL CHECK (octet_length(schedule_sha256)=32),
    matched BOOLEAN NOT NULL CHECK (matched IN (FALSE,TRUE)),
    PRIMARY KEY (request_record_id,component_ordinal)
);

DROP TABLE IF EXISTS "cost_fact";

CREATE TABLE "cost_fact" (
    request_record_id BIGINT PRIMARY KEY,
    schema_version BIGINT NOT NULL CHECK (schema_version = 7),
    status TEXT NOT NULL CHECK (status IN ('RATED','PARTIALLY_RATED','UNRATED','NOT_BILLABLE','RATING_FAILED')),
    pricing_at BIGINT,
    input_fingerprint BYTEA NOT NULL,
    canonical_sha256 BYTEA NOT NULL,
    created_at BIGINT NOT NULL
);

DROP TABLE IF EXISTS "logical_model_version";

CREATE TABLE "logical_model_version" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    logical_model_id BIGINT NOT NULL CHECK (logical_model_id > 0),
    public_name TEXT NOT NULL,
    target_model_id BIGINT NOT NULL CHECK (target_model_id > 0),
    is_enabled BOOLEAN NOT NULL,
    capability_policy TEXT NOT NULL CHECK (capability_policy IN ('FOLLOW_TARGET','ALLOW_ONLY')),
    created_at BIGINT NOT NULL,
    UNIQUE (logical_model_id,id)
);

INSERT INTO "logical_model_version"("id","logical_model_id","public_name","target_model_id","is_enabled","capability_policy","created_at") SELECT "id","logical_model_id","public_name","target_model_id","is_enabled","capability_policy","created_at" FROM phase1_keep_logical_model_version;

DROP TABLE IF EXISTS "model_billing_profile_version";

CREATE TABLE "model_billing_profile_version" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    profile_id BIGINT NOT NULL,
    model_id BIGINT NOT NULL,
    accounting_mode TEXT NOT NULL CHECK (accounting_mode IN ('VALUATION_ONLY','WALLET_ONLY','COST_ONLY','WALLET_AND_COST')),
    rate_card_id BIGINT,
    created_at BIGINT NOT NULL,
    UNIQUE (profile_id,id),
    CHECK (accounting_mode NOT IN ('WALLET_ONLY','WALLET_AND_COST') OR rate_card_id IS NOT NULL)
);

INSERT INTO "model_billing_profile_version"("id","profile_id","model_id","accounting_mode","rate_card_id","created_at") SELECT "id","profile_id","model_id","accounting_mode","rate_card_id","created_at" FROM phase1_keep_model_billing_profile_version;

DROP TABLE IF EXISTS "model_version";

CREATE TABLE "model_version" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    model_id BIGINT NOT NULL CHECK (model_id > 0),
    provider_id BIGINT NOT NULL CHECK (provider_id > 0),
    public_name TEXT NOT NULL CHECK (length(public_name) BETWEEN 1 AND 255),
    upstream_model_name TEXT NOT NULL CHECK (length(upstream_model_name) BETWEEN 1 AND 1024),
    is_enabled BOOLEAN NOT NULL,
    direct_access_enabled BOOLEAN NOT NULL,
    default_image_tool_model_id BIGINT,
    created_at BIGINT NOT NULL,
    UNIQUE (model_id,id),
    UNIQUE (id,provider_id)
);

INSERT INTO "model_version"("id","model_id","provider_id","public_name","upstream_model_name","is_enabled","direct_access_enabled","default_image_tool_model_id","created_at") SELECT "id","model_id","provider_id","public_name","upstream_model_name","is_enabled","direct_access_enabled","default_image_tool_model_id","created_at" FROM phase1_keep_model_version;

DROP TABLE IF EXISTS "pricing_adjustment";

CREATE TABLE "pricing_adjustment" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    model_id BIGINT NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    factor_ppm BIGINT NOT NULL CHECK (factor_ppm BETWEEN 0 AND 10000000),
    starts_at BIGINT NOT NULL,
    ends_at BIGINT NOT NULL,
    stopped_at BIGINT,
    created_at BIGINT NOT NULL,
    CHECK (created_at <= starts_at AND starts_at < ends_at),
    CHECK (stopped_at IS NULL OR (starts_at <= stopped_at AND stopped_at < ends_at))
);

DROP TABLE IF EXISTS "pricing_schedule";

CREATE TABLE "pricing_schedule" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    name TEXT NOT NULL,
    description TEXT,
    revision BIGINT NOT NULL CHECK (revision >= 0),
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    archived_at BIGINT,
    CHECK (length(name) BETWEEN 1 AND 120),
    CHECK (updated_at >= created_at),
    CHECK (archived_at IS NULL OR archived_at BETWEEN created_at AND updated_at),
    UNIQUE (name)
);

INSERT INTO "pricing_schedule"("id","name","description","revision","created_at","updated_at","archived_at") SELECT "id","name","description","revision","created_at","updated_at","archived_at" FROM phase1_keep_pricing_schedule;

DROP TABLE IF EXISTS "pricing_schedule_version";

CREATE TABLE "pricing_schedule_version" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    schedule_id BIGINT NOT NULL,
    effective_from BIGINT NOT NULL CHECK (effective_from >= 0),
    schema_version INTEGER NOT NULL CHECK (schema_version = 1),
    schedule_payload TEXT NOT NULL CHECK (octet_length(schedule_payload) <= 1048576 AND phase1_json_valid(schedule_payload) AND phase1_json_type(schedule_payload)='object'),
    canonical_sha256 BYTEA NOT NULL CHECK (octet_length(canonical_sha256)=32),
    cancelled_at BIGINT,
    cancellation_reason TEXT,
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    UNIQUE (schedule_id,id),
    UNIQUE (schedule_id,id,canonical_sha256),
    CHECK (created_at <= effective_from),
    CHECK ((cancelled_at IS NULL AND cancellation_reason IS NULL) OR
           (cancelled_at IS NOT NULL AND cancellation_reason IS NOT NULL AND
            cancelled_at >= created_at AND cancelled_at < effective_from AND length(cancellation_reason) BETWEEN 1 AND 500))
);

INSERT INTO "pricing_schedule_version"("id","schedule_id","effective_from","schema_version","schedule_payload","canonical_sha256","cancelled_at","cancellation_reason","created_at") SELECT "id","schedule_id","effective_from","schema_version","schedule_payload","canonical_sha256","cancelled_at","cancellation_reason","created_at" FROM phase1_keep_pricing_schedule_version;

DROP TABLE IF EXISTS "provider";

CREATE TABLE "provider" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    current_version_id BIGINT NOT NULL CHECK (current_version_id > 0),
    provider_key TEXT NOT NULL CHECK (length(provider_key) BETWEEN 1 AND 120),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    deleted_at BIGINT,
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at),
    UNIQUE (id, current_version_id)
);

INSERT INTO "provider"("id","current_version_id","provider_key","name","revision","deleted_at","created_at","updated_at") SELECT "id","current_version_id","provider_key","name","revision","deleted_at","created_at","updated_at" FROM phase1_keep_provider;

DROP TABLE IF EXISTS "provider_credential";

CREATE TABLE "provider_credential" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    provider_id BIGINT NOT NULL CHECK (provider_id > 0),
    description TEXT,
    key_mask TEXT NOT NULL CHECK (length(key_mask) BETWEEN 1 AND 128),
    secret_ciphertext BYTEA,
    secret_nonce BYTEA,
    secret_format_version INTEGER,
    secret_key_fingerprint TEXT,
    secret_hmac TEXT,
    is_enabled BOOLEAN NOT NULL,
    deleted_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    credential_form TEXT NOT NULL CHECK (credential_form IN ('API_KEY','VERTEX_SERVICE_ACCOUNT')),
    revision BIGINT NOT NULL CHECK (revision >= 1),
    UNIQUE (provider_id,id),
    UNIQUE (provider_id,id,credential_form),
    CHECK ((deleted_at IS NULL AND secret_ciphertext IS NOT NULL AND secret_nonce IS NOT NULL AND secret_format_version > 0 AND secret_key_fingerprint IS NOT NULL AND secret_hmac IS NOT NULL) OR (deleted_at IS NOT NULL AND is_enabled = FALSE AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL AND secret_hmac IS NULL))
);

INSERT INTO "provider_credential"("id","provider_id","description","key_mask","secret_ciphertext","secret_nonce","secret_format_version","secret_key_fingerprint","secret_hmac","is_enabled","deleted_at","created_at","updated_at","credential_form","revision") SELECT "id","provider_id","description","key_mask","secret_ciphertext","secret_nonce","secret_format_version","secret_key_fingerprint","secret_hmac","is_enabled","deleted_at","created_at","updated_at","credential_form","revision" FROM phase1_keep_provider_credential;

DROP TABLE IF EXISTS "provider_version";

CREATE TABLE "provider_version" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    provider_id BIGINT NOT NULL CHECK (provider_id > 0),
    is_enabled BOOLEAN NOT NULL,
    credential_selection_mode TEXT NOT NULL CHECK (credential_selection_mode IN ('QUEUE','RANDOM')),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    channel_type TEXT NOT NULL CHECK (channel_type IN ('OPENAI','ANTHROPIC','GEMINI','VERTEX_AI','OPENAI_COMPATIBLE','RESPONSES_COMPATIBLE','ANTHROPIC_COMPATIBLE','GEMINI_COMPATIBLE','DEEPSEEK','CLINEPASS','CLIPROXYAPI','SILICONFLOW','OPENROUTER','OPENCODE_ZEN','XAI','NEW_API')),
    config_structure_version INTEGER NOT NULL CHECK (config_structure_version IN (1,2)),
    config_json TEXT NOT NULL CHECK (length(config_json) <= 8192),
    CHECK (channel_type NOT IN ('XAI','NEW_API') OR config_structure_version = 2),
    UNIQUE (provider_id, id),
    UNIQUE (provider_id, id, channel_type)
);

INSERT INTO "provider_version"("id","provider_id","is_enabled","credential_selection_mode","created_at","channel_type","config_structure_version","config_json") SELECT "id","provider_id","is_enabled","credential_selection_mode","created_at","channel_type","config_structure_version","config_json" FROM phase1_keep_provider_version;

DROP TABLE IF EXISTS "rate_card";

CREATE TABLE "rate_card" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    name_key TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    description TEXT,
    billing_scene TEXT NOT NULL CHECK (billing_scene IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','HOSTED_IMAGE_TOOL')),
    currency_code TEXT NOT NULL CHECK (length(currency_code)=3),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    archived_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL
);

INSERT INTO "rate_card"("id","name_key","name","description","billing_scene","currency_code","revision","archived_at","created_at","updated_at") SELECT "id","name_key","name","description","billing_scene","currency_code","revision","archived_at","created_at","updated_at" FROM phase1_keep_rate_card;

DROP TABLE IF EXISTS "rate_card_version";

CREATE TABLE "rate_card_version" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    rate_card_id BIGINT NOT NULL,
    effective_from BIGINT NOT NULL CHECK (effective_from >= 0),
    pricing_schema_version BIGINT NOT NULL CHECK (pricing_schema_version = 4),
    pricing_payload TEXT NOT NULL CHECK (octet_length(pricing_payload) <= 3145728 AND phase1_json_valid(pricing_payload) AND phase1_json_type(pricing_payload)='object'),
    schedule_id BIGINT,
    canonical_sha256 BYTEA NOT NULL CHECK (octet_length(canonical_sha256)=32),
    cancelled_at BIGINT,
    cancellation_reason TEXT,
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    UNIQUE (rate_card_id,id),
    CHECK (created_at <= effective_from),
    CHECK ((cancelled_at IS NULL AND cancellation_reason IS NULL) OR (cancelled_at IS NOT NULL AND cancellation_reason IS NOT NULL AND cancelled_at >= created_at AND cancelled_at < effective_from AND length(cancellation_reason) BETWEEN 1 AND 500)),
    CHECK (COALESCE(CASE WHEN phase1_json_valid(pricing_payload) THEN ((schedule_id IS NULL AND phase1_json_type(pricing_payload,'$.standard')='object' AND phase1_json_type(pricing_payload,'$.scheduled')='null') OR (schedule_id IS NOT NULL AND phase1_json_type(pricing_payload,'$.standard')='null' AND phase1_json_type(pricing_payload,'$.scheduled')='object')) ELSE FALSE END,FALSE)),
    UNIQUE (id,schedule_id)
);

INSERT INTO "rate_card_version"("id","rate_card_id","effective_from","pricing_schema_version","pricing_payload","schedule_id","canonical_sha256","cancelled_at","cancellation_reason","created_at") SELECT "id","rate_card_id","effective_from","pricing_schema_version","pricing_payload","schedule_id","canonical_sha256","cancelled_at","cancellation_reason","created_at" FROM phase1_keep_rate_card_version;

DROP TABLE IF EXISTS "request_channel_api_snapshot";

CREATE TABLE "request_channel_api_snapshot" (
    request_record_id BIGINT PRIMARY KEY,
    provider_id BIGINT NOT NULL,
    provider_version_id BIGINT NOT NULL,
    channel_type TEXT NOT NULL,
    api_id TEXT NOT NULL,
    request_contract TEXT NOT NULL CHECK (rules_version <> 6 OR request_contract IN ('CHAT_COMPLETIONS','RESPONSES','IMAGES_GENERATIONS','IMAGES_EDITS','ANTHROPIC_MESSAGES','GEMINI_GENERATE_CONTENT','GEMINI_COUNT_TOKENS','OPENAI_EMBEDDINGS','COMPATIBLE_RERANK','SILICONFLOW_IMAGES','OPENROUTER_IMAGES','XAI_IMAGES_GENERATIONS','XAI_IMAGES_EDITS')),
    rules_version BIGINT NOT NULL CHECK (rules_version IN (3,4,5,6)),
    selection_reason TEXT NOT NULL,
    provider_credential_id BIGINT NOT NULL,
    credential_form TEXT NOT NULL,
    patch_snapshot_schema_version BIGINT,
    patch_snapshot_payload TEXT,
    patch_snapshot_sha256 BYTEA,
    actual_upstream_method TEXT NOT NULL,
    actual_upstream_url TEXT NOT NULL,
    actual_upstream_url_truncated BOOLEAN NOT NULL,
    actual_upstream_url_original_bytes BIGINT NOT NULL
);

DROP TABLE IF EXISTS "request_patch_variant";

CREATE TABLE "request_patch_variant" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    provider_id BIGINT NOT NULL,
    request_contract TEXT NOT NULL,
    model_id BIGINT,
    current_version_id BIGINT NOT NULL,
    current_suffix TEXT,
    revision BIGINT NOT NULL CHECK (revision >= 0),
    deleted_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    UNIQUE (id,current_version_id)
);

INSERT INTO "request_patch_variant"("id","provider_id","request_contract","model_id","current_version_id","current_suffix","revision","deleted_at","created_at","updated_at") SELECT "id","provider_id","request_contract","model_id","current_version_id","current_suffix","revision","deleted_at","created_at","updated_at" FROM phase1_keep_request_patch_variant;

DROP TABLE IF EXISTS "request_patch_variant_version";

CREATE TABLE "request_patch_variant_version" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    variant_id BIGINT NOT NULL,
    suffix TEXT,
    is_enabled BOOLEAN NOT NULL,
    expose_in_models BOOLEAN NOT NULL,
    rules_schema_version SMALLINT NOT NULL,
    rules_payload TEXT NOT NULL,
    payload_hash BYTEA NOT NULL,
    created_at BIGINT NOT NULL,
    UNIQUE (variant_id,id)
);

INSERT INTO "request_patch_variant_version"("id","variant_id","suffix","is_enabled","expose_in_models","rules_schema_version","rules_payload","payload_hash","created_at") SELECT "id","variant_id","suffix","is_enabled","expose_in_models","rules_schema_version","rules_payload","payload_hash","created_at" FROM phase1_keep_request_patch_variant_version;

DROP TABLE IF EXISTS "request_record";

CREATE TABLE "request_record" (
    record_id BIGINT PRIMARY KEY CHECK (record_id > 0),
    request_id TEXT NOT NULL UNIQUE,
    client_request_id TEXT,
    user_id BIGINT NOT NULL CHECK (user_id > 0),
    username_snapshot TEXT,
    api_key_id BIGINT NOT NULL,
    api_key_credential_id BIGINT NOT NULL,
    logical_model_id BIGINT,
    logical_model_version_id BIGINT,
    operation TEXT NOT NULL CHECK (operation IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS')),
    downstream_protocol TEXT NOT NULL CHECK (downstream_protocol IN ('OPENAI','RESPONSES','ANTHROPIC','GEMINI')),
    requested_model_name TEXT NOT NULL,
    requested_model_namespace TEXT NOT NULL CHECK (requested_model_namespace IN ('PHYSICAL','LOGICAL')),
    requested_model_variant TEXT NOT NULL CHECK (requested_model_variant IN ('BASE','SUFFIX')),
    status TEXT NOT NULL CHECK (status IN ('SUCCESS','ERROR','CANCELLED')),
    terminal_stage TEXT NOT NULL CHECK (terminal_stage IN ('PRE_DISPATCH','UPSTREAM','DOWNSTREAM_DELIVERY')),
    visibility TEXT NOT NULL CHECK (visibility IN ('not_visible','headers_committed','body_started','unknown')),
    error_code TEXT,
    received_at BIGINT NOT NULL,
    persisted_at BIGINT NOT NULL,
    total_duration_ms BIGINT NOT NULL,
    upstream_request_sent_after_ms BIGINT,
    first_response_body_after_ms BIGINT,
    first_token_after_ms BIGINT,
    evidence_schema_version BIGINT NOT NULL CHECK (evidence_schema_version = 21),
    evidence_content_sha256 BYTEA NOT NULL,
    canonical_request_sha256 BYTEA NOT NULL UNIQUE,
    CHECK ((evidence_schema_version=21 AND username_snapshot IS NOT NULL)
        OR (evidence_schema_version<>21 AND username_snapshot IS NULL))
);

DROP TABLE IF EXISTS "system_setting";

CREATE TABLE "system_setting" (
    setting_key TEXT PRIMARY KEY NOT NULL CHECK (setting_key IN ('user.max_keys_per_user','user.default_group_id')),
    value_json TEXT NOT NULL CHECK (octet_length(value_json)<=128 AND phase1_json_valid(value_json)),
    schema_version INTEGER NOT NULL CHECK(schema_version=1),
    revision BIGINT NOT NULL CHECK(revision>=0),
    updated_at BIGINT NOT NULL CHECK(updated_at>=0),
    CHECK(phase1_setting_valid(setting_key,value_json))
);

INSERT INTO "system_setting"("setting_key","value_json","schema_version","revision","updated_at") SELECT "setting_key","value_json","schema_version","revision","updated_at" FROM phase1_keep_system_setting;

DROP TABLE IF EXISTS "user_admission_policy";

CREATE TABLE "user_admission_policy" (
    user_id BIGINT PRIMARY KEY NOT NULL CHECK (user_id > 0),
    rate_limit_rpm INTEGER CHECK (rate_limit_rpm IS NULL OR rate_limit_rpm BETWEEN 1 AND 2147483647),
    max_concurrent_requests INTEGER CHECK (max_concurrent_requests IS NULL OR max_concurrent_requests BETWEEN 1 AND 2147483647),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at)
);

INSERT INTO "user_admission_policy"("user_id","rate_limit_rpm","max_concurrent_requests","revision","created_at","updated_at") SELECT "user_id","rate_limit_rpm","max_concurrent_requests","revision","created_at","updated_at" FROM phase1_keep_user_admission_policy;

DROP TABLE IF EXISTS "user_auth_session";

CREATE TABLE "user_auth_session" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    user_id BIGINT NOT NULL CHECK (user_id > 0),
    current_refresh_jti TEXT NOT NULL UNIQUE CHECK (length(current_refresh_jti) BETWEEN 1 AND 128),
    refresh_generation BIGINT NOT NULL CHECK (refresh_generation >= 0),
    signing_key_id TEXT NOT NULL CHECK (length(signing_key_id) BETWEEN 1 AND 128),
    credential_epoch TEXT NOT NULL CHECK (length(credential_epoch)=36 AND credential_epoch=lower(credential_epoch)),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    last_rotated_at BIGINT NOT NULL CHECK (last_rotated_at >= created_at),
    idle_expires_at BIGINT NOT NULL CHECK (idle_expires_at >= last_rotated_at),
    absolute_expires_at BIGINT NOT NULL CHECK (absolute_expires_at >= idle_expires_at),
    revoked_at BIGINT CHECK (revoked_at IS NULL OR revoked_at >= created_at),
    revoked_reason TEXT CHECK (revoked_reason IS NULL OR length(revoked_reason) BETWEEN 1 AND 128),
    CHECK ((revoked_at IS NULL) = (revoked_reason IS NULL))
);

INSERT INTO "user_auth_session"("id","user_id","current_refresh_jti","refresh_generation","signing_key_id","credential_epoch","created_at","last_rotated_at","idle_expires_at","absolute_expires_at","revoked_at","revoked_reason") SELECT "id","user_id","current_refresh_jti","refresh_generation","signing_key_id","credential_epoch","created_at","last_rotated_at","idle_expires_at","absolute_expires_at","revoked_at","revoked_reason" FROM phase1_keep_user_auth_session;

DROP TABLE IF EXISTS "user_group_member";

CREATE TABLE "user_group_member" (
    user_id BIGINT NOT NULL,
    group_id BIGINT NOT NULL,
    PRIMARY KEY (user_id,group_id)
);

INSERT INTO "user_group_member"("user_id","group_id") SELECT "user_id","group_id" FROM phase1_keep_user_group_member;

DROP TABLE IF EXISTS "user_totp_recovery_code";

CREATE TABLE "user_totp_recovery_code" (
    user_id BIGINT NOT NULL CHECK (user_id > 0),
    code_id TEXT NOT NULL CHECK (length(code_id)=4 AND code_id=upper(code_id) AND code_id ~ '^[0123456789ABCDEFGHJKMNPQRSTVWXYZ]+$'),
    code_verifier TEXT NOT NULL CHECK (length(code_verifier) BETWEEN 20 AND 1024),
    PRIMARY KEY (user_id,code_id)
);

INSERT INTO "user_totp_recovery_code"("user_id","code_id","code_verifier") SELECT "user_id","code_id","code_verifier" FROM phase1_keep_user_totp_recovery_code;

DROP TABLE IF EXISTS "users";

CREATE TABLE "users" (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    username TEXT COLLATE "C" NOT NULL UNIQUE
        CHECK (length(username) BETWEEN 1 AND 64 AND username ~ '^[a-z0-9_-]+$'),
    nickname TEXT NOT NULL CHECK (length(btrim(nickname,
        (chr(9)||chr(10)||chr(11)||chr(12)||chr(13)||chr(32)||chr(133)||chr(160)||chr(5760)||chr(8192)||chr(8193)||chr(8194)||chr(8195)||chr(8196)||chr(8197)||chr(8198)||chr(8199)||chr(8200)||chr(8201)||chr(8202)||chr(8232)||chr(8233)||chr(8239)||chr(8287)||chr(12288)))) > 0),
    is_enabled BOOLEAN NOT NULL CHECK (is_enabled IN (FALSE,TRUE)),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at),
    role TEXT NOT NULL DEFAULT 'user'
        CHECK (role IN ('admin','manager','user') AND (role <> 'admin' OR is_enabled = TRUE)),
    password_verifier TEXT CHECK (password_verifier IS NULL OR
        (length(password_verifier) BETWEEN 20 AND 1024 AND substr(password_verifier,1,10)='$argon2id$')),
    credential_epoch TEXT NOT NULL CHECK (length(credential_epoch)=36 AND credential_epoch=lower(credential_epoch)),
    credential_revision BIGINT NOT NULL DEFAULT 0 CHECK (credential_revision >= 0),
    UNIQUE (id,username),
    CHECK ((password_verifier IS NULL AND role='user' AND credential_revision=0) OR (password_verifier IS NOT NULL AND credential_revision>=1))
);

INSERT INTO "users"("id","username","nickname","is_enabled","revision","created_at","updated_at","role","password_verifier","credential_epoch","credential_revision") SELECT "id","username","nickname","is_enabled","revision","created_at","updated_at","role","password_verifier","credential_epoch","credential_revision" FROM phase1_keep_users;

UPDATE "credit_balance_projection" SET "revision"=(SELECT k."revision" FROM phase1_keep_credit_balance_projection k WHERE k."credit_account_id"="credit_balance_projection"."credit_account_id"),"available_amount_picos"=(SELECT k."available_amount_picos" FROM phase1_keep_credit_balance_projection k WHERE k."credit_account_id"="credit_balance_projection"."credit_account_id"),"consumed_amount_picos"=(SELECT k."consumed_amount_picos" FROM phase1_keep_credit_balance_projection k WHERE k."credit_account_id"="credit_balance_projection"."credit_account_id"),"unknown_exposure_count"=(SELECT k."unknown_exposure_count" FROM phase1_keep_credit_balance_projection k WHERE k."credit_account_id"="credit_balance_projection"."credit_account_id"),"updated_at"=(SELECT k."updated_at" FROM phase1_keep_credit_balance_projection k WHERE k."credit_account_id"="credit_balance_projection"."credit_account_id");

UPDATE "credit_replenishment_plan" SET "revision"=(SELECT k."revision" FROM phase1_keep_credit_replenishment_plan k WHERE k."id"="credit_replenishment_plan"."id"),"enabled"=(SELECT k."enabled" FROM phase1_keep_credit_replenishment_plan k WHERE k."id"="credit_replenishment_plan"."id"),"next_scheduled_at"=(SELECT k."next_scheduled_at" FROM phase1_keep_credit_replenishment_plan k WHERE k."id"="credit_replenishment_plan"."id"),"updated_at"=(SELECT k."updated_at" FROM phase1_keep_credit_replenishment_plan k WHERE k."id"="credit_replenishment_plan"."id");

UPDATE user_totp SET enabled_at=(SELECT k.enabled_at FROM phase1_keep_user_totp k WHERE k.user_id=user_totp.user_id);

DELETE FROM model_billing_profile;

INSERT INTO model_billing_profile("id","model_id","billing_scene","current_version_id","revision","created_at","updated_at") SELECT "id","model_id","billing_scene","current_version_id","revision","created_at","updated_at" FROM phase1_keep_model_billing_profile;

DROP TABLE "api_key_version";

DROP TABLE "api_key_version_acl_rule";

DROP TABLE "pricing_schedule_exclude_date";

DROP TABLE "pricing_schedule_include_date";

DROP TABLE "pricing_schedule_interval";

DROP TABLE "pricing_schedule_rule";

DROP TABLE "rate_card_schedule_ref";

DROP TABLE "rate_image_spec_price";

DROP TABLE "rate_price_band";

DROP TABLE "rate_price_item";

DROP TABLE "rate_price_profile";

DROP TABLE "rate_schedule_window";

DROP TABLE "user_key_policy";

DROP TABLE "user_model_access_policy";

-- PHASE1_RESTORE_CONSTRAINTS
CREATE UNIQUE INDEX uq_cost_component_rate_card_identity
ON cost_component(request_record_id,component_ordinal,rate_card_id,rate_card_version_id);
ALTER TABLE user_admission_policy ADD FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;
ALTER TABLE user_group_member ADD FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;
ALTER TABLE user_group_member ADD FOREIGN KEY (group_id) REFERENCES user_group(id) ON DELETE RESTRICT;

ALTER TABLE "cost_component" ADD FOREIGN KEY (request_record_id,component_ordinal) REFERENCES request_execution_component(request_record_id,component_ordinal) ON DELETE CASCADE;

ALTER TABLE "api_key" ADD FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE "api_key_credential" ADD FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT;

ALTER TABLE "cost_component_schedule_ref" ADD FOREIGN KEY (request_record_id,component_ordinal,rate_card_id,rate_card_version_id)
        REFERENCES cost_component(request_record_id,component_ordinal,rate_card_id,rate_card_version_id) ON DELETE RESTRICT;

ALTER TABLE "cost_component_schedule_ref" ADD FOREIGN KEY (rate_card_version_id,schedule_id) REFERENCES rate_card_version(id,schedule_id) ON DELETE RESTRICT;

ALTER TABLE "cost_component_schedule_ref" ADD FOREIGN KEY (schedule_id,schedule_version_id,schedule_sha256)
        REFERENCES pricing_schedule_version(schedule_id,id,canonical_sha256) ON DELETE RESTRICT;

ALTER TABLE "cost_fact" ADD FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "logical_model_version" ADD FOREIGN KEY (logical_model_id) REFERENCES logical_model(id) ON DELETE RESTRICT;

ALTER TABLE "logical_model_version" ADD FOREIGN KEY (target_model_id) REFERENCES model(id) ON DELETE RESTRICT;

ALTER TABLE "model_billing_profile_version" ADD FOREIGN KEY (model_id,profile_id) REFERENCES model_billing_profile(model_id,id) ON DELETE RESTRICT;

ALTER TABLE "model_billing_profile_version" ADD FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT;

ALTER TABLE "model_version" ADD FOREIGN KEY (provider_id,model_id) REFERENCES model(provider_id,id) ON DELETE RESTRICT;

ALTER TABLE "model_version" ADD FOREIGN KEY (provider_id,default_image_tool_model_id) REFERENCES model(provider_id,id) ON DELETE RESTRICT;

ALTER TABLE "pricing_adjustment" ADD FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT;

ALTER TABLE "pricing_schedule_version" ADD FOREIGN KEY (schedule_id) REFERENCES pricing_schedule(id) ON DELETE RESTRICT;

ALTER TABLE "provider" ADD FOREIGN KEY (id, current_version_id) REFERENCES provider_version(provider_id, id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE "provider_credential" ADD FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT;

ALTER TABLE "provider_version" ADD FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT;

ALTER TABLE "rate_card_version" ADD FOREIGN KEY (schedule_id) REFERENCES pricing_schedule(id) ON DELETE RESTRICT;

ALTER TABLE "rate_card_version" ADD FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT;

ALTER TABLE "request_channel_api_snapshot" ADD FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "request_channel_api_snapshot" ADD FOREIGN KEY (provider_id,provider_version_id,channel_type) REFERENCES provider_version(provider_id,id,channel_type);

ALTER TABLE "request_channel_api_snapshot" ADD FOREIGN KEY (provider_id,provider_credential_id,credential_form) REFERENCES provider_credential(provider_id,id,credential_form);

ALTER TABLE "request_patch_variant" ADD FOREIGN KEY (id,current_version_id) REFERENCES request_patch_variant_version(variant_id,id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE "request_patch_variant" ADD FOREIGN KEY (provider_id) REFERENCES provider(id);

ALTER TABLE "request_patch_variant" ADD FOREIGN KEY (provider_id,model_id) REFERENCES model(provider_id,id);

ALTER TABLE "request_patch_variant_version" ADD FOREIGN KEY (variant_id) REFERENCES request_patch_variant(id) ON DELETE RESTRICT;

ALTER TABLE "request_record" ADD FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE "request_record" ADD FOREIGN KEY (user_id,username_snapshot) REFERENCES users(id,username) ON DELETE RESTRICT;

ALTER TABLE "request_record" ADD FOREIGN KEY (api_key_id,user_id) REFERENCES api_key(id,user_id) ON DELETE RESTRICT;

ALTER TABLE "request_record" ADD FOREIGN KEY (api_key_id,api_key_credential_id) REFERENCES api_key_credential(api_key_id,id);

ALTER TABLE "request_record" ADD FOREIGN KEY (logical_model_id,logical_model_version_id)
        REFERENCES logical_model_version(logical_model_id,id);

ALTER TABLE "user_auth_session" ADD FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE "user_totp_recovery_code" ADD FOREIGN KEY (user_id) REFERENCES user_totp(user_id) ON DELETE RESTRICT;

ALTER TABLE "cost_issue" ADD CONSTRAINT "cost_issue_request_record_id_component_ordinal_fkey" FOREIGN KEY (request_record_id, component_ordinal) REFERENCES cost_component(request_record_id, component_ordinal) ON DELETE CASCADE;

ALTER TABLE "cost_line" ADD CONSTRAINT "cost_line_request_record_id_component_ordinal_fkey" FOREIGN KEY (request_record_id, component_ordinal) REFERENCES cost_component(request_record_id, component_ordinal) ON DELETE CASCADE;

ALTER TABLE "cost_usd_component" ADD CONSTRAINT "cost_usd_component_kind_fkey" FOREIGN KEY (request_record_id, amount_kind) REFERENCES cost_usd_fact(request_record_id, amount_kind) ON DELETE CASCADE;

ALTER TABLE "cost_usd_fact" ADD CONSTRAINT "cost_usd_fact_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES cost_fact(request_record_id) ON DELETE CASCADE;

ALTER TABLE "credit_account" ADD CONSTRAINT "credit_account_user_id_fkey" FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE "credit_adjustment_receipt" ADD CONSTRAINT "credit_adjustment_receipt_credit_account_id_fkey" FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT;

ALTER TABLE "credit_balance_projection" ADD CONSTRAINT "credit_balance_projection_credit_account_id_fkey" FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT;

ALTER TABLE "credit_replenishment_cycle" ADD CONSTRAINT "credit_replenishment_cycle_credit_account_id_fkey" FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT;

ALTER TABLE "credit_replenishment_cycle" ADD CONSTRAINT "credit_replenishment_cycle_plan_version_id_fkey" FOREIGN KEY (plan_version_id) REFERENCES credit_replenishment_plan_version(id) ON DELETE RESTRICT;

ALTER TABLE "credit_replenishment_plan" ADD CONSTRAINT "credit_replenishment_plan_credit_account_id_fkey" FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT;

ALTER TABLE "credit_replenishment_plan_version" ADD CONSTRAINT "credit_replenishment_plan_version_plan_id_fkey" FOREIGN KEY (plan_id) REFERENCES credit_replenishment_plan(id) ON DELETE RESTRICT;

ALTER TABLE "credit_settlement" ADD CONSTRAINT "credit_settlement_credit_account_id_fkey" FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT;

ALTER TABLE "credit_settlement" ADD CONSTRAINT "credit_settlement_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "credit_settlement_component" ADD CONSTRAINT "credit_settlement_component_request_record_id_component_or_fkey" FOREIGN KEY (request_record_id, component_ordinal) REFERENCES cost_component(request_record_id, component_ordinal) ON DELETE CASCADE;

ALTER TABLE "credit_settlement_component" ADD CONSTRAINT "credit_settlement_component_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES credit_settlement(request_record_id) ON DELETE CASCADE;

ALTER TABLE "credit_transaction" ADD CONSTRAINT "credit_transaction_credit_account_id_fkey" FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT;

ALTER TABLE "credit_transaction" ADD CONSTRAINT "credit_transaction_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE RESTRICT;

ALTER TABLE "diagnostic_settings" ADD CONSTRAINT "diagnostic_settings_default_api_key_id_fkey" FOREIGN KEY (default_api_key_id) REFERENCES api_key(id) ON DELETE SET NULL;

ALTER TABLE "fx_rate_fact" ADD CONSTRAINT "fx_rate_fact_observation_id_fkey" FOREIGN KEY (observation_id) REFERENCES fx_rate_observation(id) ON DELETE RESTRICT;

ALTER TABLE "logical_model" ADD CONSTRAINT "fk_logical_current_version" FOREIGN KEY (id, current_version_id) REFERENCES logical_model_version(logical_model_id, id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE "logical_model_version_capability" ADD CONSTRAINT "logical_model_version_capability_logical_model_version_id_fkey" FOREIGN KEY (logical_model_version_id) REFERENCES logical_model_version(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE "model" ADD CONSTRAINT "fk_model_current_version" FOREIGN KEY (id, current_version_id) REFERENCES model_version(model_id, id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE "model" ADD CONSTRAINT "model_provider_id_fkey" FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT;

ALTER TABLE "model_billing_profile" ADD CONSTRAINT "fk_billing_profile_current_version" FOREIGN KEY (id, current_version_id) REFERENCES model_billing_profile_version(profile_id, id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE "model_billing_profile" ADD CONSTRAINT "model_billing_profile_model_id_fkey" FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT;

ALTER TABLE "model_version_capability" ADD CONSTRAINT "model_version_capability_model_version_id_fkey" FOREIGN KEY (model_version_id) REFERENCES model_version(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE "operation_audit" ADD CONSTRAINT "operation_audit_first_stage" FOREIGN KEY (id, first_stage_sequence) REFERENCES operation_audit_stage(operation_id, sequence) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE "operation_audit" ADD CONSTRAINT "operation_audit_parent_operation_id_fkey" FOREIGN KEY (parent_operation_id) REFERENCES operation_audit(id);

ALTER TABLE "operation_audit_stage" ADD CONSTRAINT "operation_audit_stage_operation_id_fkey" FOREIGN KEY (operation_id) REFERENCES operation_audit(id);

ALTER TABLE "operations_event_stage" ADD CONSTRAINT "operations_event_stage_event_id_fkey" FOREIGN KEY (event_id) REFERENCES operations_event(id) ON DELETE CASCADE;

ALTER TABLE "operations_notification_admission" ADD CONSTRAINT "operations_notification_admission_event_id_fkey" FOREIGN KEY (event_id) REFERENCES operations_event(id) ON DELETE CASCADE;

ALTER TABLE "operations_notification_attempt" ADD CONSTRAINT "operations_notification_attempt_notification_id_fkey" FOREIGN KEY (notification_id) REFERENCES operations_notification_outbox(id) ON DELETE CASCADE;

ALTER TABLE "operations_notification_outbox" ADD CONSTRAINT "operations_notification_outbox_event_id_fkey" FOREIGN KEY (event_id) REFERENCES operations_event(id);

ALTER TABLE "operations_notification_outbox" ADD CONSTRAINT "operations_notification_outbox_id_fkey" FOREIGN KEY (id) REFERENCES operations_notification_admission(id) ON DELETE CASCADE;

ALTER TABLE "request_artifact" ADD CONSTRAINT "request_artifact_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "request_diagnostic" ADD CONSTRAINT "request_diagnostic_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "request_diagnostic_context" ADD CONSTRAINT "request_diagnostic_context_model_id_model_version_id_fkey" FOREIGN KEY (model_id, model_version_id) REFERENCES model_version(model_id, id);

ALTER TABLE "request_diagnostic_context" ADD CONSTRAINT "request_diagnostic_context_provider_id_provider_credential_fkey" FOREIGN KEY (provider_id, provider_credential_id, credential_form) REFERENCES provider_credential(provider_id, id, credential_form);

ALTER TABLE "request_diagnostic_context" ADD CONSTRAINT "request_diagnostic_context_provider_id_provider_version_id_fkey" FOREIGN KEY (provider_id, provider_version_id, channel_type) REFERENCES provider_version(provider_id, id, channel_type);

ALTER TABLE "request_diagnostic_context" ADD CONSTRAINT "request_diagnostic_context_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "request_execution_component" ADD CONSTRAINT "request_execution_component_billing_profile_id_billing_pro_fkey" FOREIGN KEY (billing_profile_id, billing_profile_version_id) REFERENCES model_billing_profile_version(profile_id, id);

ALTER TABLE "request_execution_component" ADD CONSTRAINT "request_execution_component_model_id_model_version_id_fkey" FOREIGN KEY (model_id, model_version_id) REFERENCES model_version(model_id, id);

ALTER TABLE "request_execution_component" ADD CONSTRAINT "request_execution_component_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "request_image_result" ADD CONSTRAINT "request_image_result_request_record_id_component_ordinal_fkey" FOREIGN KEY (request_record_id, component_ordinal) REFERENCES request_execution_component(request_record_id, component_ordinal) ON DELETE CASCADE;

ALTER TABLE "request_image_spec" ADD CONSTRAINT "request_image_spec_request_record_id_component_ordinal_res_fkey" FOREIGN KEY (request_record_id, component_ordinal, result_ordinal) REFERENCES request_image_result(request_record_id, component_ordinal, result_ordinal) ON DELETE CASCADE;

ALTER TABLE "request_record_detail" ADD CONSTRAINT "request_record_detail_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "request_sensitive_content_summary" ADD CONSTRAINT "request_sensitive_content_summary_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "request_transform_issue_projection" ADD CONSTRAINT "request_transform_issue_projection_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "request_transform_segment_projection" ADD CONSTRAINT "request_transform_segment_projection_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "request_usage_fact" ADD CONSTRAINT "request_usage_fact_request_record_id_fkey" FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE;

ALTER TABLE "request_usage_quantity" ADD CONSTRAINT "request_usage_quantity_request_record_id_component_ordinal_fkey" FOREIGN KEY (request_record_id, component_ordinal) REFERENCES request_execution_component(request_record_id, component_ordinal) ON DELETE CASCADE;

ALTER TABLE "user_group_model_rule" ADD CONSTRAINT "user_group_model_rule_group_id_fkey" FOREIGN KEY (group_id) REFERENCES user_group(id) ON DELETE RESTRICT;

ALTER TABLE "user_group_model_rule" ADD CONSTRAINT "user_group_model_rule_logical_model_id_fkey" FOREIGN KEY (logical_model_id) REFERENCES logical_model(id) ON DELETE RESTRICT;

ALTER TABLE "user_group_model_rule" ADD CONSTRAINT "user_group_model_rule_model_id_fkey" FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT;

ALTER TABLE "user_group_model_rule" ADD CONSTRAINT "user_group_model_rule_provider_id_fkey" FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT;

ALTER TABLE "user_sensitive_content_policy" ADD CONSTRAINT "user_sensitive_content_policy_user_id_fkey" FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE "user_totp" ADD CONSTRAINT "user_totp_user_id_fkey" FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT;



CREATE INDEX idx_api_key_user ON api_key(user_id,id);

CREATE UNIQUE INDEX uq_api_key_active_credential ON api_key_credential(api_key_id) WHERE revoked_at IS NULL;

CREATE UNIQUE INDEX uq_api_key_active_hash ON api_key_credential(api_key_hash) WHERE api_key_hash IS NOT NULL;

CREATE INDEX idx_pricing_schedule_version_effective ON pricing_schedule_version(schedule_id,effective_from);

CREATE UNIQUE INDEX uq_pricing_schedule_effective_live ON pricing_schedule_version(schedule_id,effective_from) WHERE cancelled_at IS NULL;

CREATE UNIQUE INDEX uq_provider_live_key ON provider(provider_key) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_provider_live_name ON provider(name) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_rate_card_effective_live ON rate_card_version(rate_card_id,effective_from) WHERE cancelled_at IS NULL;

CREATE INDEX idx_rate_card_effective ON rate_card_version(rate_card_id,effective_from DESC,created_at DESC,id DESC);

CREATE UNIQUE INDEX uq_request_patch_variant_scope
ON request_patch_variant(provider_id,request_contract,COALESCE(model_id,0),COALESCE(current_suffix,''))
WHERE deleted_at IS NULL;

CREATE INDEX idx_request_record_api_key ON request_record(api_key_id,received_at DESC,record_id DESC);

CREATE INDEX idx_request_record_api_key_completed_at
ON request_record(api_key_id,(received_at+total_duration_ms));

CREATE INDEX idx_request_record_completed_at_api_key
ON request_record((received_at+total_duration_ms),api_key_id);

CREATE INDEX idx_request_record_completed_at_user
ON request_record((received_at+total_duration_ms),user_id,record_id);

CREATE INDEX idx_request_record_received ON request_record(received_at DESC,record_id DESC);

CREATE INDEX idx_request_record_user_completed_at
ON request_record(user_id,(received_at+total_duration_ms),record_id);

CREATE INDEX idx_request_record_user_received_at
ON request_record(user_id,received_at,record_id);

CREATE INDEX idx_user_auth_session_user_idle ON user_auth_session(user_id,idle_expires_at,id);

CREATE INDEX idx_user_group_member_group ON user_group_member(group_id,user_id);

CREATE UNIQUE INDEX uq_users_single_admin ON users(role) WHERE role='admin';

DROP FUNCTION guard_rate_card_schedule_ref_insert();

DROP FUNCTION guard_sealed_pricing_schedule_insert();

DROP FUNCTION guard_v3_legacy_window();

DROP FUNCTION guard_v3_price_profile();

CREATE OR REPLACE FUNCTION public.guard_accounting_cost_component_graph()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF EXISTS (SELECT 1 FROM cost_fact f WHERE f.request_record_id=NEW.request_record_id AND f.schema_version=7)
AND NOT EXISTS (
    SELECT 1 FROM request_execution_component e
    JOIN model_billing_profile p ON p.id=e.billing_profile_id
    JOIN model_billing_profile_version v ON v.id=e.billing_profile_version_id AND v.profile_id=p.id
    WHERE e.request_record_id=NEW.request_record_id AND e.component_ordinal=NEW.component_ordinal
      AND e.model_id=v.model_id AND e.billing_scene=p.billing_scene AND NEW.billing_scene=p.billing_scene
      AND NEW.billing_mode=v.accounting_mode
      AND NEW.billing_mode IN ('VALUATION_ONLY','WALLET_ONLY','COST_ONLY','WALLET_AND_COST')
      AND NEW.status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED')
      AND ((NEW.rate_card_id IS NULL AND NEW.rate_card_version_id IS NULL AND NEW.currency_code IS NULL AND NEW.price_profile IS NULL)
           OR EXISTS (SELECT 1 FROM rate_card r JOIN rate_card_version rv ON rv.rate_card_id=r.id
                      WHERE r.id=NEW.rate_card_id AND rv.id=NEW.rate_card_version_id
                        AND r.id=v.rate_card_id AND r.billing_scene=NEW.billing_scene
                        AND r.currency_code=NEW.currency_code))
) THEN RAISE EXCEPTION 'accounting component or schema mismatch'; END IF;
    RETURN NEW;
END $function$
;

CREATE OR REPLACE FUNCTION public.guard_accounting_credit_settlement_graph()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM cost_fact f
    JOIN request_record r ON r.record_id=f.request_record_id
    JOIN credit_account a ON a.id=NEW.credit_account_id AND a.user_id=r.user_id
    WHERE f.request_record_id=NEW.request_record_id AND r.api_key_id=NEW.api_key_id
      AND a.currency_code=NEW.account_currency_code
      AND ((NEW.schema_version=2 AND f.schema_version IN (4,5)) OR
           (NEW.schema_version=3 AND f.schema_version=7
            AND EXISTS (SELECT 1 FROM cost_component c WHERE c.request_record_id=f.request_record_id
                        AND c.billing_mode IN ('WALLET_ONLY','WALLET_AND_COST'))))) THEN
        RAISE EXCEPTION 'accounting component or schema mismatch';
    END IF;
    RETURN NEW;
END $function$
;

CREATE OR REPLACE FUNCTION public.guard_accounting_immutable_cost_component()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=7) THEN RAISE EXCEPTION 'accounting evidence is immutable'; END IF;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $function$
;

CREATE OR REPLACE FUNCTION public.guard_accounting_immutable_cost_fact()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF OLD.schema_version=7 THEN RAISE EXCEPTION 'accounting evidence is immutable'; END IF;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $function$
;

CREATE OR REPLACE FUNCTION public.guard_accounting_immutable_cost_issue()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=7) THEN RAISE EXCEPTION 'accounting evidence is immutable'; END IF;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $function$
;

CREATE OR REPLACE FUNCTION public.guard_accounting_immutable_cost_line()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=7) THEN RAISE EXCEPTION 'accounting evidence is immutable'; END IF;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $function$
;

CREATE OR REPLACE FUNCTION public.guard_accounting_immutable_request_record()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF OLD.evidence_schema_version=21 THEN
        RAISE EXCEPTION 'accounting evidence is immutable';
    END IF;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $function$
;

CREATE OR REPLACE FUNCTION public.guard_cost_component_schedule_ref_v5()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM cost_fact f JOIN rate_card_version v ON v.id=NEW.rate_card_version_id
                   WHERE f.request_record_id=NEW.request_record_id AND f.schema_version=7
                     AND v.pricing_schema_version=4) THEN
        RAISE EXCEPTION 'schedule cost reference requires CostFact V7 and Rate Card V4';
    END IF;
    RETURN NEW;
END $function$
;

CREATE OR REPLACE FUNCTION public.guard_cost_fact_evidence_version()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM request_record r WHERE r.record_id=NEW.request_record_id
                   AND (r.evidence_schema_version=21 AND NEW.schema_version=7)) THEN
        RAISE EXCEPTION 'CostFact schema does not match Evidence';
    END IF;
    RETURN NEW;
END $function$
;

CREATE OR REPLACE FUNCTION public.guard_pricing_schedule_version_mutation()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF TG_OP = 'DELETE' THEN RAISE EXCEPTION 'pricing_schedule_version is immutable'; END IF;
    IF OLD.cancelled_at IS NOT NULL OR NEW.id IS DISTINCT FROM OLD.id
       OR NEW.schedule_id IS DISTINCT FROM OLD.schedule_id
       OR NEW.effective_from IS DISTINCT FROM OLD.effective_from OR NEW.schedule_payload IS DISTINCT FROM OLD.schedule_payload OR NEW.schema_version IS DISTINCT FROM OLD.schema_version
       OR NEW.canonical_sha256 IS DISTINCT FROM OLD.canonical_sha256 OR NEW.created_at IS DISTINCT FROM OLD.created_at
       OR NEW.cancelled_at IS NULL OR NEW.cancellation_reason IS NULL THEN
        RAISE EXCEPTION 'pricing_schedule_version content is immutable';
    END IF;
    RETURN NEW;
END $function$
;

CREATE OR REPLACE FUNCTION public.guard_user_login_role()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF NEW.role<>OLD.role AND (
        OLD.role='admin' OR NEW.role='admin'
        OR NEW.revision<>OLD.revision+1 OR NEW.credential_revision<>OLD.credential_revision+1
        OR NEW.credential_epoch=OLD.credential_epoch
        OR NEW.updated_at<OLD.updated_at
        OR NEW.password_verifier IS DISTINCT FROM OLD.password_verifier
        OR NEW.nickname IS DISTINCT FROM OLD.nickname OR NEW.is_enabled IS DISTINCT FROM OLD.is_enabled) THEN
        RAISE EXCEPTION 'role change requires both revisions and a new credential epoch';
    END IF;
    IF OLD.role='admin' AND NOT NEW.is_enabled THEN RAISE EXCEPTION 'admin cannot be disabled'; END IF;
    IF OLD.role IN ('user','manager') AND OLD.is_enabled AND NOT NEW.is_enabled
        AND NEW.credential_epoch=OLD.credential_epoch THEN
        RAISE EXCEPTION 'disabling User requires a new credential epoch';
    END IF;
    RETURN NEW;
END $function$
;

CREATE OR REPLACE FUNCTION public.r102_provider_credential_lifecycle()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF NOT (
        NEW.id = OLD.id AND NEW.provider_id = OLD.provider_id AND NEW.credential_form = OLD.credential_form
        AND NEW.key_mask = OLD.key_mask
        AND NEW.created_at = OLD.created_at AND NEW.updated_at >= OLD.updated_at
        AND (
            (OLD.deleted_at IS NULL AND NEW.deleted_at IS NULL AND (
                NEW.secret_hmac = OLD.secret_hmac OR (
                    NEW.description IS NOT DISTINCT FROM OLD.description AND NEW.is_enabled = OLD.is_enabled
                    AND OLD.secret_ciphertext IS NOT NULL AND OLD.secret_nonce IS NOT NULL
                    AND OLD.secret_format_version IS NOT NULL AND OLD.secret_key_fingerprint IS NOT NULL AND OLD.secret_hmac IS NOT NULL
                    AND NEW.secret_ciphertext IS NOT NULL AND NEW.secret_nonce IS NOT NULL
                    AND NEW.secret_format_version IS NOT NULL AND NEW.secret_key_fingerprint IS NOT NULL AND NEW.secret_hmac IS NOT NULL
                    AND (NEW.secret_ciphertext <> OLD.secret_ciphertext OR NEW.secret_nonce <> OLD.secret_nonce
                         OR NEW.secret_format_version <> OLD.secret_format_version OR NEW.secret_key_fingerprint <> OLD.secret_key_fingerprint)
                )
            )) OR
            (OLD.deleted_at IS NULL AND NEW.deleted_at IS NOT NULL AND NEW.is_enabled = FALSE
             AND NEW.secret_ciphertext IS NULL AND NEW.secret_nonce IS NULL AND NEW.secret_format_version IS NULL
             AND NEW.secret_key_fingerprint IS NULL AND NEW.secret_hmac IS NULL)
        )
    ) THEN
        RAISE EXCEPTION 'Provider Credential identity or Secret cannot be replaced' USING ERRCODE='23000';
    END IF;
    RETURN NEW;
END
$function$
;

CREATE TRIGGER trg_user_key_owner_immutable BEFORE UPDATE OF user_id ON public.api_key FOR EACH ROW EXECUTE FUNCTION guard_user_key_owner_immutable();

CREATE TRIGGER trg_accounting_cost_component_graph BEFORE INSERT ON public.cost_component FOR EACH ROW EXECUTE FUNCTION guard_accounting_cost_component_graph();

CREATE TRIGGER trg_accounting_immutable_cost_component BEFORE DELETE OR UPDATE ON public.cost_component FOR EACH ROW EXECUTE FUNCTION guard_accounting_immutable_cost_component();

CREATE TRIGGER trg_cost_component_schedule_ref_immutable BEFORE DELETE OR UPDATE ON public.cost_component_schedule_ref FOR EACH ROW EXECUTE FUNCTION guard_immutable_pricing_schedule_child();

CREATE TRIGGER trg_cost_component_schedule_ref_v5 BEFORE INSERT ON public.cost_component_schedule_ref FOR EACH ROW EXECUTE FUNCTION guard_cost_component_schedule_ref_v5();

CREATE TRIGGER trg_accounting_immutable_cost_fact BEFORE DELETE OR UPDATE ON public.cost_fact FOR EACH ROW EXECUTE FUNCTION guard_accounting_immutable_cost_fact();

CREATE TRIGGER trg_cost_fact_matches_evidence BEFORE INSERT ON public.cost_fact FOR EACH ROW EXECUTE FUNCTION guard_cost_fact_evidence_version();

CREATE TRIGGER trg_accounting_immutable_cost_issue BEFORE DELETE OR UPDATE ON public.cost_issue FOR EACH ROW EXECUTE FUNCTION guard_accounting_immutable_cost_issue();

CREATE TRIGGER trg_accounting_immutable_cost_line BEFORE DELETE OR UPDATE ON public.cost_line FOR EACH ROW EXECUTE FUNCTION guard_accounting_immutable_cost_line();

CREATE TRIGGER trg_immutable_cost_usd_component BEFORE DELETE OR UPDATE ON public.cost_usd_component FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();

CREATE TRIGGER trg_immutable_cost_usd_fact BEFORE DELETE OR UPDATE ON public.cost_usd_fact FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();

CREATE TRIGGER trg_user_replenishment_cycle_immutable BEFORE DELETE OR UPDATE ON public.credit_replenishment_cycle FOR EACH ROW EXECUTE FUNCTION guard_user_replenishment_cycle_immutable();

CREATE TRIGGER trg_accounting_credit_settlement_graph BEFORE INSERT ON public.credit_settlement FOR EACH ROW EXECUTE FUNCTION guard_accounting_credit_settlement_graph();

CREATE TRIGGER trg_accounting_immutable_credit_settlement BEFORE DELETE OR UPDATE ON public.credit_settlement FOR EACH ROW EXECUTE FUNCTION guard_accounting_immutable_credit_settlement();

CREATE TRIGGER trg_accounting_credit_settlement_component_graph BEFORE INSERT ON public.credit_settlement_component FOR EACH ROW EXECUTE FUNCTION guard_accounting_credit_settlement_component_graph();

CREATE TRIGGER trg_accounting_immutable_credit_settlement_component BEFORE DELETE OR UPDATE ON public.credit_settlement_component FOR EACH ROW EXECUTE FUNCTION guard_accounting_immutable_credit_settlement_component();

CREATE TRIGGER trg_immutable_logical_version BEFORE DELETE OR UPDATE ON public.logical_model_version FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();

CREATE TRIGGER trg_billing_binding_scene BEFORE INSERT ON public.model_billing_profile_version FOR EACH ROW EXECUTE FUNCTION r102_validate_billing_binding_scene();

CREATE TRIGGER trg_immutable_billing_version BEFORE DELETE OR UPDATE ON public.model_billing_profile_version FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();

CREATE TRIGGER trg_immutable_model_version BEFORE DELETE OR UPDATE ON public.model_version FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();

CREATE TRIGGER trg_pricing_schedule_version_immutable BEFORE DELETE OR UPDATE ON public.pricing_schedule_version FOR EACH ROW EXECUTE FUNCTION guard_pricing_schedule_version_mutation();

CREATE TRIGGER trg_provider_credential_lifecycle BEFORE UPDATE ON public.provider_credential FOR EACH ROW EXECUTE FUNCTION r102_provider_credential_lifecycle();

CREATE TRIGGER trg_provider_credential_no_delete BEFORE DELETE ON public.provider_credential FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();

CREATE TRIGGER trg_immutable_provider_version BEFORE DELETE OR UPDATE ON public.provider_version FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();

CREATE TRIGGER trg_immutable_channel_snapshot BEFORE DELETE OR UPDATE ON public.request_channel_api_snapshot FOR EACH ROW EXECUTE FUNCTION r10407_reject_channel_snapshot_mutation();

CREATE TRIGGER trg_request_channel_snapshot_matches_record BEFORE INSERT ON public.request_channel_api_snapshot FOR EACH ROW EXECUTE FUNCTION r10407_channel_snapshot_matches_record();

CREATE TRIGGER trg_immutable_request_diagnostic_context BEFORE UPDATE ON public.request_diagnostic_context FOR EACH ROW EXECUTE FUNCTION r109_reject_diagnostic_context_mutation();

CREATE TRIGGER trg_request_diagnostic_context_matches_record BEFORE INSERT ON public.request_diagnostic_context FOR EACH ROW EXECUTE FUNCTION r109_diagnostic_context_matches_record();

CREATE TRIGGER trg_request_diagnostic_component_matches_context BEFORE INSERT ON public.request_execution_component FOR EACH ROW EXECUTE FUNCTION r109_diagnostic_component_matches_context();

CREATE TRIGGER trg_accounting_immutable_request_record BEFORE DELETE OR UPDATE ON public.request_record FOR EACH ROW EXECUTE FUNCTION guard_accounting_immutable_request_record();

CREATE TRIGGER trg_user_request_owner_immutable BEFORE UPDATE OF user_id ON public.request_record FOR EACH ROW EXECUTE FUNCTION guard_user_request_owner_immutable();

CREATE TRIGGER trg_immutable_sensitive_summary_update BEFORE UPDATE ON public.request_sensitive_content_summary FOR EACH ROW EXECUTE FUNCTION reject_sensitive_summary_update();

CREATE TRIGGER trg_sensitive_summary_matches_record BEFORE INSERT ON public.request_sensitive_content_summary FOR EACH ROW EXECUTE FUNCTION check_sensitive_summary_matches_record();

CREATE TRIGGER trg_admin_no_delete BEFORE DELETE ON public.users FOR EACH ROW EXECUTE FUNCTION guard_admin_no_delete();

CREATE TRIGGER trg_user_identity_immutable BEFORE UPDATE OF id, username ON public.users FOR EACH ROW EXECUTE FUNCTION guard_user_identity_immutable();

CREATE TRIGGER trg_user_login_credential_epoch BEFORE INSERT ON public.users FOR EACH ROW EXECUTE FUNCTION guard_user_login_credential_epoch();

CREATE TRIGGER trg_user_login_role BEFORE UPDATE OF role, is_enabled ON public.users FOR EACH ROW EXECUTE FUNCTION guard_user_login_role();

CREATE FUNCTION guard_phase1_rate_version_mutation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF TG_OP='DELETE' THEN RAISE EXCEPTION 'rate_card_version is immutable'; END IF;
 IF (to_jsonb(NEW)-'cancelled_at'-'cancellation_reason') IS DISTINCT FROM (to_jsonb(OLD)-'cancelled_at'-'cancellation_reason')
 OR OLD.cancelled_at IS NOT NULL OR NEW.cancelled_at IS NULL OR NEW.cancellation_reason IS NULL THEN RAISE EXCEPTION 'rate_card_version is immutable'; END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER trg_phase1_rate_card_version_immutable BEFORE UPDATE OR DELETE ON rate_card_version FOR EACH ROW EXECUTE FUNCTION guard_phase1_rate_version_mutation();
CREATE TRIGGER trg_phase1_request_patch_variant_version_immutable BEFORE UPDATE OR DELETE ON request_patch_variant_version FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();
CREATE FUNCTION guard_phase1_pricing_adjustment_mutation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF (to_jsonb(NEW)-'stopped_at') IS DISTINCT FROM (to_jsonb(OLD)-'stopped_at') OR OLD.stopped_at IS NOT NULL OR NEW.stopped_at IS NULL THEN RAISE EXCEPTION 'pricing adjustment content is immutable'; END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER trg_phase1_pricing_adjustment_content_immutable BEFORE UPDATE ON pricing_adjustment FOR EACH ROW EXECUTE FUNCTION guard_phase1_pricing_adjustment_mutation();

CREATE FUNCTION phase1_sealed_model_version_capability() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
 IF EXISTS (SELECT 1 FROM model_version WHERE id=NEW.model_version_id) THEN
  RAISE EXCEPTION 'model_version capability content is already sealed';
 END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER trg_sealed_model_version_capability_insert BEFORE INSERT ON model_version_capability
FOR EACH ROW EXECUTE FUNCTION phase1_sealed_model_version_capability();
CREATE TRIGGER trg_immutable_model_version_capability BEFORE UPDATE OR DELETE ON model_version_capability
FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();

CREATE FUNCTION phase1_sealed_logical_model_version_capability() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
 IF EXISTS (SELECT 1 FROM logical_model_version WHERE id=NEW.logical_model_version_id) THEN
  RAISE EXCEPTION 'logical_model_version capability content is already sealed';
 END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER trg_sealed_logical_model_version_capability_insert BEFORE INSERT ON logical_model_version_capability
FOR EACH ROW EXECUTE FUNCTION phase1_sealed_logical_model_version_capability();
CREATE TRIGGER trg_immutable_logical_model_version_capability BEFORE UPDATE OR DELETE ON logical_model_version_capability
FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();

CREATE OR REPLACE FUNCTION r102_validate_logical_capability_policy() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.capability_policy='FOLLOW_TARGET' AND EXISTS (
  SELECT 1 FROM logical_model_version_capability WHERE logical_model_version_id=NEW.id) THEN
  RAISE EXCEPTION 'FOLLOW_TARGET cannot persist declared capabilities';
 END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER trg_logical_version_policy BEFORE INSERT ON logical_model_version
FOR EACH ROW EXECUTE FUNCTION r102_validate_logical_capability_policy();

-- Root identity/scope cannot change after publication.
CREATE OR REPLACE FUNCTION r102_patch_scope_immutable() RETURNS trigger LANGUAGE plpgsql AS $b$
BEGIN
 IF NEW.id IS DISTINCT FROM OLD.id OR NEW.provider_id IS DISTINCT FROM OLD.provider_id
  OR NEW.request_contract IS DISTINCT FROM OLD.request_contract OR NEW.model_id IS DISTINCT FROM OLD.model_id
  OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
  RAISE EXCEPTION 'request patch scope is immutable';
 END IF;
 RETURN NEW;
END $b$;
CREATE TRIGGER trg_phase1_request_patch_variant_scope_immutable BEFORE UPDATE ON request_patch_variant
FOR EACH ROW EXECUTE FUNCTION r102_patch_scope_immutable();

CREATE FUNCTION guard_phase1_rate_card_identity() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.id IS DISTINCT FROM OLD.id OR NEW.billing_scene IS DISTINCT FROM OLD.billing_scene OR NEW.currency_code IS DISTINCT FROM OLD.currency_code OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
  RAISE EXCEPTION 'Rate Card identity is immutable';
 END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER trg_phase1_rate_card_identity BEFORE UPDATE ON rate_card FOR EACH ROW EXECUTE FUNCTION guard_phase1_rate_card_identity();

CREATE FUNCTION guard_phase1_accounting_profile_identity() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.id IS DISTINCT FROM OLD.id OR NEW.model_id IS DISTINCT FROM OLD.model_id OR NEW.billing_scene IS DISTINCT FROM OLD.billing_scene OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
  RAISE EXCEPTION 'accounting profile identity is immutable';
 END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER trg_phase1_accounting_profile_identity BEFORE UPDATE ON model_billing_profile FOR EACH ROW EXECUTE FUNCTION guard_phase1_accounting_profile_identity();


CREATE FUNCTION guard_phase1_pricing_adjustment_insert() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.stopped_at IS NOT NULL THEN RAISE EXCEPTION 'pricing adjustment must be created unstopped'; END IF;
 PERFORM id FROM model WHERE id=NEW.model_id AND deleted_at IS NULL FOR UPDATE;
 IF NOT FOUND THEN RAISE EXCEPTION 'pricing adjustment model is unavailable'; END IF;
 IF EXISTS (SELECT 1 FROM pricing_adjustment a WHERE a.model_id=NEW.model_id AND NEW.starts_at<COALESCE(a.stopped_at,a.ends_at) AND a.starts_at<NEW.ends_at) THEN
  RAISE EXCEPTION 'pricing adjustment intervals overlap';
 END IF;
 RETURN NEW;
END;
$$;
CREATE TRIGGER trg_phase1_pricing_adjustment_insert_guard BEFORE INSERT ON pricing_adjustment FOR EACH ROW EXECUTE FUNCTION guard_phase1_pricing_adjustment_insert();
