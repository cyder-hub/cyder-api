-- R10.2 retained-data increment from the registered R10.3 schema.
SET CONSTRAINTS ALL IMMEDIATE;
CREATE TEMP TABLE r102_keep_provider ON COMMIT DROP AS SELECT * FROM provider;
CREATE TEMP TABLE r102_keep_provider_version ON COMMIT DROP AS SELECT * FROM provider_version;
CREATE TEMP TABLE r102_keep_provider_credential ON COMMIT DROP AS SELECT * FROM provider_credential;

CREATE TEMP TABLE r102_keep_model ON COMMIT DROP AS SELECT * FROM model;
CREATE TEMP TABLE r102_keep_model_version ON COMMIT DROP AS SELECT * FROM model_version;
CREATE TEMP TABLE r102_keep_logical_model ON COMMIT DROP AS SELECT * FROM logical_model;
CREATE TEMP TABLE r102_keep_logical_model_version ON COMMIT DROP AS SELECT * FROM logical_model_version;
CREATE TEMP TABLE r102_keep_pricing_adjustment ON COMMIT DROP AS SELECT * FROM pricing_adjustment;

CREATE TEMP TABLE r102_keep_request_patch_variant ON COMMIT DROP AS SELECT * FROM request_patch_variant;
CREATE TEMP TABLE r102_keep_request_patch_variant_version ON COMMIT DROP AS SELECT * FROM request_patch_variant_version;

CREATE TEMP TABLE r102_keep_api_key ON COMMIT DROP AS SELECT * FROM api_key;
CREATE TEMP TABLE r102_keep_api_key_version ON COMMIT DROP AS SELECT * FROM api_key_version;
CREATE TEMP TABLE r102_keep_api_key_credential ON COMMIT DROP AS SELECT * FROM api_key_credential;
CREATE TEMP TABLE r102_keep_api_key_version_acl_rule ON COMMIT DROP AS SELECT * FROM api_key_version_acl_rule;
CREATE TEMP TABLE r102_keep_api_key_quota_rollup ON COMMIT DROP AS SELECT * FROM api_key_quota_rollup;

CREATE TEMP TABLE r102_keep_credit_account ON COMMIT DROP AS SELECT * FROM credit_account;
CREATE TEMP TABLE r102_keep_credit_balance_projection ON COMMIT DROP AS SELECT * FROM credit_balance_projection;
CREATE TEMP TABLE r102_keep_credit_adjustment_receipt ON COMMIT DROP AS SELECT * FROM credit_adjustment_receipt;
CREATE TEMP TABLE r102_keep_credit_replenishment_plan ON COMMIT DROP AS SELECT * FROM credit_replenishment_plan;
CREATE TEMP TABLE r102_keep_credit_replenishment_plan_version ON COMMIT DROP AS SELECT * FROM credit_replenishment_plan_version;
CREATE TEMP TABLE r102_keep_credit_replenishment_cycle ON COMMIT DROP AS SELECT * FROM credit_replenishment_cycle;
CREATE TEMP TABLE r102_keep_credit_transaction ON COMMIT DROP AS
SELECT * FROM credit_transaction WHERE kind <> 'COST_DEBIT';

CREATE TEMP TABLE r102_keep_manager_credential ON COMMIT DROP AS SELECT * FROM manager_credential;
CREATE TEMP TABLE r102_keep_manager_auth_instance ON COMMIT DROP AS SELECT * FROM manager_auth_instance;
CREATE TEMP TABLE r102_keep_manager_totp_recovery_code ON COMMIT DROP AS SELECT * FROM manager_totp_recovery_code;

CREATE TEMP TABLE r102_keep_fx_rate_source_state ON COMMIT DROP AS SELECT * FROM fx_rate_source_state;
CREATE TEMP TABLE r102_keep_fx_rate_observation ON COMMIT DROP AS SELECT * FROM fx_rate_observation;
CREATE TEMP TABLE r102_keep_fx_rate_fact ON COMMIT DROP AS SELECT * FROM fx_rate_fact;

DROP TABLE IF EXISTS manager_totp_recovery_code CASCADE;
DROP TABLE IF EXISTS manager_auth_instance CASCADE;
DROP TABLE IF EXISTS manager_credential CASCADE;
DROP TABLE IF EXISTS metric_usage_rollup_minute CASCADE;
DROP TABLE IF EXISTS metric_http_status_rollup_minute CASCADE;
DROP TABLE IF EXISTS metric_request_rollup_minute CASCADE;
DROP TABLE IF EXISTS metric_ingested_request_record CASCADE;
DROP TABLE IF EXISTS cost_analysis_component_projection CASCADE;
DROP TABLE IF EXISTS cost_analysis_request_projection CASCADE;
DROP TABLE IF EXISTS cost_analysis_projection_state CASCADE;
DROP TABLE IF EXISTS cost_usd_backfill_run CASCADE;
DROP TABLE IF EXISTS cost_usd_component CASCADE;
DROP TABLE IF EXISTS cost_usd_fact CASCADE;
DROP TABLE IF EXISTS fx_rate_fact CASCADE;
DROP TABLE IF EXISTS fx_rate_observation CASCADE;
DROP TABLE IF EXISTS fx_rate_source_state CASCADE;
DROP TABLE IF EXISTS credit_replenishment_cycle CASCADE;
DROP TABLE IF EXISTS credit_replenishment_plan_version CASCADE;
DROP TABLE IF EXISTS credit_replenishment_plan CASCADE;
DROP TABLE IF EXISTS credit_adjustment_receipt CASCADE;
DROP TABLE IF EXISTS credit_transaction CASCADE;
DROP TABLE IF EXISTS credit_settlement_component CASCADE;
DROP TABLE IF EXISTS credit_settlement CASCADE;
DROP TABLE IF EXISTS credit_balance_projection CASCADE;
DROP TABLE IF EXISTS credit_account CASCADE;
DROP TABLE IF EXISTS cost_issue CASCADE;
DROP TABLE IF EXISTS cost_line CASCADE;
DROP TABLE IF EXISTS cost_component CASCADE;
DROP TABLE IF EXISTS cost_fact CASCADE;
DROP TABLE IF EXISTS request_transform_issue_projection CASCADE;
DROP TABLE IF EXISTS request_transform_segment_projection CASCADE;
DROP TABLE IF EXISTS request_artifact CASCADE;
DROP TABLE IF EXISTS request_diagnostic CASCADE;
DROP TABLE IF EXISTS request_image_spec CASCADE;
DROP TABLE IF EXISTS request_image_result CASCADE;
DROP TABLE IF EXISTS request_usage_quantity CASCADE;
DROP TABLE IF EXISTS request_usage_fact CASCADE;
DROP TABLE IF EXISTS request_execution_component CASCADE;
DROP TABLE IF EXISTS request_channel_api_snapshot CASCADE;
DROP TABLE IF EXISTS request_record_detail CASCADE;
DROP TABLE IF EXISTS request_record CASCADE;
DROP TABLE IF EXISTS request_patch_variant_version CASCADE;
DROP TABLE IF EXISTS request_patch_variant CASCADE;
DROP TABLE IF EXISTS api_key_quota_rollup CASCADE;
DROP TABLE IF EXISTS api_key_version_acl_rule CASCADE;
DROP TABLE IF EXISTS api_key_credential CASCADE;
DROP TABLE IF EXISTS api_key_version CASCADE;
DROP TABLE IF EXISTS api_key CASCADE;
DROP TABLE IF EXISTS pricing_adjustment CASCADE;
DROP TABLE IF EXISTS model_billing_profile_version CASCADE;
DROP TABLE IF EXISTS model_billing_profile CASCADE;
DROP TABLE IF EXISTS rate_image_spec_price CASCADE;
DROP TABLE IF EXISTS rate_price_item CASCADE;
DROP TABLE IF EXISTS rate_price_band CASCADE;
DROP TABLE IF EXISTS rate_schedule_window CASCADE;
DROP TABLE IF EXISTS rate_price_profile CASCADE;
DROP TABLE IF EXISTS rate_card_version CASCADE;
DROP TABLE IF EXISTS rate_card CASCADE;
DROP TABLE IF EXISTS logical_model_version_capability CASCADE;
DROP TABLE IF EXISTS logical_model_version CASCADE;
DROP TABLE IF EXISTS logical_model CASCADE;
DROP TABLE IF EXISTS model_version_capability CASCADE;
DROP TABLE IF EXISTS model_version CASCADE;
DROP TABLE IF EXISTS model CASCADE;
DROP TABLE IF EXISTS provider_credential CASCADE;
DROP TABLE IF EXISTS provider_version CASCADE;
DROP TABLE IF EXISTS provider CASCADE;
DROP FUNCTION IF EXISTS r102_validate_billing_binding_scene();
DROP FUNCTION IF EXISTS r102_validate_logical_capability_policy();
DROP FUNCTION IF EXISTS r102_provider_credential_lifecycle();
DROP FUNCTION IF EXISTS r102_reject_immutable();

DROP TABLE IF EXISTS cost_analysis_measure_projection CASCADE;
DROP TABLE IF EXISTS request_record_usd_initial CASCADE;
DROP TABLE IF EXISTS usage_fact CASCADE;

DROP FUNCTION IF EXISTS validate_request_detail_dispatch_shape() CASCADE;
DROP FUNCTION IF EXISTS enforce_cost_fact_pricing_at_matches_dispatch() CASCADE;
DROP FUNCTION IF EXISTS enforce_credit_replenishment_cycle_contract() CASCADE;
DROP FUNCTION IF EXISTS enforce_credit_settlement_matches_cost_fx() CASCADE;
DROP FUNCTION IF EXISTS enforce_credit_transaction_source_amount() CASCADE;
DROP FUNCTION IF EXISTS r101_reject_mutation() CASCADE;
DROP FUNCTION IF EXISTS r101_allow_only_columns() CASCADE;
DROP FUNCTION IF EXISTS r101_pricing_adjustment_no_overlap() CASCADE;
DROP FUNCTION IF EXISTS r101_rate_card_version_lifecycle() CASCADE;
DROP FUNCTION IF EXISTS r101_rate_card_version_no_delete() CASCADE;
DROP FUNCTION IF EXISTS r101_pricing_adjustment_lifecycle() CASCADE;
DROP FUNCTION IF EXISTS r101_pricing_adjustment_no_delete() CASCADE;
DROP FUNCTION IF EXISTS r101_api_key_credential_revoke_only() CASCADE;
DROP FUNCTION IF EXISTS r101_provider_credential_lifecycle() CASCADE;
DROP FUNCTION IF EXISTS r101_manager_credential_reset() CASCADE;
DROP FUNCTION IF EXISTS r101_fx_fact_parent_chain() CASCADE;
DROP FUNCTION IF EXISTS r101_request_artifact_initial_lifecycle() CASCADE;
DROP FUNCTION IF EXISTS r101_request_artifact_lifecycle() CASCADE;
DROP FUNCTION IF EXISTS enforce_cost_usd_fact_source_matches() CASCADE;
DROP FUNCTION IF EXISTS enforce_cost_usd_fact_fx_matches() CASCADE;
DROP FUNCTION IF EXISTS enforce_cost_usd_fact_immutable() CASCADE;
DROP FUNCTION IF EXISTS enforce_request_usd_initial_immutable() CASCADE;
DROP FUNCTION IF EXISTS r101_channel_snapshot_matches_record() CASCADE;
DROP FUNCTION IF EXISTS r103_validate_provider_generation_policy() CASCADE;
DROP FUNCTION IF EXISTS r103_validate_generation_snapshot_source() CASCADE;
DROP FUNCTION IF EXISTS r103_validate_diagnostic_version_shape() CASCADE;

-- R10.2 image capability structures installed by the retained-data increment.

CREATE TABLE provider (
id BIGINT PRIMARY KEY CHECK (id > 0),
    current_version_id BIGINT NOT NULL CHECK (current_version_id > 0),
    provider_key TEXT NOT NULL CHECK (length(provider_key) BETWEEN 1 AND 120),
    current_name TEXT NOT NULL CHECK (length(current_name) BETWEEN 1 AND 120),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    deleted_at BIGINT,
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at),
    balance_query_config_json TEXT,
    UNIQUE (id, current_version_id)
);

CREATE TABLE provider_version (
id BIGINT PRIMARY KEY CHECK (id > 0),
    provider_id BIGINT NOT NULL CHECK (provider_id > 0),
    version_no BIGINT NOT NULL CHECK (version_no > 0),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    is_enabled BOOLEAN NOT NULL,
    credential_selection_mode TEXT NOT NULL CHECK (credential_selection_mode IN ('QUEUE','RANDOM')),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    channel_type TEXT NOT NULL CHECK (channel_type IN ('OPENAI','ANTHROPIC','GEMINI','VERTEX_AI','OPENAI_COMPATIBLE','RESPONSES_COMPATIBLE','ANTHROPIC_COMPATIBLE','GEMINI_COMPATIBLE','DEEPSEEK','CLINEPASS')),
    config_structure_version INTEGER NOT NULL CHECK (config_structure_version IN (1,2)),
    config_json TEXT NOT NULL CHECK (length(config_json) <= 8192),
    UNIQUE (provider_id, version_no), UNIQUE (provider_id, id), UNIQUE (provider_id, id, channel_type),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT
);

CREATE TABLE provider_credential (
id BIGINT PRIMARY KEY CHECK (id > 0), provider_id BIGINT NOT NULL CHECK (provider_id > 0),
    description TEXT, key_prefix TEXT NOT NULL, key_last4 TEXT NOT NULL,
    secret_ciphertext BYTEA, secret_nonce BYTEA, secret_format_version INTEGER, secret_key_fingerprint TEXT, secret_hmac TEXT,
    is_enabled BOOLEAN NOT NULL, deleted_at BIGINT, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL,
    credential_form TEXT NOT NULL CHECK (credential_form IN ('API_KEY','VERTEX_SERVICE_ACCOUNT')),
    UNIQUE (provider_id,id), UNIQUE (provider_id,id,credential_form),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT,
    CHECK ((deleted_at IS NULL AND secret_ciphertext IS NOT NULL AND secret_nonce IS NOT NULL AND secret_format_version > 0 AND secret_key_fingerprint IS NOT NULL AND secret_hmac IS NOT NULL) OR (deleted_at IS NOT NULL AND is_enabled = FALSE AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL AND secret_hmac IS NULL))
);

CREATE TABLE model (
id BIGINT PRIMARY KEY CHECK (id > 0), provider_id BIGINT NOT NULL CHECK (provider_id > 0),
    current_version_id BIGINT NOT NULL CHECK (current_version_id > 0), current_public_name TEXT NOT NULL,
    revision BIGINT NOT NULL CHECK (revision >= 0), deleted_at BIGINT, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL,
    UNIQUE (provider_id,id), UNIQUE (id,current_version_id),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT
);

CREATE TABLE model_version (
id BIGINT PRIMARY KEY CHECK (id > 0), model_id BIGINT NOT NULL CHECK (model_id > 0), provider_id BIGINT NOT NULL CHECK (provider_id > 0),
    version_no BIGINT NOT NULL CHECK (version_no > 0), public_name TEXT NOT NULL CHECK (length(public_name) BETWEEN 1 AND 255),
    upstream_model_name TEXT NOT NULL CHECK (length(upstream_model_name) BETWEEN 1 AND 1024), is_enabled BOOLEAN NOT NULL,
    direct_access_enabled BOOLEAN NOT NULL, default_image_tool_model_id BIGINT, created_at BIGINT NOT NULL,
    UNIQUE (model_id,version_no), UNIQUE (model_id,id), UNIQUE (id,provider_id),
    FOREIGN KEY (provider_id,model_id) REFERENCES model(provider_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (provider_id,default_image_tool_model_id) REFERENCES model(provider_id,id) ON DELETE RESTRICT
);

CREATE TABLE model_version_capability (
model_version_id BIGINT NOT NULL, capability TEXT NOT NULL CHECK (capability IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','CONVERSATION_IMAGE_OUTPUT','HOSTED_IMAGE_TOOL')),
    PRIMARY KEY (model_version_id,capability), FOREIGN KEY (model_version_id) REFERENCES model_version(id) ON DELETE CASCADE
);

CREATE TABLE logical_model (
id BIGINT PRIMARY KEY CHECK (id > 0), current_version_id BIGINT NOT NULL CHECK (current_version_id > 0), current_public_name TEXT NOT NULL,
    description TEXT, revision BIGINT NOT NULL CHECK (revision >= 0), deleted_at BIGINT, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL,
    UNIQUE (id,current_version_id)
);

CREATE TABLE logical_model_version (
id BIGINT PRIMARY KEY CHECK (id > 0), logical_model_id BIGINT NOT NULL CHECK (logical_model_id > 0), version_no BIGINT NOT NULL CHECK (version_no > 0),
    public_name TEXT NOT NULL, target_model_id BIGINT NOT NULL CHECK (target_model_id > 0), is_enabled BOOLEAN NOT NULL,
    capability_policy TEXT NOT NULL CHECK (capability_policy IN ('FOLLOW_TARGET','ALLOW_ONLY')), created_at BIGINT NOT NULL,
    UNIQUE (logical_model_id,version_no), UNIQUE (logical_model_id,id),
    FOREIGN KEY (logical_model_id) REFERENCES logical_model(id) ON DELETE RESTRICT,
    FOREIGN KEY (target_model_id) REFERENCES model(id) ON DELETE RESTRICT
);

CREATE TABLE logical_model_version_capability (
logical_model_version_id BIGINT NOT NULL, capability TEXT NOT NULL CHECK (capability IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','CONVERSATION_IMAGE_OUTPUT','HOSTED_IMAGE_TOOL')),
    PRIMARY KEY (logical_model_version_id,capability), FOREIGN KEY (logical_model_version_id) REFERENCES logical_model_version(id) ON DELETE CASCADE
);

CREATE TABLE rate_card (
id BIGINT PRIMARY KEY CHECK (id > 0), name_key TEXT NOT NULL UNIQUE, name TEXT NOT NULL, description TEXT,
    billing_scene TEXT NOT NULL CHECK (billing_scene IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','HOSTED_IMAGE_TOOL')),
    currency_code TEXT NOT NULL CHECK (length(currency_code)=3), current_version_id BIGINT NOT NULL, revision BIGINT NOT NULL CHECK (revision >= 0),
    archived_at BIGINT, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL,
    UNIQUE (id,current_version_id)
);

CREATE TABLE rate_card_version (
id BIGINT PRIMARY KEY CHECK (id > 0), rate_card_id BIGINT NOT NULL, version_no BIGINT NOT NULL CHECK (version_no > 0), effective_from BIGINT NOT NULL,
    pricing_schema_version BIGINT NOT NULL CHECK (pricing_schema_version=2), canonical_sha256 BYTEA NOT NULL, cancelled_at BIGINT, cancellation_reason TEXT, created_at BIGINT NOT NULL,
    UNIQUE (rate_card_id,version_no), UNIQUE (rate_card_id,id), FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT,
    CHECK ((cancelled_at IS NULL) = (cancellation_reason IS NULL))
);

CREATE TABLE rate_price_profile (
id BIGINT PRIMARY KEY CHECK (id > 0), rate_card_version_id BIGINT NOT NULL, profile_kind TEXT NOT NULL CHECK (profile_kind IN ('STANDARD','PERIODIC_DEFAULT','PERIODIC_ALTERNATE')),
    timezone TEXT, tier_measure TEXT, tier_direction TEXT, tier_modality TEXT, tier_cache TEXT, tier_purpose TEXT,
    UNIQUE (rate_card_version_id,profile_kind), FOREIGN KEY (rate_card_version_id) REFERENCES rate_card_version(id) ON DELETE CASCADE
);

CREATE TABLE rate_schedule_window (
price_profile_id BIGINT NOT NULL, ordinal BIGINT NOT NULL CHECK (ordinal >= 0), day_selector TEXT NOT NULL CHECK (day_selector IN ('EVERY_DAY','WEEKDAYS','WEEKENDS','EXPLICIT_DAYS')),
    weekdays_mask BIGINT, start_minute BIGINT NOT NULL CHECK (start_minute BETWEEN 0 AND 1439), end_minute BIGINT NOT NULL CHECK (end_minute BETWEEN 1 AND 1440),
    PRIMARY KEY (price_profile_id,ordinal), FOREIGN KEY (price_profile_id) REFERENCES rate_price_profile(id) ON DELETE CASCADE,
    CHECK (start_minute < end_minute)
);

CREATE TABLE rate_price_band (
id BIGINT PRIMARY KEY CHECK (id > 0), price_profile_id BIGINT NOT NULL, ordinal BIGINT NOT NULL CHECK (ordinal >= 0), min_basis_quantity BIGINT NOT NULL CHECK (min_basis_quantity >= 0),
    UNIQUE (price_profile_id,ordinal), UNIQUE (price_profile_id,min_basis_quantity), FOREIGN KEY (price_profile_id) REFERENCES rate_price_profile(id) ON DELETE CASCADE
);

CREATE TABLE rate_price_item (
id BIGINT PRIMARY KEY CHECK (id > 0), price_band_id BIGINT NOT NULL, ordinal BIGINT NOT NULL CHECK (ordinal >= 0), selector_kind TEXT NOT NULL CHECK (selector_kind IN ('REQUEST_COUNT','USAGE')),
    measure TEXT, direction TEXT, modality TEXT, cache_kind TEXT, purpose TEXT, accounting_scope TEXT,
    unit_price_kind TEXT NOT NULL CHECK (unit_price_kind IN ('FLAT','SPEC_TABLE')), amount_picos BIGINT, pricing_quantity BIGINT NOT NULL CHECK (pricing_quantity > 0),
    charge_trigger TEXT, dimension_mask BIGINT NOT NULL CHECK (dimension_mask BETWEEN 0 AND 7), unmatched_spec_default_picos BIGINT,
    UNIQUE (price_band_id,ordinal), FOREIGN KEY (price_band_id) REFERENCES rate_price_band(id) ON DELETE CASCADE,
    CHECK ((unit_price_kind='FLAT' AND amount_picos IS NOT NULL AND amount_picos >= 0 AND dimension_mask=0 AND unmatched_spec_default_picos IS NULL) OR (unit_price_kind='SPEC_TABLE' AND amount_picos IS NULL AND dimension_mask>0 AND (unmatched_spec_default_picos IS NULL OR unmatched_spec_default_picos >= 0)))
);

CREATE TABLE rate_image_spec_price (
price_item_id BIGINT NOT NULL, ordinal BIGINT NOT NULL CHECK (ordinal >= 0), spec_key TEXT NOT NULL, width BIGINT, height BIGINT,
    resolution_namespace TEXT, resolution_value TEXT, quality_namespace TEXT, quality_value TEXT, amount_picos BIGINT NOT NULL CHECK (amount_picos >= 0),
    PRIMARY KEY (price_item_id,ordinal), UNIQUE (price_item_id,spec_key), FOREIGN KEY (price_item_id) REFERENCES rate_price_item(id) ON DELETE CASCADE,
    CHECK ((width IS NULL)=(height IS NULL))
);

CREATE TABLE model_billing_profile (
id BIGINT PRIMARY KEY CHECK (id > 0), model_id BIGINT NOT NULL, billing_scene TEXT NOT NULL CHECK (billing_scene IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','HOSTED_IMAGE_TOOL')),
    current_version_id BIGINT NOT NULL, revision BIGINT NOT NULL CHECK (revision >= 0), created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL,
    UNIQUE (model_id,billing_scene), UNIQUE (id,current_version_id), UNIQUE (model_id,id),
    FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT
);

CREATE TABLE model_billing_profile_version (
id BIGINT PRIMARY KEY CHECK (id > 0), profile_id BIGINT NOT NULL, model_id BIGINT NOT NULL, version_no BIGINT NOT NULL CHECK (version_no > 0),
    billing_mode TEXT NOT NULL CHECK (billing_mode IN ('FREE','METERED')), rate_card_id BIGINT, rate_card_version_id BIGINT, created_at BIGINT NOT NULL,
    UNIQUE (profile_id,version_no), UNIQUE (profile_id,id),
    FOREIGN KEY (model_id,profile_id) REFERENCES model_billing_profile(model_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (rate_card_id,rate_card_version_id) REFERENCES rate_card_version(rate_card_id,id) ON DELETE RESTRICT,
    CHECK ((rate_card_id IS NULL AND rate_card_version_id IS NULL) OR (rate_card_id IS NOT NULL AND rate_card_version_id IS NOT NULL))
);

CREATE TABLE pricing_adjustment (
id BIGINT PRIMARY KEY CHECK (id > 0), model_id BIGINT NOT NULL, name TEXT NOT NULL, description TEXT, factor_ppm BIGINT NOT NULL CHECK (factor_ppm >= 0),
    starts_at BIGINT NOT NULL, ends_at BIGINT, stopped_at BIGINT, created_at BIGINT NOT NULL,
    FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT, CHECK (ends_at IS NULL OR ends_at > starts_at)
);

CREATE TABLE api_key (
id BIGINT PRIMARY KEY CHECK (id > 0), current_version_id BIGINT NOT NULL, current_name TEXT NOT NULL, description TEXT, revision BIGINT NOT NULL CHECK (revision >= 0),
    deleted_at BIGINT, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL, UNIQUE (id,current_version_id)
);

CREATE TABLE api_key_version (
id BIGINT PRIMARY KEY CHECK (id > 0), api_key_id BIGINT NOT NULL, version_no BIGINT NOT NULL CHECK (version_no > 0), name TEXT NOT NULL, is_enabled BOOLEAN NOT NULL,
    expires_at BIGINT, default_action TEXT NOT NULL CHECK (default_action IN ('ALLOW','DENY')), rate_limit_rpm INTEGER, max_concurrent_requests INTEGER,
    quota_daily_requests BIGINT, quota_daily_tokens BIGINT, quota_monthly_tokens BIGINT, created_at BIGINT NOT NULL,
    UNIQUE (api_key_id,version_no), UNIQUE (api_key_id,id), FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT
);

CREATE TABLE api_key_credential (
id BIGINT PRIMARY KEY CHECK (id > 0), api_key_id BIGINT NOT NULL, api_key_hash TEXT, key_prefix TEXT NOT NULL, key_last4 TEXT NOT NULL,
    secret_ciphertext BYTEA, secret_nonce BYTEA, secret_format_version INTEGER, secret_key_fingerprint TEXT, created_at BIGINT NOT NULL, revoked_at BIGINT,
    UNIQUE (api_key_id,id), FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT,
    CHECK ((revoked_at IS NULL AND api_key_hash IS NOT NULL) OR (revoked_at IS NOT NULL AND api_key_hash IS NULL AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL))
);

CREATE TABLE api_key_version_acl_rule (
api_key_version_id BIGINT NOT NULL, rule_order INTEGER NOT NULL, is_enabled BOOLEAN NOT NULL, effect TEXT NOT NULL CHECK (effect IN ('ALLOW','DENY')),
    target_kind TEXT NOT NULL CHECK (target_kind IN ('PROVIDER','MODEL','LOGICAL_MODEL')), provider_id BIGINT, model_id BIGINT, logical_model_id BIGINT, note TEXT,
    PRIMARY KEY (api_key_version_id,rule_order), FOREIGN KEY (api_key_version_id) REFERENCES api_key_version(id) ON DELETE CASCADE,
    FOREIGN KEY (provider_id) REFERENCES provider(id), FOREIGN KEY (model_id) REFERENCES model(id), FOREIGN KEY (logical_model_id) REFERENCES logical_model(id),
    CHECK ((target_kind='PROVIDER' AND provider_id IS NOT NULL AND model_id IS NULL AND logical_model_id IS NULL) OR (target_kind='MODEL' AND provider_id IS NULL AND model_id IS NOT NULL AND logical_model_id IS NULL) OR (target_kind='LOGICAL_MODEL' AND provider_id IS NULL AND model_id IS NULL AND logical_model_id IS NOT NULL))
);

CREATE TABLE api_key_quota_rollup (
api_key_id BIGINT NOT NULL, window_kind TEXT NOT NULL CHECK (window_kind IN ('DAY','MONTH')), window_start BIGINT NOT NULL,
    request_count BIGINT NOT NULL CHECK (request_count >= 0), known_token_lower_bound BIGINT NOT NULL CHECK (known_token_lower_bound >= 0), token_usage_gap_count BIGINT NOT NULL CHECK (token_usage_gap_count >= 0),
    PRIMARY KEY (api_key_id,window_kind,window_start), FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT,
    CHECK (token_usage_gap_count <= request_count)
);

CREATE TABLE request_patch_variant (
id BIGINT PRIMARY KEY CHECK (id > 0), model_id BIGINT, current_version_id BIGINT NOT NULL, current_suffix TEXT, revision BIGINT NOT NULL CHECK (revision >= 0),
    deleted_at BIGINT, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL, provider_id BIGINT NOT NULL, request_contract TEXT NOT NULL,
    UNIQUE (id,current_version_id),
    FOREIGN KEY (provider_id) REFERENCES provider(id), FOREIGN KEY (provider_id,model_id) REFERENCES model(provider_id,id)
);

CREATE TABLE request_patch_variant_version (
id BIGINT PRIMARY KEY CHECK (id > 0), variant_id BIGINT NOT NULL, version_no BIGINT NOT NULL CHECK (version_no > 0), suffix TEXT, is_enabled BOOLEAN NOT NULL,
    expose_in_models BOOLEAN NOT NULL, rules_schema_version SMALLINT NOT NULL, rules_payload TEXT NOT NULL, payload_hash BYTEA NOT NULL, created_at BIGINT NOT NULL,
    UNIQUE (variant_id,version_no), UNIQUE (variant_id,id), FOREIGN KEY (variant_id) REFERENCES request_patch_variant(id) ON DELETE RESTRICT
);

CREATE UNIQUE INDEX uq_request_patch_variant_scope
ON request_patch_variant(provider_id,request_contract,COALESCE(model_id,0),COALESCE(current_suffix,''))
WHERE deleted_at IS NULL;

CREATE TABLE request_record (
record_id BIGINT PRIMARY KEY CHECK (record_id > 0), request_id TEXT NOT NULL UNIQUE, client_request_id TEXT,
    api_key_id BIGINT NOT NULL, api_key_version_id BIGINT NOT NULL, api_key_credential_id BIGINT NOT NULL,
    logical_model_id BIGINT, logical_model_version_id BIGINT, operation TEXT NOT NULL CHECK (operation IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS')),
    downstream_protocol TEXT NOT NULL CHECK (downstream_protocol IN ('OPENAI','RESPONSES','ANTHROPIC','GEMINI')),
    requested_model_name TEXT NOT NULL, requested_model_namespace TEXT NOT NULL CHECK (requested_model_namespace IN ('PHYSICAL','LOGICAL')),
    requested_model_variant TEXT NOT NULL CHECK (requested_model_variant IN ('BASE','SUFFIX')), status TEXT NOT NULL CHECK (status IN ('SUCCESS','ERROR','CANCELLED')),
    terminal_stage TEXT NOT NULL CHECK (terminal_stage IN ('PRE_DISPATCH','UPSTREAM','DOWNSTREAM_DELIVERY')), visibility TEXT NOT NULL CHECK (visibility IN ('not_visible','headers_committed','body_started','unknown')),
    error_code TEXT, received_at BIGINT NOT NULL, persisted_at BIGINT NOT NULL, total_duration_ms BIGINT NOT NULL,
    upstream_request_sent_after_ms BIGINT, first_response_body_after_ms BIGINT, first_token_after_ms BIGINT, evidence_schema_version BIGINT NOT NULL CHECK (evidence_schema_version=17),
    evidence_content_sha256 BYTEA NOT NULL, canonical_request_sha256 BYTEA NOT NULL UNIQUE,
    FOREIGN KEY (api_key_id,api_key_version_id) REFERENCES api_key_version(api_key_id,id),
    FOREIGN KEY (api_key_id,api_key_credential_id) REFERENCES api_key_credential(api_key_id,id),
    FOREIGN KEY (logical_model_id,logical_model_version_id) REFERENCES logical_model_version(logical_model_id,id)
);

CREATE TABLE request_record_detail (
request_record_id BIGINT PRIMARY KEY, client_ip TEXT, downstream_route_id TEXT NOT NULL, base_requested_model_name TEXT,
    resolved_patch_suffix TEXT, upstream_outcome TEXT NOT NULL CHECK (upstream_outcome IN ('NOT_DISPATCHED','SUCCEEDED','FAILED','INDETERMINATE')),
    actual_response_mode TEXT NOT NULL CHECK (actual_response_mode IN ('NOT_FORMED','NON_STREAMING','STREAMING')), upstream_http_status BIGINT, downstream_http_status BIGINT,
    error_http_status BIGINT, timeout_phase TEXT, retry_after_seconds BIGINT, error_summary TEXT, error_summary_truncated BOOLEAN, error_summary_original_bytes BIGINT,
    upstream_request_sent_at BIGINT, upstream_response_headers_after_ms BIGINT, upstream_first_body_chunk_after_ms BIGINT, max_upstream_response_idle_ms BIGINT,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE request_channel_api_snapshot (
request_record_id BIGINT PRIMARY KEY, provider_id BIGINT NOT NULL, provider_version_id BIGINT NOT NULL, channel_type TEXT NOT NULL,
    api_id TEXT NOT NULL, request_contract TEXT NOT NULL, rules_version BIGINT NOT NULL CHECK (rules_version=3), selection_reason TEXT NOT NULL,
    provider_credential_id BIGINT NOT NULL, credential_form TEXT NOT NULL, credential_key_prefix TEXT NOT NULL, credential_key_last4 TEXT NOT NULL,
    patch_snapshot_schema_version BIGINT, patch_snapshot_payload TEXT, patch_snapshot_sha256 BYTEA, actual_upstream_method TEXT NOT NULL, actual_upstream_url TEXT NOT NULL,
    actual_upstream_url_truncated BOOLEAN NOT NULL, actual_upstream_url_original_bytes BIGINT NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    FOREIGN KEY (provider_id,provider_version_id,channel_type) REFERENCES provider_version(provider_id,id,channel_type),
    FOREIGN KEY (provider_id,provider_credential_id,credential_form) REFERENCES provider_credential(provider_id,id,credential_form)
);

CREATE TABLE request_execution_component (
request_record_id BIGINT NOT NULL, component_ordinal BIGINT NOT NULL CHECK (component_ordinal >= 0), component_role TEXT NOT NULL CHECK (component_role IN ('PRIMARY','HOSTED_IMAGE_TOOL')),
    billing_scene TEXT NOT NULL, provider_id BIGINT NOT NULL, provider_version_id BIGINT NOT NULL, model_id BIGINT NOT NULL, model_version_id BIGINT NOT NULL,
    public_name TEXT NOT NULL, upstream_model_name TEXT NOT NULL, billing_profile_id BIGINT NOT NULL, billing_profile_version_id BIGINT NOT NULL,
    producer_profile TEXT NOT NULL, usage_finality TEXT NOT NULL CHECK (usage_finality IN ('FINAL','NON_FINAL')),
    PRIMARY KEY (request_record_id,component_ordinal), UNIQUE (request_record_id,component_role),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    FOREIGN KEY (model_id,model_version_id) REFERENCES model_version(model_id,id),
    FOREIGN KEY (billing_profile_id,billing_profile_version_id) REFERENCES model_billing_profile_version(profile_id,id)
);

CREATE TABLE request_usage_fact (
request_record_id BIGINT PRIMARY KEY, schema_version BIGINT NOT NULL CHECK (schema_version=2), applicability TEXT NOT NULL CHECK (applicability IN ('APPLICABLE','NOT_APPLICABLE')),
    completeness TEXT NOT NULL CHECK (completeness IN ('COMPLETE','PARTIAL','UNKNOWN')), finality TEXT NOT NULL CHECK (finality IN ('FINAL','NON_FINAL')),
    request_count BIGINT, known_token_lower_bound BIGINT NOT NULL CHECK (known_token_lower_bound >= 0), producer_profile TEXT,
    created_at BIGINT NOT NULL, FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    CHECK ((applicability='NOT_APPLICABLE' AND request_count IS NULL) OR (applicability='APPLICABLE' AND request_count=1))
);

CREATE TABLE request_usage_quantity (
request_record_id BIGINT NOT NULL, component_ordinal BIGINT NOT NULL, quantity_ordinal BIGINT NOT NULL, measure TEXT NOT NULL,
    direction TEXT NOT NULL, modality TEXT NOT NULL, cache_kind TEXT NOT NULL, purpose TEXT NOT NULL, observation_scope TEXT NOT NULL,
    accounting_role TEXT NOT NULL, availability TEXT NOT NULL CHECK (availability IN ('KNOWN','UNKNOWN','NOT_APPLICABLE')), quantity BIGINT, source TEXT,
    unknown_reason TEXT, PRIMARY KEY (request_record_id,component_ordinal,quantity_ordinal),
    FOREIGN KEY (request_record_id,component_ordinal) REFERENCES request_execution_component(request_record_id,component_ordinal) ON DELETE CASCADE,
    CHECK ((availability='KNOWN' AND quantity IS NOT NULL AND quantity >= 0) OR (availability<>'KNOWN' AND quantity IS NULL))
);

CREATE TABLE request_image_result (
request_record_id BIGINT NOT NULL, component_ordinal BIGINT NOT NULL, result_ordinal BIGINT NOT NULL, result_id TEXT NOT NULL,
    result_class TEXT NOT NULL CHECK (result_class IN ('PREVIEW','FINAL','THOUGHT')), source TEXT NOT NULL, phase TEXT NOT NULL,
    occurrence_ordinal BIGINT NOT NULL CHECK (occurrence_ordinal >= 0), projected BOOLEAN NOT NULL, content_sha256 BYTEA,
    PRIMARY KEY (request_record_id,component_ordinal,result_ordinal), UNIQUE (request_record_id,component_ordinal,result_id),
    FOREIGN KEY (request_record_id,component_ordinal) REFERENCES request_execution_component(request_record_id,component_ordinal) ON DELETE CASCADE
);

CREATE TABLE request_image_spec (
request_record_id BIGINT NOT NULL, component_ordinal BIGINT NOT NULL, result_ordinal BIGINT NOT NULL,
    width BIGINT, width_source TEXT, height BIGINT, height_source TEXT,
    resolution_namespace TEXT, resolution_value TEXT, resolution_source TEXT,
    quality_namespace TEXT, quality_value TEXT, quality_source TEXT,
    PRIMARY KEY (request_record_id,component_ordinal,result_ordinal),
    FOREIGN KEY (request_record_id,component_ordinal,result_ordinal) REFERENCES request_image_result(request_record_id,component_ordinal,result_ordinal) ON DELETE CASCADE,
    CHECK ((width IS NULL)=(width_source IS NULL) AND (height IS NULL)=(height_source IS NULL))
);

CREATE TABLE request_diagnostic (
request_record_id BIGINT NOT NULL, ordinal BIGINT NOT NULL, code TEXT NOT NULL, component_ordinal BIGINT, detail TEXT,
    PRIMARY KEY (request_record_id,ordinal), FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE request_artifact (
request_record_id BIGINT NOT NULL, artifact_kind TEXT NOT NULL, capture_outcome TEXT NOT NULL, storage_backend TEXT,
    object_state TEXT NOT NULL, object_state_updated_at BIGINT NOT NULL, last_verified_at BIGINT, manifest_schema_version BIGINT NOT NULL CHECK (manifest_schema_version=4),
    manifest_payload TEXT NOT NULL, manifest_sha256 BYTEA NOT NULL,
    PRIMARY KEY (request_record_id,artifact_kind), FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE request_transform_segment_projection (
request_record_id BIGINT NOT NULL, segment TEXT NOT NULL, highest_outcome TEXT NOT NULL,
    PRIMARY KEY (request_record_id,segment), FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE request_transform_issue_projection (
request_record_id BIGINT NOT NULL, segment TEXT NOT NULL, issue_ordinal BIGINT NOT NULL, outcome TEXT NOT NULL, action TEXT NOT NULL,
    reason_code TEXT NOT NULL, failure_origin TEXT, occurrence_count BIGINT NOT NULL,
    PRIMARY KEY (request_record_id,segment,issue_ordinal), FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE cost_fact (
request_record_id BIGINT PRIMARY KEY, schema_version BIGINT NOT NULL CHECK (schema_version=4), status TEXT NOT NULL CHECK (status IN ('RATED','PARTIALLY_RATED','UNRATED','NOT_BILLABLE','RATING_FAILED')),
    pricing_at BIGINT, input_fingerprint BYTEA NOT NULL, canonical_sha256 BYTEA NOT NULL, created_at BIGINT NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE cost_component (
request_record_id BIGINT NOT NULL, component_ordinal BIGINT NOT NULL, status TEXT NOT NULL, billing_mode TEXT NOT NULL CHECK (billing_mode IN ('FREE','METERED')),
    billing_scene TEXT NOT NULL, currency_code TEXT, known_subtotal_picos BIGINT, adjusted_subtotal_picos BIGINT, rate_card_id BIGINT, rate_card_version_id BIGINT,
    price_profile TEXT, pricing_adjustment_id BIGINT, adjustment_factor_ppm BIGINT,
    PRIMARY KEY (request_record_id,component_ordinal), FOREIGN KEY (request_record_id,component_ordinal) REFERENCES request_execution_component(request_record_id,component_ordinal) ON DELETE CASCADE
);

CREATE TABLE cost_line (
request_record_id BIGINT NOT NULL, component_ordinal BIGINT NOT NULL, line_ordinal BIGINT NOT NULL,
    selector_kind TEXT NOT NULL, measure TEXT, direction TEXT, modality TEXT, cache_kind TEXT, purpose TEXT, observation_scope TEXT,
    quantity BIGINT NOT NULL CHECK (quantity >= 0), pricing_quantity BIGINT NOT NULL CHECK (pricing_quantity > 0), unit_amount_picos BIGINT NOT NULL CHECK (unit_amount_picos >= 0),
    amount_picos BIGINT NOT NULL CHECK (amount_picos >= 0), unit_price_source TEXT NOT NULL, image_result_id TEXT,
    PRIMARY KEY (request_record_id,component_ordinal,line_ordinal),
    FOREIGN KEY (request_record_id,component_ordinal) REFERENCES cost_component(request_record_id,component_ordinal) ON DELETE CASCADE
);

CREATE TABLE cost_issue (
request_record_id BIGINT NOT NULL, component_ordinal BIGINT NOT NULL, issue_ordinal BIGINT NOT NULL, code TEXT NOT NULL, detail TEXT,
    PRIMARY KEY (request_record_id,component_ordinal,issue_ordinal),
    FOREIGN KEY (request_record_id,component_ordinal) REFERENCES cost_component(request_record_id,component_ordinal) ON DELETE CASCADE
);

CREATE TABLE credit_account (
id BIGINT PRIMARY KEY CHECK (id > 0), api_key_id BIGINT NOT NULL UNIQUE, currency_code TEXT NOT NULL CHECK (length(currency_code)=3),
    status TEXT NOT NULL CHECK (status IN ('OPEN','CLOSED')), revision BIGINT NOT NULL CHECK (revision >= 0), created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL, closed_at BIGINT,
    FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT
);

CREATE TABLE credit_balance_projection (
credit_account_id BIGINT PRIMARY KEY, revision BIGINT NOT NULL CHECK (revision >= 0), available_amount_picos BIGINT NOT NULL,
    consumed_amount_picos BIGINT NOT NULL CHECK (consumed_amount_picos >= 0), unknown_exposure_count BIGINT NOT NULL CHECK (unknown_exposure_count >= 0), updated_at BIGINT NOT NULL,
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT
);

CREATE TABLE credit_settlement (
request_record_id BIGINT PRIMARY KEY, schema_version BIGINT NOT NULL CHECK (schema_version=2), api_key_id BIGINT NOT NULL, credit_account_id BIGINT,
    status TEXT NOT NULL CHECK (status IN ('SETTLED','PARTIALLY_SETTLED','UNSETTLED')), account_currency_code TEXT,
    converted_amount_picos BIGINT, unknown_exposure_added BOOLEAN NOT NULL, failure_reason TEXT, created_at BIGINT NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT
);

CREATE TABLE credit_settlement_component (
request_record_id BIGINT NOT NULL, component_ordinal BIGINT NOT NULL, source_currency_code TEXT, source_amount_picos BIGINT,
    fx_kind TEXT, fx_rate_fact_id BIGINT, fx_numerator BIGINT, fx_denominator BIGINT, account_currency_code TEXT,
    converted_amount_picos BIGINT, issue_code TEXT,
    PRIMARY KEY (request_record_id,component_ordinal), FOREIGN KEY (request_record_id) REFERENCES credit_settlement(request_record_id) ON DELETE CASCADE,
    FOREIGN KEY (request_record_id,component_ordinal) REFERENCES cost_component(request_record_id,component_ordinal) ON DELETE CASCADE
);

CREATE TABLE credit_transaction (
id BIGINT PRIMARY KEY CHECK (id > 0), credit_account_id BIGINT NOT NULL, kind TEXT NOT NULL,
    amount_picos BIGINT NOT NULL, manager_operation_id TEXT, request_record_id BIGINT, replenishment_cycle_id BIGINT, created_at BIGINT NOT NULL,
    UNIQUE (request_record_id,kind), FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE RESTRICT
);

CREATE TABLE credit_adjustment_receipt (
operation_id TEXT PRIMARY KEY, credit_account_id BIGINT NOT NULL, operation TEXT NOT NULL, requested_amount_picos BIGINT NOT NULL,
    applied_delta_picos BIGINT NOT NULL, resulting_available_amount_picos BIGINT NOT NULL, balance_revision BIGINT NOT NULL, reason TEXT NOT NULL, created_at BIGINT NOT NULL,
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT
);

CREATE TABLE credit_replenishment_plan (
id BIGINT PRIMARY KEY CHECK (id > 0), credit_account_id BIGINT NOT NULL, revision BIGINT NOT NULL, enabled BOOLEAN NOT NULL, next_scheduled_at BIGINT, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL,
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT
);

CREATE TABLE credit_replenishment_plan_version (
id BIGINT PRIMARY KEY CHECK (id > 0), plan_id BIGINT NOT NULL, version_no BIGINT NOT NULL, schema_version SMALLINT NOT NULL, mode TEXT NOT NULL,
    amount_picos BIGINT NOT NULL, cap_amount_picos BIGINT, interval_kind TEXT NOT NULL, timezone TEXT NOT NULL, effective_from BIGINT NOT NULL, created_at BIGINT NOT NULL,
    UNIQUE (plan_id,version_no), FOREIGN KEY (plan_id) REFERENCES credit_replenishment_plan(id) ON DELETE RESTRICT
);

CREATE TABLE credit_replenishment_cycle (
id BIGINT PRIMARY KEY CHECK (id > 0), credit_account_id BIGINT NOT NULL, plan_id BIGINT NOT NULL, plan_version_id BIGINT NOT NULL,
    local_cycle_key TEXT NOT NULL, scheduled_at BIGINT NOT NULL, balance_before_picos BIGINT NOT NULL, granted_amount_picos BIGINT NOT NULL, created_at BIGINT NOT NULL,
    UNIQUE (plan_id,local_cycle_key), FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT,
    FOREIGN KEY (plan_version_id) REFERENCES credit_replenishment_plan_version(id) ON DELETE RESTRICT
);

CREATE TABLE fx_rate_source_state (
id SMALLINT PRIMARY KEY, automatic_enabled BOOLEAN NOT NULL, revision BIGINT NOT NULL, last_attempt_at BIGINT, last_success_at BIGINT, last_error_code TEXT, updated_at BIGINT NOT NULL
);
INSERT INTO fx_rate_source_state(id,automatic_enabled,revision,last_attempt_at,last_success_at,last_error_code,updated_at)
VALUES(1,TRUE,0,NULL,NULL,NULL,0);

CREATE TABLE fx_rate_observation (
id BIGINT PRIMARY KEY CHECK (id > 0), kind TEXT NOT NULL, provider TEXT, provider_date TEXT, published_at BIGINT, observed_at BIGINT NOT NULL,
    server_local_date TEXT NOT NULL, idempotency_sha256 BYTEA NOT NULL UNIQUE, raw_sha256 BYTEA, manual_reason TEXT
);

CREATE TABLE fx_rate_fact (
id BIGINT PRIMARY KEY CHECK (id > 0), observation_id BIGINT NOT NULL, ordinal SMALLINT NOT NULL, base_currency TEXT NOT NULL, quote_currency TEXT NOT NULL,
    rate_numerator BIGINT NOT NULL CHECK (rate_numerator > 0), rate_denominator BIGINT NOT NULL CHECK (rate_denominator > 0), derivation TEXT NOT NULL,
    parent_fact_id_a BIGINT, parent_fact_id_b BIGINT, effective_at BIGINT NOT NULL,
    UNIQUE (observation_id,ordinal), FOREIGN KEY (observation_id) REFERENCES fx_rate_observation(id) ON DELETE RESTRICT
);

CREATE TABLE cost_usd_fact (
request_record_id BIGINT PRIMARY KEY, schema_version BIGINT NOT NULL CHECK (schema_version=2), source_coverage TEXT NOT NULL,
    usd_amount_picos BIGINT, input_fingerprint BYTEA NOT NULL, canonical_sha256 BYTEA NOT NULL, capture_source TEXT NOT NULL, created_at BIGINT NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES cost_fact(request_record_id) ON DELETE CASCADE
);

CREATE TABLE cost_usd_component (
request_record_id BIGINT NOT NULL, component_ordinal BIGINT NOT NULL, source_currency_code TEXT, source_amount_picos BIGINT, fx_rate_fact_id BIGINT,
    fx_numerator BIGINT, fx_denominator BIGINT, usd_amount_picos BIGINT, missing_reason TEXT,
    PRIMARY KEY (request_record_id,component_ordinal), FOREIGN KEY (request_record_id) REFERENCES cost_usd_fact(request_record_id) ON DELETE CASCADE
);

CREATE TABLE cost_usd_backfill_run (
run_id TEXT PRIMARY KEY, status TEXT NOT NULL, scan_upper_created_at BIGINT, scan_upper_request_record_id BIGINT, cursor_created_at BIGINT, cursor_request_record_id BIGINT,
    scanned_count BIGINT NOT NULL, succeeded_count BIGINT NOT NULL, skipped_count BIGINT NOT NULL, failed_count BIGINT NOT NULL,
    started_at BIGINT NOT NULL, finished_at BIGINT, error_code TEXT, updated_at BIGINT NOT NULL
);

CREATE TABLE cost_analysis_projection_state (
id BIGINT PRIMARY KEY, active_epoch BIGINT NOT NULL, mode TEXT NOT NULL, health TEXT NOT NULL, rolling_audit_cursor_request_record_id BIGINT,
    source_watermark_at BIGINT, projected_watermark_at BIGINT, last_success_at BIGINT, last_reconciliation_at BIGINT, last_rebuild_started_at BIGINT, last_rebuild_completed_at BIGINT,
    last_observed_pending BIGINT NOT NULL, last_observed_scanned BIGINT NOT NULL, last_observed_repaired BIGINT NOT NULL, last_observed_failed BIGINT NOT NULL,
    consecutive_failures BIGINT NOT NULL, last_safe_error_code TEXT, updated_at BIGINT NOT NULL
);

CREATE TABLE cost_analysis_request_projection (
request_record_id BIGINT PRIMARY KEY, projection_epoch BIGINT NOT NULL, source_presence_mask BIGINT NOT NULL, source_fingerprint BYTEA NOT NULL,
    source_changed_at BIGINT NOT NULL, projected_at BIGINT NOT NULL, cost_event_at BIGINT NOT NULL, api_key_id BIGINT NOT NULL,
    logical_model_id BIGINT, requested_model_namespace TEXT NOT NULL, requested_model_variant TEXT NOT NULL, downstream_protocol TEXT NOT NULL,
    request_operation TEXT NOT NULL, request_status TEXT NOT NULL, upstream_dispatched BOOLEAN NOT NULL,
    usage_applicability TEXT, usage_completeness TEXT, usage_finality TEXT, rating_status TEXT, settlement_status TEXT,
    known_account_amount_picos BIGINT, account_currency_code TEXT, component_count BIGINT NOT NULL, unknown_component_count BIGINT NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE cost_analysis_component_projection (
request_record_id BIGINT NOT NULL, component_ordinal BIGINT NOT NULL, component_role TEXT NOT NULL, provider_id BIGINT NOT NULL, model_id BIGINT NOT NULL,
    billing_scene TEXT NOT NULL, rating_status TEXT NOT NULL, source_currency_code TEXT, source_amount_picos BIGINT, account_amount_picos BIGINT,
    PRIMARY KEY (request_record_id,component_ordinal), FOREIGN KEY (request_record_id) REFERENCES cost_analysis_request_projection(request_record_id) ON DELETE CASCADE
);

CREATE TABLE metric_ingested_request_record (
request_record_id BIGINT PRIMARY KEY, ingested_at BIGINT NOT NULL, FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE metric_request_rollup_minute (
bucket_start_ms BIGINT NOT NULL, scope_type TEXT NOT NULL, scope_id TEXT NOT NULL, scope_label TEXT NOT NULL, label_received_at BIGINT NOT NULL,
    label_request_record_id BIGINT NOT NULL, request_count BIGINT NOT NULL, success_count BIGINT NOT NULL, error_count BIGINT NOT NULL, cancelled_count BIGINT NOT NULL,
    time_to_first_response_body_sum_ms BIGINT NOT NULL, time_to_first_response_body_count BIGINT NOT NULL, ttft_sum_ms BIGINT NOT NULL, ttft_count BIGINT NOT NULL,
    total_latency_sum_ms BIGINT NOT NULL, total_latency_count BIGINT NOT NULL, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL,
    PRIMARY KEY (bucket_start_ms,scope_type,scope_id)
);

CREATE TABLE metric_http_status_rollup_minute (
bucket_start_ms BIGINT NOT NULL, scope_type TEXT NOT NULL, scope_id TEXT NOT NULL, http_status BIGINT NOT NULL, count BIGINT NOT NULL,
    PRIMARY KEY (bucket_start_ms,scope_type,scope_id,http_status)
);

CREATE TABLE metric_usage_rollup_minute (
bucket_start_ms BIGINT NOT NULL, scope_type TEXT NOT NULL, scope_id TEXT NOT NULL, measure TEXT NOT NULL, direction TEXT NOT NULL,
    modality TEXT NOT NULL, cache_kind TEXT NOT NULL, purpose TEXT NOT NULL, accounting_scope TEXT NOT NULL,
    known_quantity_sum BIGINT NOT NULL, known_count BIGINT NOT NULL, unknown_count BIGINT NOT NULL, partial_fact_count BIGINT NOT NULL, non_final_fact_count BIGINT NOT NULL,
    PRIMARY KEY (bucket_start_ms,scope_type,scope_id,measure,direction,modality,cache_kind,purpose,accounting_scope)
);

CREATE TABLE manager_credential (
singleton_id SMALLINT PRIMARY KEY CHECK (singleton_id=1), password_verifier TEXT NOT NULL, credential_epoch TEXT NOT NULL CHECK (length(credential_epoch)=36),
    totp_secret_ciphertext BYTEA, totp_secret_nonce BYTEA, totp_secret_format_version INTEGER, totp_secret_key_fingerprint TEXT,
    totp_last_accepted_step BIGINT, totp_enabled_at BIGINT, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL
);

CREATE TABLE manager_auth_instance (
id BIGINT PRIMARY KEY CHECK (id > 0), current_refresh_jti TEXT NOT NULL UNIQUE, refresh_generation BIGINT NOT NULL, session_version BIGINT NOT NULL, signing_key_id TEXT NOT NULL,
    credential_epoch TEXT NOT NULL CHECK (length(credential_epoch)=36), created_at BIGINT NOT NULL, last_rotated_at BIGINT NOT NULL, idle_expires_at BIGINT NOT NULL, absolute_expires_at BIGINT NOT NULL,
    revoked_at BIGINT, revoked_reason TEXT
);

CREATE TABLE manager_totp_recovery_code (
code_id TEXT PRIMARY KEY, code_verifier TEXT NOT NULL, created_at BIGINT NOT NULL
);

ALTER TABLE provider ADD CONSTRAINT fk_provider_current_version FOREIGN KEY (id,current_version_id) REFERENCES provider_version(provider_id,id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE model ADD CONSTRAINT fk_model_current_version FOREIGN KEY (id,current_version_id) REFERENCES model_version(model_id,id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE logical_model ADD CONSTRAINT fk_logical_current_version FOREIGN KEY (id,current_version_id) REFERENCES logical_model_version(logical_model_id,id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE rate_card ADD CONSTRAINT fk_rate_card_current_version FOREIGN KEY (id,current_version_id) REFERENCES rate_card_version(rate_card_id,id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE model_billing_profile ADD CONSTRAINT fk_billing_profile_current_version FOREIGN KEY (id,current_version_id) REFERENCES model_billing_profile_version(profile_id,id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE api_key ADD CONSTRAINT fk_api_key_current_version FOREIGN KEY (id,current_version_id) REFERENCES api_key_version(api_key_id,id) DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE request_patch_variant ADD CONSTRAINT fk_patch_current_version FOREIGN KEY (id,current_version_id) REFERENCES request_patch_variant_version(variant_id,id) DEFERRABLE INITIALLY DEFERRED;

CREATE FUNCTION r102_reject_immutable() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION '% is immutable', TG_TABLE_NAME USING ERRCODE='23000'; END
$$;

CREATE FUNCTION r102_provider_credential_lifecycle() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT (
        NEW.id = OLD.id AND NEW.provider_id = OLD.provider_id AND NEW.credential_form = OLD.credential_form
        AND NEW.key_prefix = OLD.key_prefix AND NEW.key_last4 = OLD.key_last4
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
$$;
CREATE TRIGGER trg_provider_credential_lifecycle BEFORE UPDATE ON provider_credential
    FOR EACH ROW EXECUTE FUNCTION r102_provider_credential_lifecycle();
CREATE TRIGGER trg_provider_credential_no_delete BEFORE DELETE ON provider_credential
    FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();

CREATE TRIGGER trg_immutable_provider_version BEFORE UPDATE OR DELETE ON provider_version FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();
CREATE TRIGGER trg_immutable_model_version BEFORE UPDATE OR DELETE ON model_version FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();
CREATE TRIGGER trg_immutable_model_capability BEFORE UPDATE OR DELETE ON model_version_capability FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();
CREATE TRIGGER trg_immutable_logical_version BEFORE UPDATE OR DELETE ON logical_model_version FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();
CREATE TRIGGER trg_immutable_logical_capability BEFORE UPDATE OR DELETE ON logical_model_version_capability FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();
CREATE TRIGGER trg_immutable_billing_version BEFORE UPDATE OR DELETE ON model_billing_profile_version FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();
CREATE TRIGGER trg_immutable_rate_profile BEFORE UPDATE OR DELETE ON rate_price_profile FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();
CREATE TRIGGER trg_immutable_rate_window BEFORE UPDATE OR DELETE ON rate_schedule_window FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();
CREATE TRIGGER trg_immutable_rate_band BEFORE UPDATE OR DELETE ON rate_price_band FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();
CREATE TRIGGER trg_immutable_rate_item BEFORE UPDATE OR DELETE ON rate_price_item FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();
CREATE TRIGGER trg_immutable_rate_spec BEFORE UPDATE OR DELETE ON rate_image_spec_price FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();
CREATE TRIGGER trg_immutable_cost_usd_fact BEFORE UPDATE OR DELETE ON cost_usd_fact FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();
CREATE TRIGGER trg_immutable_cost_usd_component BEFORE UPDATE OR DELETE ON cost_usd_component FOR EACH ROW EXECUTE FUNCTION r102_reject_immutable();

CREATE FUNCTION r102_validate_logical_capability_policy() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM logical_model_version v WHERE v.id=NEW.logical_model_version_id AND v.capability_policy='ALLOW_ONLY') THEN
        RAISE EXCEPTION 'FOLLOW_TARGET cannot persist declared capabilities' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END
$$;
CREATE TRIGGER trg_logical_capability_policy BEFORE INSERT ON logical_model_version_capability FOR EACH ROW EXECUTE FUNCTION r102_validate_logical_capability_policy();

CREATE FUNCTION r102_validate_billing_binding_scene() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.rate_card_id IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM model_billing_profile p
        JOIN rate_card c ON c.id=NEW.rate_card_id AND c.billing_scene=p.billing_scene
        JOIN rate_card_version v ON v.id=NEW.rate_card_version_id AND v.rate_card_id=c.id
        WHERE p.id=NEW.profile_id AND p.model_id=NEW.model_id
    ) THEN
        RAISE EXCEPTION 'billing profile binding owner or scene mismatch' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END
$$;
CREATE TRIGGER trg_billing_binding_scene BEFORE INSERT ON model_billing_profile_version FOR EACH ROW EXECUTE FUNCTION r102_validate_billing_binding_scene();

CREATE UNIQUE INDEX uq_provider_live_key ON provider(provider_key) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_provider_live_name ON provider(current_name) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_model_live_public_name ON model(provider_id,current_public_name) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_logical_model_live_public_name ON logical_model(current_public_name) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_api_key_live_name ON api_key(current_name) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_api_key_active_credential ON api_key_credential(api_key_id) WHERE revoked_at IS NULL;

CREATE UNIQUE INDEX uq_api_key_active_hash ON api_key_credential(api_key_hash) WHERE api_key_hash IS NOT NULL;

CREATE INDEX idx_request_record_received ON request_record(received_at DESC,record_id DESC);

CREATE INDEX idx_request_record_api_key ON request_record(api_key_id,received_at DESC,record_id DESC);

CREATE INDEX idx_cost_analysis_time ON cost_analysis_request_projection(projection_epoch,cost_event_at DESC,request_record_id DESC);

SET CONSTRAINTS ALL DEFERRED;
INSERT INTO provider (
    id,current_version_id,provider_key,current_name,revision,deleted_at,created_at,updated_at,balance_query_config_json
) SELECT id,current_version_id,provider_key,current_name,revision,deleted_at,created_at,updated_at,balance_query_config_json
FROM r102_keep_provider ORDER BY id;

INSERT INTO provider_version (
    id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,
    channel_type,config_structure_version,config_json
) SELECT id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,
         channel_type,config_structure_version,config_json
FROM r102_keep_provider_version ORDER BY provider_id,version_no;

INSERT INTO provider_credential (
    id,provider_id,description,key_prefix,key_last4,secret_ciphertext,secret_nonce,
    secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,deleted_at,
    created_at,updated_at,credential_form
) SELECT id,provider_id,description,key_prefix,key_last4,secret_ciphertext,secret_nonce,
         secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,deleted_at,
         created_at,updated_at,credential_form
FROM r102_keep_provider_credential ORDER BY id;

INSERT INTO model (
    id,provider_id,current_version_id,current_public_name,revision,deleted_at,created_at,updated_at
) SELECT id,provider_id,current_version_id,current_public_name,revision,deleted_at,created_at,updated_at
FROM r102_keep_model ORDER BY id;

INSERT INTO model_version (
    id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,
    direct_access_enabled,default_image_tool_model_id,created_at
) SELECT id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,
         direct_access_enabled,NULL,created_at
FROM r102_keep_model_version ORDER BY model_id,version_no;

INSERT INTO model_version_capability(model_version_id,capability)
SELECT v.id,
       CASE m.model_kind
           WHEN 'CHAT' THEN 'CONVERSATION'
           WHEN 'EMBEDDING' THEN 'EMBEDDING'
           WHEN 'RERANK' THEN 'RERANK'
       END
FROM r102_keep_model_version v
JOIN r102_keep_model m ON m.id=v.model_id
ORDER BY v.id;

INSERT INTO logical_model (
    id,current_version_id,current_public_name,description,revision,deleted_at,created_at,updated_at
) SELECT id,current_version_id,current_public_name,description,revision,deleted_at,created_at,updated_at
FROM r102_keep_logical_model ORDER BY id;

INSERT INTO logical_model_version (
    id,logical_model_id,version_no,public_name,target_model_id,is_enabled,capability_policy,created_at
) SELECT id,logical_model_id,version_no,public_name,target_model_id,is_enabled,'FOLLOW_TARGET',created_at
FROM r102_keep_logical_model_version ORDER BY logical_model_id,version_no;

INSERT INTO model_billing_profile (
    id,model_id,billing_scene,current_version_id,revision,created_at,updated_at
) SELECT id,id,
         CASE model_kind
             WHEN 'CHAT' THEN 'CONVERSATION'
             WHEN 'EMBEDDING' THEN 'EMBEDDING'
             WHEN 'RERANK' THEN 'RERANK'
         END,
         current_version_id,revision,created_at,updated_at
FROM r102_keep_model ORDER BY id;

INSERT INTO model_billing_profile_version (
    id,profile_id,model_id,version_no,billing_mode,rate_card_id,rate_card_version_id,created_at
) SELECT current_version_id,id,id,1,billing_mode,NULL,NULL,updated_at
FROM r102_keep_model ORDER BY id;

INSERT INTO pricing_adjustment (
    id,model_id,name,description,factor_ppm,starts_at,ends_at,stopped_at,created_at
) SELECT id,model_id,name,description,factor_ppm,starts_at,ends_at,stopped_at,created_at
FROM r102_keep_pricing_adjustment ORDER BY id;

INSERT INTO request_patch_variant (
    id,model_id,current_version_id,current_suffix,revision,deleted_at,created_at,updated_at,
    provider_id,request_contract
) SELECT id,model_id,current_version_id,current_suffix,revision,deleted_at,created_at,updated_at,
         provider_id,request_contract
FROM r102_keep_request_patch_variant ORDER BY id;

INSERT INTO request_patch_variant_version (
    id,variant_id,version_no,suffix,is_enabled,expose_in_models,rules_schema_version,
    rules_payload,payload_hash,created_at
) SELECT id,variant_id,version_no,suffix,is_enabled,expose_in_models,rules_schema_version,
         rules_payload,payload_hash,created_at
FROM r102_keep_request_patch_variant_version ORDER BY variant_id,version_no;

INSERT INTO api_key (
    id,current_version_id,current_name,description,revision,deleted_at,created_at,updated_at
) SELECT id,current_version_id,current_name,description,revision,deleted_at,created_at,updated_at
FROM r102_keep_api_key ORDER BY id;

INSERT INTO api_key_version (
    id,api_key_id,version_no,name,is_enabled,expires_at,default_action,rate_limit_rpm,
    max_concurrent_requests,quota_daily_requests,quota_daily_tokens,quota_monthly_tokens,created_at
) SELECT id,api_key_id,version_no,name,is_enabled,expires_at,default_action,rate_limit_rpm,
         max_concurrent_requests,quota_daily_requests,quota_daily_tokens,quota_monthly_tokens,created_at
FROM r102_keep_api_key_version ORDER BY api_key_id,version_no;

INSERT INTO api_key_credential (
    id,api_key_id,api_key_hash,key_prefix,key_last4,secret_ciphertext,secret_nonce,
    secret_format_version,secret_key_fingerprint,created_at,revoked_at
) SELECT id,api_key_id,api_key_hash,key_prefix,key_last4,secret_ciphertext,secret_nonce,
         secret_format_version,secret_key_fingerprint,created_at,revoked_at
FROM r102_keep_api_key_credential ORDER BY id;

INSERT INTO api_key_version_acl_rule (
    api_key_version_id,rule_order,is_enabled,effect,target_kind,provider_id,model_id,
    logical_model_id,note
) SELECT api_key_version_id,rule_order,is_enabled,effect,target_kind,provider_id,model_id,
         logical_model_id,note
FROM r102_keep_api_key_version_acl_rule ORDER BY api_key_version_id,rule_order;

INSERT INTO api_key_quota_rollup (
    api_key_id,window_kind,window_start,request_count,known_token_lower_bound,token_usage_gap_count
) SELECT api_key_id,window_kind,window_start,request_count,known_token_lower_bound,token_usage_gap_count
FROM r102_keep_api_key_quota_rollup ORDER BY api_key_id,window_kind,window_start;

INSERT INTO credit_account (
    id,api_key_id,currency_code,status,revision,created_at,updated_at,closed_at
) SELECT id,api_key_id,currency_code,status,revision,created_at,updated_at,closed_at
FROM r102_keep_credit_account ORDER BY id;

INSERT INTO credit_balance_projection (
    credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at
) SELECT credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at
FROM r102_keep_credit_balance_projection ORDER BY credit_account_id;

INSERT INTO credit_adjustment_receipt (
    operation_id,credit_account_id,operation,requested_amount_picos,applied_delta_picos,
    resulting_available_amount_picos,balance_revision,reason,created_at
) SELECT operation_id,credit_account_id,operation,requested_amount_picos,applied_delta_picos,
         resulting_available_amount_picos,balance_revision,reason,created_at
FROM r102_keep_credit_adjustment_receipt ORDER BY created_at,operation_id;

INSERT INTO credit_replenishment_plan (
    id,credit_account_id,revision,enabled,next_scheduled_at,created_at,updated_at
) SELECT id,credit_account_id,revision,enabled,next_scheduled_at,created_at,updated_at
FROM r102_keep_credit_replenishment_plan ORDER BY id;

INSERT INTO credit_replenishment_plan_version (
    id,plan_id,version_no,schema_version,mode,amount_picos,cap_amount_picos,interval_kind,
    timezone,effective_from,created_at
) SELECT id,plan_id,version_no,schema_version,mode,amount_picos,cap_amount_picos,interval_kind,
         timezone,effective_from,created_at
FROM r102_keep_credit_replenishment_plan_version ORDER BY plan_id,version_no;

INSERT INTO credit_replenishment_cycle (
    id,credit_account_id,plan_id,plan_version_id,local_cycle_key,scheduled_at,
    balance_before_picos,granted_amount_picos,created_at
) SELECT id,credit_account_id,plan_id,plan_version_id,local_cycle_key,scheduled_at,
         balance_before_picos,granted_amount_picos,created_at
FROM r102_keep_credit_replenishment_cycle ORDER BY id;

INSERT INTO credit_transaction (
    id,credit_account_id,kind,amount_picos,manager_operation_id,request_record_id,
    replenishment_cycle_id,created_at
) SELECT id,credit_account_id,kind,amount_picos,manager_operation_id,NULL,
         replenishment_cycle_id,created_at
FROM r102_keep_credit_transaction ORDER BY id;

INSERT INTO manager_credential (
    singleton_id,password_verifier,credential_epoch,totp_secret_ciphertext,totp_secret_nonce,
    totp_secret_format_version,totp_secret_key_fingerprint,totp_last_accepted_step,
    totp_enabled_at,created_at,updated_at
) SELECT singleton_id,password_verifier,credential_epoch,totp_secret_ciphertext,totp_secret_nonce,
         totp_secret_format_version,totp_secret_key_fingerprint,totp_last_accepted_step,
         totp_enabled_at,created_at,updated_at
FROM r102_keep_manager_credential ORDER BY singleton_id;

INSERT INTO manager_auth_instance (
    id,current_refresh_jti,refresh_generation,session_version,signing_key_id,credential_epoch,
    created_at,last_rotated_at,idle_expires_at,absolute_expires_at,revoked_at,revoked_reason
) SELECT id,current_refresh_jti,refresh_generation,session_version,signing_key_id,credential_epoch,
         created_at,last_rotated_at,idle_expires_at,absolute_expires_at,revoked_at,revoked_reason
FROM r102_keep_manager_auth_instance ORDER BY id;

INSERT INTO manager_totp_recovery_code(code_id,code_verifier,created_at)
SELECT code_id,code_verifier,created_at
FROM r102_keep_manager_totp_recovery_code ORDER BY code_id;

DELETE FROM fx_rate_source_state;
INSERT INTO fx_rate_source_state (
    id,automatic_enabled,revision,last_attempt_at,last_success_at,last_error_code,updated_at
) SELECT id,automatic_enabled,revision,last_attempt_at,last_success_at,last_error_code,updated_at
FROM r102_keep_fx_rate_source_state ORDER BY id;

INSERT INTO fx_rate_observation (
    id,kind,provider,provider_date,published_at,observed_at,server_local_date,
    idempotency_sha256,raw_sha256,manual_reason
) SELECT id,kind,provider,provider_date,published_at,observed_at,server_local_date,
         idempotency_sha256,raw_sha256,manual_reason
FROM r102_keep_fx_rate_observation ORDER BY id;

INSERT INTO fx_rate_fact (
    id,observation_id,ordinal,base_currency,quote_currency,rate_numerator,rate_denominator,
    derivation,parent_fact_id_a,parent_fact_id_b,effective_at
) SELECT id,observation_id,ordinal,base_currency,quote_currency,rate_numerator,rate_denominator,
         derivation,parent_fact_id_a,parent_fact_id_b,effective_at
FROM r102_keep_fx_rate_fact ORDER BY id;
