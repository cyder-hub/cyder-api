-- R10.2 retained-data increment from the registered R10.3 schema.
CREATE TEMP TABLE r102_keep_provider AS SELECT * FROM provider;
CREATE TEMP TABLE r102_keep_provider_version AS SELECT * FROM provider_version;
CREATE TEMP TABLE r102_keep_provider_credential AS SELECT * FROM provider_credential;

CREATE TEMP TABLE r102_keep_model AS SELECT * FROM model;
CREATE TEMP TABLE r102_keep_model_version AS SELECT * FROM model_version;
CREATE TEMP TABLE r102_keep_logical_model AS SELECT * FROM logical_model;
CREATE TEMP TABLE r102_keep_logical_model_version AS SELECT * FROM logical_model_version;
CREATE TEMP TABLE r102_keep_pricing_adjustment AS SELECT * FROM pricing_adjustment;

CREATE TEMP TABLE r102_keep_request_patch_variant AS SELECT * FROM request_patch_variant;
CREATE TEMP TABLE r102_keep_request_patch_variant_version AS SELECT * FROM request_patch_variant_version;

CREATE TEMP TABLE r102_keep_api_key AS SELECT * FROM api_key;
CREATE TEMP TABLE r102_keep_api_key_version AS SELECT * FROM api_key_version;
CREATE TEMP TABLE r102_keep_api_key_credential AS SELECT * FROM api_key_credential;
CREATE TEMP TABLE r102_keep_api_key_version_acl_rule AS SELECT * FROM api_key_version_acl_rule;
CREATE TEMP TABLE r102_keep_api_key_quota_rollup AS SELECT * FROM api_key_quota_rollup;

CREATE TEMP TABLE r102_keep_credit_account AS SELECT * FROM credit_account;
CREATE TEMP TABLE r102_keep_credit_balance_projection AS SELECT * FROM credit_balance_projection;
CREATE TEMP TABLE r102_keep_credit_adjustment_receipt AS SELECT * FROM credit_adjustment_receipt;
CREATE TEMP TABLE r102_keep_credit_replenishment_plan AS SELECT * FROM credit_replenishment_plan;
CREATE TEMP TABLE r102_keep_credit_replenishment_plan_version AS SELECT * FROM credit_replenishment_plan_version;
CREATE TEMP TABLE r102_keep_credit_replenishment_cycle AS SELECT * FROM credit_replenishment_cycle;
CREATE TEMP TABLE r102_keep_credit_transaction AS
SELECT * FROM credit_transaction WHERE kind <> 'COST_DEBIT';

CREATE TEMP TABLE r102_keep_manager_credential AS SELECT * FROM manager_credential;
CREATE TEMP TABLE r102_keep_manager_auth_instance AS SELECT * FROM manager_auth_instance;
CREATE TEMP TABLE r102_keep_manager_totp_recovery_code AS SELECT * FROM manager_totp_recovery_code;

CREATE TEMP TABLE r102_keep_fx_rate_source_state AS SELECT * FROM fx_rate_source_state;
CREATE TEMP TABLE r102_keep_fx_rate_observation AS SELECT * FROM fx_rate_observation;
CREATE TEMP TABLE r102_keep_fx_rate_fact AS SELECT * FROM fx_rate_fact;

PRAGMA foreign_keys = OFF;

DROP TABLE IF EXISTS manager_totp_recovery_code;
DROP TABLE IF EXISTS manager_auth_instance;
DROP TABLE IF EXISTS manager_credential;
DROP TABLE IF EXISTS metric_usage_rollup_minute;
DROP TABLE IF EXISTS metric_http_status_rollup_minute;
DROP TABLE IF EXISTS metric_request_rollup_minute;
DROP TABLE IF EXISTS metric_ingested_request_record;
DROP TABLE IF EXISTS cost_analysis_component_projection;
DROP TABLE IF EXISTS cost_analysis_request_projection;
DROP TABLE IF EXISTS cost_analysis_projection_state;
DROP TABLE IF EXISTS cost_usd_backfill_run;
DROP TABLE IF EXISTS cost_usd_component;
DROP TABLE IF EXISTS cost_usd_fact;
DROP TABLE IF EXISTS fx_rate_fact;
DROP TABLE IF EXISTS fx_rate_observation;
DROP TABLE IF EXISTS fx_rate_source_state;
DROP TABLE IF EXISTS credit_replenishment_cycle;
DROP TABLE IF EXISTS credit_replenishment_plan_version;
DROP TABLE IF EXISTS credit_replenishment_plan;
DROP TABLE IF EXISTS credit_adjustment_receipt;
DROP TABLE IF EXISTS credit_transaction;
DROP TABLE IF EXISTS credit_settlement_component;
DROP TABLE IF EXISTS credit_settlement;
DROP TABLE IF EXISTS credit_balance_projection;
DROP TABLE IF EXISTS credit_account;
DROP TABLE IF EXISTS cost_issue;
DROP TABLE IF EXISTS cost_line;
DROP TABLE IF EXISTS cost_component;
DROP TABLE IF EXISTS cost_fact;
DROP TABLE IF EXISTS request_transform_issue_projection;
DROP TABLE IF EXISTS request_transform_segment_projection;
DROP TABLE IF EXISTS request_artifact;
DROP TABLE IF EXISTS request_diagnostic;
DROP TABLE IF EXISTS request_image_spec;
DROP TABLE IF EXISTS request_image_result;
DROP TABLE IF EXISTS request_usage_quantity;
DROP TABLE IF EXISTS request_usage_fact;
DROP TABLE IF EXISTS request_execution_component;
DROP TABLE IF EXISTS request_channel_api_snapshot;
DROP TABLE IF EXISTS request_record_detail;
DROP TABLE IF EXISTS request_record;
DROP TABLE IF EXISTS request_patch_variant_version;
DROP TABLE IF EXISTS request_patch_variant;
DROP TABLE IF EXISTS api_key_quota_rollup;
DROP TABLE IF EXISTS api_key_version_acl_rule;
DROP TABLE IF EXISTS api_key_credential;
DROP TABLE IF EXISTS api_key_version;
DROP TABLE IF EXISTS api_key;
DROP TABLE IF EXISTS pricing_adjustment;
DROP TABLE IF EXISTS model_billing_profile_version;
DROP TABLE IF EXISTS model_billing_profile;
DROP TABLE IF EXISTS rate_image_spec_price;
DROP TABLE IF EXISTS rate_price_item;
DROP TABLE IF EXISTS rate_price_band;
DROP TABLE IF EXISTS rate_schedule_window;
DROP TABLE IF EXISTS rate_price_profile;
DROP TABLE IF EXISTS rate_card_version;
DROP TABLE IF EXISTS rate_card;
DROP TABLE IF EXISTS logical_model_version_capability;
DROP TABLE IF EXISTS logical_model_version;
DROP TABLE IF EXISTS logical_model;
DROP TABLE IF EXISTS model_version_capability;
DROP TABLE IF EXISTS model_version;
DROP TABLE IF EXISTS model;
DROP TABLE IF EXISTS provider_credential;
DROP TABLE IF EXISTS provider_version;
DROP TABLE IF EXISTS provider;
PRAGMA foreign_keys = ON;

DROP TABLE IF EXISTS cost_analysis_measure_projection;
DROP TABLE IF EXISTS request_record_usd_initial;
DROP TABLE IF EXISTS usage_fact;

-- R10.2 image capability structures installed by the retained-data increment.
PRAGMA foreign_keys = ON;


CREATE TABLE provider (
id INTEGER PRIMARY KEY CHECK (id > 0),
    current_version_id INTEGER NOT NULL CHECK (current_version_id > 0),
    provider_key TEXT NOT NULL CHECK (length(provider_key) BETWEEN 1 AND 120),
    current_name TEXT NOT NULL CHECK (length(current_name) BETWEEN 1 AND 120),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    deleted_at INTEGER,
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
    balance_query_config_json TEXT,
    UNIQUE (id, current_version_id),
    FOREIGN KEY (id, current_version_id) REFERENCES provider_version(provider_id, id) DEFERRABLE INITIALLY DEFERRED
);

CREATE TABLE provider_version (
id INTEGER PRIMARY KEY CHECK (id > 0),
    provider_id INTEGER NOT NULL CHECK (provider_id > 0),
    version_no INTEGER NOT NULL CHECK (version_no > 0),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    is_enabled BOOLEAN NOT NULL,
    credential_selection_mode TEXT NOT NULL CHECK (credential_selection_mode IN ('QUEUE','RANDOM')),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    channel_type TEXT NOT NULL CHECK (channel_type IN ('OPENAI','ANTHROPIC','GEMINI','VERTEX_AI','OPENAI_COMPATIBLE','RESPONSES_COMPATIBLE','ANTHROPIC_COMPATIBLE','GEMINI_COMPATIBLE','DEEPSEEK','CLINEPASS')),
    config_structure_version INTEGER NOT NULL CHECK (config_structure_version IN (1,2)),
    config_json TEXT NOT NULL CHECK (length(config_json) <= 8192),
    UNIQUE (provider_id, version_no), UNIQUE (provider_id, id), UNIQUE (provider_id, id, channel_type),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT
);

CREATE TABLE provider_credential (
id INTEGER PRIMARY KEY CHECK (id > 0), provider_id INTEGER NOT NULL CHECK (provider_id > 0),
    description TEXT, key_prefix TEXT NOT NULL, key_last4 TEXT NOT NULL,
    secret_ciphertext BLOB, secret_nonce BLOB, secret_format_version INTEGER, secret_key_fingerprint TEXT, secret_hmac TEXT,
    is_enabled BOOLEAN NOT NULL, deleted_at INTEGER, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
    credential_form TEXT NOT NULL CHECK (credential_form IN ('API_KEY','VERTEX_SERVICE_ACCOUNT')),
    UNIQUE (provider_id,id), UNIQUE (provider_id,id,credential_form),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT,
    CHECK ((deleted_at IS NULL AND secret_ciphertext IS NOT NULL AND secret_nonce IS NOT NULL AND secret_format_version > 0 AND secret_key_fingerprint IS NOT NULL AND secret_hmac IS NOT NULL) OR (deleted_at IS NOT NULL AND is_enabled = 0 AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL AND secret_hmac IS NULL))
);

CREATE TABLE model (
id INTEGER PRIMARY KEY CHECK (id > 0), provider_id INTEGER NOT NULL CHECK (provider_id > 0),
    current_version_id INTEGER NOT NULL CHECK (current_version_id > 0), current_public_name TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision >= 0), deleted_at INTEGER, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
    UNIQUE (provider_id,id), UNIQUE (id,current_version_id),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT,
    FOREIGN KEY (id,current_version_id) REFERENCES model_version(model_id,id) DEFERRABLE INITIALLY DEFERRED
);

CREATE TABLE model_version (
id INTEGER PRIMARY KEY CHECK (id > 0), model_id INTEGER NOT NULL CHECK (model_id > 0), provider_id INTEGER NOT NULL CHECK (provider_id > 0),
    version_no INTEGER NOT NULL CHECK (version_no > 0), public_name TEXT NOT NULL CHECK (length(public_name) BETWEEN 1 AND 255),
    upstream_model_name TEXT NOT NULL CHECK (length(upstream_model_name) BETWEEN 1 AND 1024), is_enabled BOOLEAN NOT NULL,
    direct_access_enabled BOOLEAN NOT NULL, default_image_tool_model_id INTEGER, created_at INTEGER NOT NULL,
    UNIQUE (model_id,version_no), UNIQUE (model_id,id), UNIQUE (id,provider_id),
    FOREIGN KEY (provider_id,model_id) REFERENCES model(provider_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (provider_id,default_image_tool_model_id) REFERENCES model(provider_id,id) ON DELETE RESTRICT
);

CREATE TABLE model_version_capability (
model_version_id INTEGER NOT NULL, capability TEXT NOT NULL CHECK (capability IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','CONVERSATION_IMAGE_OUTPUT','HOSTED_IMAGE_TOOL')),
    PRIMARY KEY (model_version_id,capability), FOREIGN KEY (model_version_id) REFERENCES model_version(id) ON DELETE CASCADE
);

CREATE TABLE logical_model (
id INTEGER PRIMARY KEY CHECK (id > 0), current_version_id INTEGER NOT NULL CHECK (current_version_id > 0), current_public_name TEXT NOT NULL,
    description TEXT, revision INTEGER NOT NULL CHECK (revision >= 0), deleted_at INTEGER, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
    UNIQUE (id,current_version_id), FOREIGN KEY (id,current_version_id) REFERENCES logical_model_version(logical_model_id,id) DEFERRABLE INITIALLY DEFERRED
);

CREATE TABLE logical_model_version (
id INTEGER PRIMARY KEY CHECK (id > 0), logical_model_id INTEGER NOT NULL CHECK (logical_model_id > 0), version_no INTEGER NOT NULL CHECK (version_no > 0),
    public_name TEXT NOT NULL, target_model_id INTEGER NOT NULL CHECK (target_model_id > 0), is_enabled BOOLEAN NOT NULL,
    capability_policy TEXT NOT NULL CHECK (capability_policy IN ('FOLLOW_TARGET','ALLOW_ONLY')), created_at INTEGER NOT NULL,
    UNIQUE (logical_model_id,version_no), UNIQUE (logical_model_id,id),
    FOREIGN KEY (logical_model_id) REFERENCES logical_model(id) ON DELETE RESTRICT,
    FOREIGN KEY (target_model_id) REFERENCES model(id) ON DELETE RESTRICT
);

CREATE TABLE logical_model_version_capability (
logical_model_version_id INTEGER NOT NULL, capability TEXT NOT NULL CHECK (capability IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','CONVERSATION_IMAGE_OUTPUT','HOSTED_IMAGE_TOOL')),
    PRIMARY KEY (logical_model_version_id,capability), FOREIGN KEY (logical_model_version_id) REFERENCES logical_model_version(id) ON DELETE CASCADE
);

CREATE TABLE rate_card (
id INTEGER PRIMARY KEY CHECK (id > 0), name_key TEXT NOT NULL UNIQUE, name TEXT NOT NULL, description TEXT,
    billing_scene TEXT NOT NULL CHECK (billing_scene IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','HOSTED_IMAGE_TOOL')),
    currency_code TEXT NOT NULL CHECK (length(currency_code)=3), current_version_id INTEGER NOT NULL, revision INTEGER NOT NULL CHECK (revision >= 0),
    archived_at INTEGER, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
    UNIQUE (id,current_version_id), FOREIGN KEY (id,current_version_id) REFERENCES rate_card_version(rate_card_id,id) DEFERRABLE INITIALLY DEFERRED
);

CREATE TABLE rate_card_version (
id INTEGER PRIMARY KEY CHECK (id > 0), rate_card_id INTEGER NOT NULL, version_no INTEGER NOT NULL CHECK (version_no > 0), effective_from INTEGER NOT NULL,
    pricing_schema_version INTEGER NOT NULL CHECK (pricing_schema_version=2), canonical_sha256 BLOB NOT NULL, cancelled_at INTEGER, cancellation_reason TEXT, created_at INTEGER NOT NULL,
    UNIQUE (rate_card_id,version_no), UNIQUE (rate_card_id,id), FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT,
    CHECK ((cancelled_at IS NULL) = (cancellation_reason IS NULL))
);

CREATE TABLE rate_price_profile (
id INTEGER PRIMARY KEY CHECK (id > 0), rate_card_version_id INTEGER NOT NULL, profile_kind TEXT NOT NULL CHECK (profile_kind IN ('STANDARD','PERIODIC_DEFAULT','PERIODIC_ALTERNATE')),
    timezone TEXT, tier_measure TEXT, tier_direction TEXT, tier_modality TEXT, tier_cache TEXT, tier_purpose TEXT,
    UNIQUE (rate_card_version_id,profile_kind), FOREIGN KEY (rate_card_version_id) REFERENCES rate_card_version(id) ON DELETE CASCADE
);

CREATE TABLE rate_schedule_window (
price_profile_id INTEGER NOT NULL, ordinal INTEGER NOT NULL CHECK (ordinal >= 0), day_selector TEXT NOT NULL CHECK (day_selector IN ('EVERY_DAY','WEEKDAYS','WEEKENDS','EXPLICIT_DAYS')),
    weekdays_mask INTEGER, start_minute INTEGER NOT NULL CHECK (start_minute BETWEEN 0 AND 1439), end_minute INTEGER NOT NULL CHECK (end_minute BETWEEN 1 AND 1440),
    PRIMARY KEY (price_profile_id,ordinal), FOREIGN KEY (price_profile_id) REFERENCES rate_price_profile(id) ON DELETE CASCADE,
    CHECK (start_minute < end_minute)
);

CREATE TABLE rate_price_band (
id INTEGER PRIMARY KEY CHECK (id > 0), price_profile_id INTEGER NOT NULL, ordinal INTEGER NOT NULL CHECK (ordinal >= 0), min_basis_quantity INTEGER NOT NULL CHECK (min_basis_quantity >= 0),
    UNIQUE (price_profile_id,ordinal), UNIQUE (price_profile_id,min_basis_quantity), FOREIGN KEY (price_profile_id) REFERENCES rate_price_profile(id) ON DELETE CASCADE
);

CREATE TABLE rate_price_item (
id INTEGER PRIMARY KEY CHECK (id > 0), price_band_id INTEGER NOT NULL, ordinal INTEGER NOT NULL CHECK (ordinal >= 0), selector_kind TEXT NOT NULL CHECK (selector_kind IN ('REQUEST_COUNT','USAGE')),
    measure TEXT, direction TEXT, modality TEXT, cache_kind TEXT, purpose TEXT, accounting_scope TEXT,
    unit_price_kind TEXT NOT NULL CHECK (unit_price_kind IN ('FLAT','SPEC_TABLE')), amount_picos INTEGER, pricing_quantity INTEGER NOT NULL CHECK (pricing_quantity > 0),
    charge_trigger TEXT, dimension_mask INTEGER NOT NULL CHECK (dimension_mask BETWEEN 0 AND 7), unmatched_spec_default_picos INTEGER,
    UNIQUE (price_band_id,ordinal), FOREIGN KEY (price_band_id) REFERENCES rate_price_band(id) ON DELETE CASCADE,
    CHECK ((unit_price_kind='FLAT' AND amount_picos IS NOT NULL AND amount_picos >= 0 AND dimension_mask=0 AND unmatched_spec_default_picos IS NULL) OR (unit_price_kind='SPEC_TABLE' AND amount_picos IS NULL AND dimension_mask>0 AND (unmatched_spec_default_picos IS NULL OR unmatched_spec_default_picos >= 0)))
);

CREATE TABLE rate_image_spec_price (
price_item_id INTEGER NOT NULL, ordinal INTEGER NOT NULL CHECK (ordinal >= 0), spec_key TEXT NOT NULL, width INTEGER, height INTEGER,
    resolution_namespace TEXT, resolution_value TEXT, quality_namespace TEXT, quality_value TEXT, amount_picos INTEGER NOT NULL CHECK (amount_picos >= 0),
    PRIMARY KEY (price_item_id,ordinal), UNIQUE (price_item_id,spec_key), FOREIGN KEY (price_item_id) REFERENCES rate_price_item(id) ON DELETE CASCADE,
    CHECK ((width IS NULL)=(height IS NULL))
);

CREATE TABLE model_billing_profile (
id INTEGER PRIMARY KEY CHECK (id > 0), model_id INTEGER NOT NULL, billing_scene TEXT NOT NULL CHECK (billing_scene IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','HOSTED_IMAGE_TOOL')),
    current_version_id INTEGER NOT NULL, revision INTEGER NOT NULL CHECK (revision >= 0), created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
    UNIQUE (model_id,billing_scene), UNIQUE (id,current_version_id), UNIQUE (model_id,id),
    FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT,
    FOREIGN KEY (id,current_version_id) REFERENCES model_billing_profile_version(profile_id,id) DEFERRABLE INITIALLY DEFERRED
);

CREATE TABLE model_billing_profile_version (
id INTEGER PRIMARY KEY CHECK (id > 0), profile_id INTEGER NOT NULL, model_id INTEGER NOT NULL, version_no INTEGER NOT NULL CHECK (version_no > 0),
    billing_mode TEXT NOT NULL CHECK (billing_mode IN ('FREE','METERED')), rate_card_id INTEGER, rate_card_version_id INTEGER, created_at INTEGER NOT NULL,
    UNIQUE (profile_id,version_no), UNIQUE (profile_id,id),
    FOREIGN KEY (model_id,profile_id) REFERENCES model_billing_profile(model_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (rate_card_id,rate_card_version_id) REFERENCES rate_card_version(rate_card_id,id) ON DELETE RESTRICT,
    CHECK ((rate_card_id IS NULL AND rate_card_version_id IS NULL) OR (rate_card_id IS NOT NULL AND rate_card_version_id IS NOT NULL))
);

CREATE TABLE pricing_adjustment (
id INTEGER PRIMARY KEY CHECK (id > 0), model_id INTEGER NOT NULL, name TEXT NOT NULL, description TEXT, factor_ppm INTEGER NOT NULL CHECK (factor_ppm >= 0),
    starts_at INTEGER NOT NULL, ends_at INTEGER, stopped_at INTEGER, created_at INTEGER NOT NULL,
    FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT, CHECK (ends_at IS NULL OR ends_at > starts_at)
);

CREATE TABLE api_key (
id INTEGER PRIMARY KEY CHECK (id > 0), current_version_id INTEGER NOT NULL, current_name TEXT NOT NULL, description TEXT, revision INTEGER NOT NULL CHECK (revision >= 0),
    deleted_at INTEGER, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, UNIQUE (id,current_version_id),
    FOREIGN KEY (id,current_version_id) REFERENCES api_key_version(api_key_id,id) DEFERRABLE INITIALLY DEFERRED
);

CREATE TABLE api_key_version (
id INTEGER PRIMARY KEY CHECK (id > 0), api_key_id INTEGER NOT NULL, version_no INTEGER NOT NULL CHECK (version_no > 0), name TEXT NOT NULL, is_enabled BOOLEAN NOT NULL,
    expires_at INTEGER, default_action TEXT NOT NULL CHECK (default_action IN ('ALLOW','DENY')), rate_limit_rpm INTEGER, max_concurrent_requests INTEGER,
    quota_daily_requests INTEGER, quota_daily_tokens INTEGER, quota_monthly_tokens INTEGER, created_at INTEGER NOT NULL,
    UNIQUE (api_key_id,version_no), UNIQUE (api_key_id,id), FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT
);

CREATE TABLE api_key_credential (
id INTEGER PRIMARY KEY CHECK (id > 0), api_key_id INTEGER NOT NULL, api_key_hash TEXT, key_prefix TEXT NOT NULL, key_last4 TEXT NOT NULL,
    secret_ciphertext BLOB, secret_nonce BLOB, secret_format_version INTEGER, secret_key_fingerprint TEXT, created_at INTEGER NOT NULL, revoked_at INTEGER,
    UNIQUE (api_key_id,id), FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT,
    CHECK ((revoked_at IS NULL AND api_key_hash IS NOT NULL) OR (revoked_at IS NOT NULL AND api_key_hash IS NULL AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL))
);

CREATE TABLE api_key_version_acl_rule (
api_key_version_id INTEGER NOT NULL, rule_order INTEGER NOT NULL, is_enabled BOOLEAN NOT NULL, effect TEXT NOT NULL CHECK (effect IN ('ALLOW','DENY')),
    target_kind TEXT NOT NULL CHECK (target_kind IN ('PROVIDER','MODEL','LOGICAL_MODEL')), provider_id INTEGER, model_id INTEGER, logical_model_id INTEGER, note TEXT,
    PRIMARY KEY (api_key_version_id,rule_order), FOREIGN KEY (api_key_version_id) REFERENCES api_key_version(id) ON DELETE CASCADE,
    FOREIGN KEY (provider_id) REFERENCES provider(id), FOREIGN KEY (model_id) REFERENCES model(id), FOREIGN KEY (logical_model_id) REFERENCES logical_model(id),
    CHECK ((target_kind='PROVIDER' AND provider_id IS NOT NULL AND model_id IS NULL AND logical_model_id IS NULL) OR (target_kind='MODEL' AND provider_id IS NULL AND model_id IS NOT NULL AND logical_model_id IS NULL) OR (target_kind='LOGICAL_MODEL' AND provider_id IS NULL AND model_id IS NULL AND logical_model_id IS NOT NULL))
);

CREATE TABLE api_key_quota_rollup (
api_key_id INTEGER NOT NULL, window_kind TEXT NOT NULL CHECK (window_kind IN ('DAY','MONTH')), window_start INTEGER NOT NULL,
    request_count INTEGER NOT NULL CHECK (request_count >= 0), known_token_lower_bound INTEGER NOT NULL CHECK (known_token_lower_bound >= 0), token_usage_gap_count INTEGER NOT NULL CHECK (token_usage_gap_count >= 0),
    PRIMARY KEY (api_key_id,window_kind,window_start), FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT,
    CHECK (token_usage_gap_count <= request_count)
);

CREATE TABLE request_patch_variant (
id INTEGER PRIMARY KEY CHECK (id > 0), model_id INTEGER, current_version_id INTEGER NOT NULL, current_suffix TEXT, revision INTEGER NOT NULL CHECK (revision >= 0),
    deleted_at INTEGER, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, provider_id INTEGER NOT NULL, request_contract TEXT NOT NULL,
    UNIQUE (id,current_version_id), FOREIGN KEY (id,current_version_id) REFERENCES request_patch_variant_version(variant_id,id) DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (provider_id) REFERENCES provider(id), FOREIGN KEY (provider_id,model_id) REFERENCES model(provider_id,id)
);

CREATE TABLE request_patch_variant_version (
id INTEGER PRIMARY KEY CHECK (id > 0), variant_id INTEGER NOT NULL, version_no INTEGER NOT NULL CHECK (version_no > 0), suffix TEXT, is_enabled BOOLEAN NOT NULL,
    expose_in_models BOOLEAN NOT NULL, rules_schema_version INTEGER NOT NULL, rules_payload TEXT NOT NULL, payload_hash BLOB NOT NULL, created_at INTEGER NOT NULL,
    UNIQUE (variant_id,version_no), UNIQUE (variant_id,id), FOREIGN KEY (variant_id) REFERENCES request_patch_variant(id) ON DELETE RESTRICT
);

CREATE UNIQUE INDEX uq_request_patch_variant_scope
ON request_patch_variant(provider_id,request_contract,COALESCE(model_id,0),COALESCE(current_suffix,''))
WHERE deleted_at IS NULL;

CREATE TABLE request_record (
record_id INTEGER PRIMARY KEY CHECK (record_id > 0), request_id TEXT NOT NULL UNIQUE, client_request_id TEXT,
    api_key_id INTEGER NOT NULL, api_key_version_id INTEGER NOT NULL, api_key_credential_id INTEGER NOT NULL,
    logical_model_id INTEGER, logical_model_version_id INTEGER, operation TEXT NOT NULL CHECK (operation IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS')),
    downstream_protocol TEXT NOT NULL CHECK (downstream_protocol IN ('OPENAI','RESPONSES','ANTHROPIC','GEMINI')),
    requested_model_name TEXT NOT NULL, requested_model_namespace TEXT NOT NULL CHECK (requested_model_namespace IN ('PHYSICAL','LOGICAL')),
    requested_model_variant TEXT NOT NULL CHECK (requested_model_variant IN ('BASE','SUFFIX')), status TEXT NOT NULL CHECK (status IN ('SUCCESS','ERROR','CANCELLED')),
    terminal_stage TEXT NOT NULL CHECK (terminal_stage IN ('PRE_DISPATCH','UPSTREAM','DOWNSTREAM_DELIVERY')), visibility TEXT NOT NULL CHECK (visibility IN ('not_visible','headers_committed','body_started','unknown')),
    error_code TEXT, received_at INTEGER NOT NULL, persisted_at INTEGER NOT NULL, total_duration_ms INTEGER NOT NULL,
    upstream_request_sent_after_ms INTEGER, first_response_body_after_ms INTEGER, first_token_after_ms INTEGER, evidence_schema_version INTEGER NOT NULL CHECK (evidence_schema_version=17),
    evidence_content_sha256 BLOB NOT NULL, canonical_request_sha256 BLOB NOT NULL UNIQUE,
    FOREIGN KEY (api_key_id,api_key_version_id) REFERENCES api_key_version(api_key_id,id),
    FOREIGN KEY (api_key_id,api_key_credential_id) REFERENCES api_key_credential(api_key_id,id),
    FOREIGN KEY (logical_model_id,logical_model_version_id) REFERENCES logical_model_version(logical_model_id,id)
);

CREATE TABLE request_record_detail (
request_record_id INTEGER PRIMARY KEY, client_ip TEXT, downstream_route_id TEXT NOT NULL, base_requested_model_name TEXT,
    resolved_patch_suffix TEXT, upstream_outcome TEXT NOT NULL CHECK (upstream_outcome IN ('NOT_DISPATCHED','SUCCEEDED','FAILED','INDETERMINATE')),
    actual_response_mode TEXT NOT NULL CHECK (actual_response_mode IN ('NOT_FORMED','NON_STREAMING','STREAMING')), upstream_http_status INTEGER, downstream_http_status INTEGER,
    error_http_status INTEGER, timeout_phase TEXT, retry_after_seconds INTEGER, error_summary TEXT, error_summary_truncated BOOLEAN, error_summary_original_bytes INTEGER,
    upstream_request_sent_at INTEGER, upstream_response_headers_after_ms INTEGER, upstream_first_body_chunk_after_ms INTEGER, max_upstream_response_idle_ms INTEGER,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE request_channel_api_snapshot (
request_record_id INTEGER PRIMARY KEY, provider_id INTEGER NOT NULL, provider_version_id INTEGER NOT NULL, channel_type TEXT NOT NULL,
    api_id TEXT NOT NULL, request_contract TEXT NOT NULL, rules_version INTEGER NOT NULL CHECK (rules_version=3), selection_reason TEXT NOT NULL,
    provider_credential_id INTEGER NOT NULL, credential_form TEXT NOT NULL, credential_key_prefix TEXT NOT NULL, credential_key_last4 TEXT NOT NULL,
    patch_snapshot_schema_version INTEGER, patch_snapshot_payload TEXT, patch_snapshot_sha256 BLOB, actual_upstream_method TEXT NOT NULL, actual_upstream_url TEXT NOT NULL,
    actual_upstream_url_truncated BOOLEAN NOT NULL, actual_upstream_url_original_bytes INTEGER NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    FOREIGN KEY (provider_id,provider_version_id,channel_type) REFERENCES provider_version(provider_id,id,channel_type),
    FOREIGN KEY (provider_id,provider_credential_id,credential_form) REFERENCES provider_credential(provider_id,id,credential_form)
);

CREATE TABLE request_execution_component (
request_record_id INTEGER NOT NULL, component_ordinal INTEGER NOT NULL CHECK (component_ordinal >= 0), component_role TEXT NOT NULL CHECK (component_role IN ('PRIMARY','HOSTED_IMAGE_TOOL')),
    billing_scene TEXT NOT NULL, provider_id INTEGER NOT NULL, provider_version_id INTEGER NOT NULL, model_id INTEGER NOT NULL, model_version_id INTEGER NOT NULL,
    public_name TEXT NOT NULL, upstream_model_name TEXT NOT NULL, billing_profile_id INTEGER NOT NULL, billing_profile_version_id INTEGER NOT NULL,
    producer_profile TEXT NOT NULL, usage_finality TEXT NOT NULL CHECK (usage_finality IN ('FINAL','NON_FINAL')),
    PRIMARY KEY (request_record_id,component_ordinal), UNIQUE (request_record_id,component_role),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    FOREIGN KEY (model_id,model_version_id) REFERENCES model_version(model_id,id),
    FOREIGN KEY (billing_profile_id,billing_profile_version_id) REFERENCES model_billing_profile_version(profile_id,id)
);

CREATE TABLE request_usage_fact (
request_record_id INTEGER PRIMARY KEY, schema_version INTEGER NOT NULL CHECK (schema_version=2), applicability TEXT NOT NULL CHECK (applicability IN ('APPLICABLE','NOT_APPLICABLE')),
    completeness TEXT NOT NULL CHECK (completeness IN ('COMPLETE','PARTIAL','UNKNOWN')), finality TEXT NOT NULL CHECK (finality IN ('FINAL','NON_FINAL')),
    request_count INTEGER, known_token_lower_bound INTEGER NOT NULL CHECK (known_token_lower_bound >= 0), producer_profile TEXT,
    created_at INTEGER NOT NULL, FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    CHECK ((applicability='NOT_APPLICABLE' AND request_count IS NULL) OR (applicability='APPLICABLE' AND request_count=1))
);

CREATE TABLE request_usage_quantity (
request_record_id INTEGER NOT NULL, component_ordinal INTEGER NOT NULL, quantity_ordinal INTEGER NOT NULL, measure TEXT NOT NULL,
    direction TEXT NOT NULL, modality TEXT NOT NULL, cache_kind TEXT NOT NULL, purpose TEXT NOT NULL, observation_scope TEXT NOT NULL,
    accounting_role TEXT NOT NULL, availability TEXT NOT NULL CHECK (availability IN ('KNOWN','UNKNOWN','NOT_APPLICABLE')), quantity INTEGER, source TEXT,
    unknown_reason TEXT, PRIMARY KEY (request_record_id,component_ordinal,quantity_ordinal),
    FOREIGN KEY (request_record_id,component_ordinal) REFERENCES request_execution_component(request_record_id,component_ordinal) ON DELETE CASCADE,
    CHECK ((availability='KNOWN' AND quantity IS NOT NULL AND quantity >= 0) OR (availability<>'KNOWN' AND quantity IS NULL))
);

CREATE TABLE request_image_result (
request_record_id INTEGER NOT NULL, component_ordinal INTEGER NOT NULL, result_ordinal INTEGER NOT NULL, result_id TEXT NOT NULL,
    result_class TEXT NOT NULL CHECK (result_class IN ('PREVIEW','FINAL','THOUGHT')), source TEXT NOT NULL, phase TEXT NOT NULL,
    occurrence_ordinal INTEGER NOT NULL CHECK (occurrence_ordinal >= 0), projected BOOLEAN NOT NULL, content_sha256 BLOB,
    PRIMARY KEY (request_record_id,component_ordinal,result_ordinal), UNIQUE (request_record_id,component_ordinal,result_id),
    FOREIGN KEY (request_record_id,component_ordinal) REFERENCES request_execution_component(request_record_id,component_ordinal) ON DELETE CASCADE
);

CREATE TABLE request_image_spec (
request_record_id INTEGER NOT NULL, component_ordinal INTEGER NOT NULL, result_ordinal INTEGER NOT NULL,
    width INTEGER, width_source TEXT, height INTEGER, height_source TEXT,
    resolution_namespace TEXT, resolution_value TEXT, resolution_source TEXT,
    quality_namespace TEXT, quality_value TEXT, quality_source TEXT,
    PRIMARY KEY (request_record_id,component_ordinal,result_ordinal),
    FOREIGN KEY (request_record_id,component_ordinal,result_ordinal) REFERENCES request_image_result(request_record_id,component_ordinal,result_ordinal) ON DELETE CASCADE,
    CHECK ((width IS NULL)=(width_source IS NULL) AND (height IS NULL)=(height_source IS NULL))
);

CREATE TABLE request_diagnostic (
request_record_id INTEGER NOT NULL, ordinal INTEGER NOT NULL, code TEXT NOT NULL, component_ordinal INTEGER, detail TEXT,
    PRIMARY KEY (request_record_id,ordinal), FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE request_artifact (
request_record_id INTEGER NOT NULL, artifact_kind TEXT NOT NULL, capture_outcome TEXT NOT NULL, storage_backend TEXT,
    object_state TEXT NOT NULL, object_state_updated_at INTEGER NOT NULL, last_verified_at INTEGER, manifest_schema_version INTEGER NOT NULL CHECK (manifest_schema_version=4),
    manifest_payload TEXT NOT NULL, manifest_sha256 BLOB NOT NULL,
    PRIMARY KEY (request_record_id,artifact_kind), FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE request_transform_segment_projection (
request_record_id INTEGER NOT NULL, segment TEXT NOT NULL, highest_outcome TEXT NOT NULL,
    PRIMARY KEY (request_record_id,segment), FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE request_transform_issue_projection (
request_record_id INTEGER NOT NULL, segment TEXT NOT NULL, issue_ordinal INTEGER NOT NULL, outcome TEXT NOT NULL, action TEXT NOT NULL,
    reason_code TEXT NOT NULL, failure_origin TEXT, occurrence_count INTEGER NOT NULL,
    PRIMARY KEY (request_record_id,segment,issue_ordinal), FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE cost_fact (
request_record_id INTEGER PRIMARY KEY, schema_version INTEGER NOT NULL CHECK (schema_version=4), status TEXT NOT NULL CHECK (status IN ('RATED','PARTIALLY_RATED','UNRATED','NOT_BILLABLE','RATING_FAILED')),
    pricing_at INTEGER, input_fingerprint BLOB NOT NULL, canonical_sha256 BLOB NOT NULL, created_at INTEGER NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE cost_component (
request_record_id INTEGER NOT NULL, component_ordinal INTEGER NOT NULL, status TEXT NOT NULL, billing_mode TEXT NOT NULL CHECK (billing_mode IN ('FREE','METERED')),
    billing_scene TEXT NOT NULL, currency_code TEXT, known_subtotal_picos INTEGER, adjusted_subtotal_picos INTEGER, rate_card_id INTEGER, rate_card_version_id INTEGER,
    price_profile TEXT, pricing_adjustment_id INTEGER, adjustment_factor_ppm INTEGER,
    PRIMARY KEY (request_record_id,component_ordinal), FOREIGN KEY (request_record_id,component_ordinal) REFERENCES request_execution_component(request_record_id,component_ordinal) ON DELETE CASCADE
);

CREATE TABLE cost_line (
request_record_id INTEGER NOT NULL, component_ordinal INTEGER NOT NULL, line_ordinal INTEGER NOT NULL,
    selector_kind TEXT NOT NULL, measure TEXT, direction TEXT, modality TEXT, cache_kind TEXT, purpose TEXT, observation_scope TEXT,
    quantity INTEGER NOT NULL CHECK (quantity >= 0), pricing_quantity INTEGER NOT NULL CHECK (pricing_quantity > 0), unit_amount_picos INTEGER NOT NULL CHECK (unit_amount_picos >= 0),
    amount_picos INTEGER NOT NULL CHECK (amount_picos >= 0), unit_price_source TEXT NOT NULL, image_result_id TEXT,
    PRIMARY KEY (request_record_id,component_ordinal,line_ordinal),
    FOREIGN KEY (request_record_id,component_ordinal) REFERENCES cost_component(request_record_id,component_ordinal) ON DELETE CASCADE
);

CREATE TABLE cost_issue (
request_record_id INTEGER NOT NULL, component_ordinal INTEGER NOT NULL, issue_ordinal INTEGER NOT NULL, code TEXT NOT NULL, detail TEXT,
    PRIMARY KEY (request_record_id,component_ordinal,issue_ordinal),
    FOREIGN KEY (request_record_id,component_ordinal) REFERENCES cost_component(request_record_id,component_ordinal) ON DELETE CASCADE
);

CREATE TABLE credit_account (
id INTEGER PRIMARY KEY CHECK (id > 0), api_key_id INTEGER NOT NULL UNIQUE, currency_code TEXT NOT NULL CHECK (length(currency_code)=3),
    status TEXT NOT NULL CHECK (status IN ('OPEN','CLOSED')), revision INTEGER NOT NULL CHECK (revision >= 0), created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, closed_at INTEGER,
    FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT
);

CREATE TABLE credit_balance_projection (
credit_account_id INTEGER PRIMARY KEY, revision INTEGER NOT NULL CHECK (revision >= 0), available_amount_picos INTEGER NOT NULL,
    consumed_amount_picos INTEGER NOT NULL CHECK (consumed_amount_picos >= 0), unknown_exposure_count INTEGER NOT NULL CHECK (unknown_exposure_count >= 0), updated_at INTEGER NOT NULL,
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT
);

CREATE TABLE credit_settlement (
request_record_id INTEGER PRIMARY KEY, schema_version INTEGER NOT NULL CHECK (schema_version=2), api_key_id INTEGER NOT NULL, credit_account_id INTEGER,
    status TEXT NOT NULL CHECK (status IN ('SETTLED','PARTIALLY_SETTLED','UNSETTLED')), account_currency_code TEXT,
    converted_amount_picos INTEGER, unknown_exposure_added BOOLEAN NOT NULL, failure_reason TEXT, created_at INTEGER NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT
);

CREATE TABLE credit_settlement_component (
request_record_id INTEGER NOT NULL, component_ordinal INTEGER NOT NULL, source_currency_code TEXT, source_amount_picos INTEGER,
    fx_kind TEXT, fx_rate_fact_id INTEGER, fx_numerator INTEGER, fx_denominator INTEGER, account_currency_code TEXT,
    converted_amount_picos INTEGER, issue_code TEXT,
    PRIMARY KEY (request_record_id,component_ordinal), FOREIGN KEY (request_record_id) REFERENCES credit_settlement(request_record_id) ON DELETE CASCADE,
    FOREIGN KEY (request_record_id,component_ordinal) REFERENCES cost_component(request_record_id,component_ordinal) ON DELETE CASCADE
);

CREATE TABLE credit_transaction (
id INTEGER PRIMARY KEY CHECK (id > 0), credit_account_id INTEGER NOT NULL, kind TEXT NOT NULL,
    amount_picos INTEGER NOT NULL, manager_operation_id TEXT, request_record_id INTEGER, replenishment_cycle_id INTEGER, created_at INTEGER NOT NULL,
    UNIQUE (request_record_id,kind), FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE RESTRICT
);

CREATE TABLE credit_adjustment_receipt (
operation_id TEXT PRIMARY KEY, credit_account_id INTEGER NOT NULL, operation TEXT NOT NULL, requested_amount_picos INTEGER NOT NULL,
    applied_delta_picos INTEGER NOT NULL, resulting_available_amount_picos INTEGER NOT NULL, balance_revision INTEGER NOT NULL, reason TEXT NOT NULL, created_at INTEGER NOT NULL,
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT
);

CREATE TABLE credit_replenishment_plan (
id INTEGER PRIMARY KEY CHECK (id > 0), credit_account_id INTEGER NOT NULL, revision INTEGER NOT NULL, enabled BOOLEAN NOT NULL, next_scheduled_at INTEGER, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT
);

CREATE TABLE credit_replenishment_plan_version (
id INTEGER PRIMARY KEY CHECK (id > 0), plan_id INTEGER NOT NULL, version_no INTEGER NOT NULL, schema_version INTEGER NOT NULL, mode TEXT NOT NULL,
    amount_picos INTEGER NOT NULL, cap_amount_picos INTEGER, interval_kind TEXT NOT NULL, timezone TEXT NOT NULL, effective_from INTEGER NOT NULL, created_at INTEGER NOT NULL,
    UNIQUE (plan_id,version_no), FOREIGN KEY (plan_id) REFERENCES credit_replenishment_plan(id) ON DELETE RESTRICT
);

CREATE TABLE credit_replenishment_cycle (
id INTEGER PRIMARY KEY CHECK (id > 0), credit_account_id INTEGER NOT NULL, plan_id INTEGER NOT NULL, plan_version_id INTEGER NOT NULL,
    local_cycle_key TEXT NOT NULL, scheduled_at INTEGER NOT NULL, balance_before_picos INTEGER NOT NULL, granted_amount_picos INTEGER NOT NULL, created_at INTEGER NOT NULL,
    UNIQUE (plan_id,local_cycle_key), FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT,
    FOREIGN KEY (plan_version_id) REFERENCES credit_replenishment_plan_version(id) ON DELETE RESTRICT
);

CREATE TABLE fx_rate_source_state (
id INTEGER PRIMARY KEY, automatic_enabled BOOLEAN NOT NULL, revision INTEGER NOT NULL, last_attempt_at INTEGER, last_success_at INTEGER, last_error_code TEXT, updated_at INTEGER NOT NULL
);
INSERT INTO fx_rate_source_state(id,automatic_enabled,revision,last_attempt_at,last_success_at,last_error_code,updated_at)
VALUES(1,TRUE,0,NULL,NULL,NULL,0);

CREATE TABLE fx_rate_observation (
id INTEGER PRIMARY KEY CHECK (id > 0), kind TEXT NOT NULL, provider TEXT, provider_date TEXT, published_at INTEGER, observed_at INTEGER NOT NULL,
    server_local_date TEXT NOT NULL, idempotency_sha256 BLOB NOT NULL UNIQUE, raw_sha256 BLOB, manual_reason TEXT
);

CREATE TABLE fx_rate_fact (
id INTEGER PRIMARY KEY CHECK (id > 0), observation_id INTEGER NOT NULL, ordinal INTEGER NOT NULL, base_currency TEXT NOT NULL, quote_currency TEXT NOT NULL,
    rate_numerator INTEGER NOT NULL CHECK (rate_numerator > 0), rate_denominator INTEGER NOT NULL CHECK (rate_denominator > 0), derivation TEXT NOT NULL,
    parent_fact_id_a INTEGER, parent_fact_id_b INTEGER, effective_at INTEGER NOT NULL,
    UNIQUE (observation_id,ordinal), FOREIGN KEY (observation_id) REFERENCES fx_rate_observation(id) ON DELETE RESTRICT
);

CREATE TABLE cost_usd_fact (
request_record_id INTEGER PRIMARY KEY, schema_version INTEGER NOT NULL CHECK (schema_version=2), source_coverage TEXT NOT NULL,
    usd_amount_picos INTEGER, input_fingerprint BLOB NOT NULL, canonical_sha256 BLOB NOT NULL, capture_source TEXT NOT NULL, created_at INTEGER NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES cost_fact(request_record_id) ON DELETE CASCADE
);

CREATE TABLE cost_usd_component (
request_record_id INTEGER NOT NULL, component_ordinal INTEGER NOT NULL, source_currency_code TEXT, source_amount_picos INTEGER, fx_rate_fact_id INTEGER,
    fx_numerator INTEGER, fx_denominator INTEGER, usd_amount_picos INTEGER, missing_reason TEXT,
    PRIMARY KEY (request_record_id,component_ordinal), FOREIGN KEY (request_record_id) REFERENCES cost_usd_fact(request_record_id) ON DELETE CASCADE
);

CREATE TABLE cost_usd_backfill_run (
run_id TEXT PRIMARY KEY, status TEXT NOT NULL, scan_upper_created_at INTEGER, scan_upper_request_record_id INTEGER, cursor_created_at INTEGER, cursor_request_record_id INTEGER,
    scanned_count INTEGER NOT NULL, succeeded_count INTEGER NOT NULL, skipped_count INTEGER NOT NULL, failed_count INTEGER NOT NULL,
    started_at INTEGER NOT NULL, finished_at INTEGER, error_code TEXT, updated_at INTEGER NOT NULL
);

CREATE TABLE cost_analysis_projection_state (
id INTEGER PRIMARY KEY, active_epoch INTEGER NOT NULL, mode TEXT NOT NULL, health TEXT NOT NULL, rolling_audit_cursor_request_record_id INTEGER,
    source_watermark_at INTEGER, projected_watermark_at INTEGER, last_success_at INTEGER, last_reconciliation_at INTEGER, last_rebuild_started_at INTEGER, last_rebuild_completed_at INTEGER,
    last_observed_pending INTEGER NOT NULL, last_observed_scanned INTEGER NOT NULL, last_observed_repaired INTEGER NOT NULL, last_observed_failed INTEGER NOT NULL,
    consecutive_failures INTEGER NOT NULL, last_safe_error_code TEXT, updated_at INTEGER NOT NULL
);

CREATE TABLE cost_analysis_request_projection (
request_record_id INTEGER PRIMARY KEY, projection_epoch INTEGER NOT NULL, source_presence_mask INTEGER NOT NULL, source_fingerprint BLOB NOT NULL,
    source_changed_at INTEGER NOT NULL, projected_at INTEGER NOT NULL, cost_event_at INTEGER NOT NULL, api_key_id INTEGER NOT NULL,
    logical_model_id INTEGER, requested_model_namespace TEXT NOT NULL, requested_model_variant TEXT NOT NULL, downstream_protocol TEXT NOT NULL,
    request_operation TEXT NOT NULL, request_status TEXT NOT NULL, upstream_dispatched BOOLEAN NOT NULL,
    usage_applicability TEXT, usage_completeness TEXT, usage_finality TEXT, rating_status TEXT, settlement_status TEXT,
    known_account_amount_picos INTEGER, account_currency_code TEXT, component_count INTEGER NOT NULL, unknown_component_count INTEGER NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE cost_analysis_component_projection (
request_record_id INTEGER NOT NULL, component_ordinal INTEGER NOT NULL, component_role TEXT NOT NULL, provider_id INTEGER NOT NULL, model_id INTEGER NOT NULL,
    billing_scene TEXT NOT NULL, rating_status TEXT NOT NULL, source_currency_code TEXT, source_amount_picos INTEGER, account_amount_picos INTEGER,
    PRIMARY KEY (request_record_id,component_ordinal), FOREIGN KEY (request_record_id) REFERENCES cost_analysis_request_projection(request_record_id) ON DELETE CASCADE
);

CREATE TABLE metric_ingested_request_record (
request_record_id INTEGER PRIMARY KEY, ingested_at INTEGER NOT NULL, FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

CREATE TABLE metric_request_rollup_minute (
bucket_start_ms INTEGER NOT NULL, scope_type TEXT NOT NULL, scope_id TEXT NOT NULL, scope_label TEXT NOT NULL, label_received_at INTEGER NOT NULL,
    label_request_record_id INTEGER NOT NULL, request_count INTEGER NOT NULL, success_count INTEGER NOT NULL, error_count INTEGER NOT NULL, cancelled_count INTEGER NOT NULL,
    time_to_first_response_body_sum_ms INTEGER NOT NULL, time_to_first_response_body_count INTEGER NOT NULL, ttft_sum_ms INTEGER NOT NULL, ttft_count INTEGER NOT NULL,
    total_latency_sum_ms INTEGER NOT NULL, total_latency_count INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
    PRIMARY KEY (bucket_start_ms,scope_type,scope_id)
);

CREATE TABLE metric_http_status_rollup_minute (
bucket_start_ms INTEGER NOT NULL, scope_type TEXT NOT NULL, scope_id TEXT NOT NULL, http_status INTEGER NOT NULL, count INTEGER NOT NULL,
    PRIMARY KEY (bucket_start_ms,scope_type,scope_id,http_status)
);

CREATE TABLE metric_usage_rollup_minute (
bucket_start_ms INTEGER NOT NULL, scope_type TEXT NOT NULL, scope_id TEXT NOT NULL, measure TEXT NOT NULL, direction TEXT NOT NULL,
    modality TEXT NOT NULL, cache_kind TEXT NOT NULL, purpose TEXT NOT NULL, accounting_scope TEXT NOT NULL,
    known_quantity_sum INTEGER NOT NULL, known_count INTEGER NOT NULL, unknown_count INTEGER NOT NULL, partial_fact_count INTEGER NOT NULL, non_final_fact_count INTEGER NOT NULL,
    PRIMARY KEY (bucket_start_ms,scope_type,scope_id,measure,direction,modality,cache_kind,purpose,accounting_scope)
);

CREATE TABLE manager_credential (
singleton_id INTEGER PRIMARY KEY CHECK (singleton_id=1), password_verifier TEXT NOT NULL, credential_epoch TEXT NOT NULL CHECK (length(credential_epoch)=36),
    totp_secret_ciphertext BLOB, totp_secret_nonce BLOB, totp_secret_format_version INTEGER, totp_secret_key_fingerprint TEXT,
    totp_last_accepted_step INTEGER, totp_enabled_at INTEGER, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
);

CREATE TABLE manager_auth_instance (
id INTEGER PRIMARY KEY CHECK (id > 0), current_refresh_jti TEXT NOT NULL UNIQUE, refresh_generation INTEGER NOT NULL, session_version INTEGER NOT NULL, signing_key_id TEXT NOT NULL,
    credential_epoch TEXT NOT NULL CHECK (length(credential_epoch)=36), created_at INTEGER NOT NULL, last_rotated_at INTEGER NOT NULL, idle_expires_at INTEGER NOT NULL, absolute_expires_at INTEGER NOT NULL,
    revoked_at INTEGER, revoked_reason TEXT
);

CREATE TABLE manager_totp_recovery_code (
code_id TEXT PRIMARY KEY, code_verifier TEXT NOT NULL, created_at INTEGER NOT NULL
);

-- Version graphs are append-only. Root pointers and the explicit Rate Card
-- cancellation columns are the only mutable lifecycle state.
CREATE TRIGGER trg_provider_credential_lifecycle
BEFORE UPDATE ON provider_credential
WHEN NOT (
    NEW.id = OLD.id AND NEW.provider_id = OLD.provider_id AND NEW.credential_form = OLD.credential_form
    AND NEW.key_prefix = OLD.key_prefix AND NEW.key_last4 = OLD.key_last4
    AND NEW.created_at = OLD.created_at AND NEW.updated_at >= OLD.updated_at
    AND (
        (OLD.deleted_at IS NULL AND NEW.deleted_at IS NULL AND (
            NEW.secret_hmac = OLD.secret_hmac OR (
                NEW.description IS OLD.description AND NEW.is_enabled = OLD.is_enabled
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
)
BEGIN SELECT RAISE(ABORT, 'Provider Credential identity or Secret cannot be replaced'); END;
CREATE TRIGGER trg_provider_credential_no_delete BEFORE DELETE ON provider_credential
BEGIN SELECT RAISE(ABORT, 'Provider Credential cannot be deleted'); END;

CREATE TRIGGER trg_immutable_provider_version_update BEFORE UPDATE ON provider_version BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;
CREATE TRIGGER trg_immutable_provider_version_delete BEFORE DELETE ON provider_version BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;
CREATE TRIGGER trg_immutable_model_version_update BEFORE UPDATE ON model_version BEGIN SELECT RAISE(ABORT, 'model_version is immutable'); END;
CREATE TRIGGER trg_immutable_model_version_delete BEFORE DELETE ON model_version BEGIN SELECT RAISE(ABORT, 'model_version is immutable'); END;
CREATE TRIGGER trg_immutable_model_capability_update BEFORE UPDATE ON model_version_capability BEGIN SELECT RAISE(ABORT, 'model_version_capability is immutable'); END;
CREATE TRIGGER trg_immutable_model_capability_delete BEFORE DELETE ON model_version_capability BEGIN SELECT RAISE(ABORT, 'model_version_capability is immutable'); END;
CREATE TRIGGER trg_immutable_logical_version_update BEFORE UPDATE ON logical_model_version BEGIN SELECT RAISE(ABORT, 'logical_model_version is immutable'); END;
CREATE TRIGGER trg_immutable_logical_version_delete BEFORE DELETE ON logical_model_version BEGIN SELECT RAISE(ABORT, 'logical_model_version is immutable'); END;
CREATE TRIGGER trg_immutable_logical_capability_update BEFORE UPDATE ON logical_model_version_capability BEGIN SELECT RAISE(ABORT, 'logical_model_version_capability is immutable'); END;
CREATE TRIGGER trg_immutable_logical_capability_delete BEFORE DELETE ON logical_model_version_capability BEGIN SELECT RAISE(ABORT, 'logical_model_version_capability is immutable'); END;
CREATE TRIGGER trg_immutable_billing_version_update BEFORE UPDATE ON model_billing_profile_version BEGIN SELECT RAISE(ABORT, 'model_billing_profile_version is immutable'); END;
CREATE TRIGGER trg_immutable_billing_version_delete BEFORE DELETE ON model_billing_profile_version BEGIN SELECT RAISE(ABORT, 'model_billing_profile_version is immutable'); END;
CREATE TRIGGER trg_immutable_rate_profile_update BEFORE UPDATE ON rate_price_profile BEGIN SELECT RAISE(ABORT, 'rate_price_profile is immutable'); END;
CREATE TRIGGER trg_immutable_rate_profile_delete BEFORE DELETE ON rate_price_profile BEGIN SELECT RAISE(ABORT, 'rate_price_profile is immutable'); END;
CREATE TRIGGER trg_immutable_rate_window_update BEFORE UPDATE ON rate_schedule_window BEGIN SELECT RAISE(ABORT, 'rate_schedule_window is immutable'); END;
CREATE TRIGGER trg_immutable_rate_window_delete BEFORE DELETE ON rate_schedule_window BEGIN SELECT RAISE(ABORT, 'rate_schedule_window is immutable'); END;
CREATE TRIGGER trg_immutable_rate_band_update BEFORE UPDATE ON rate_price_band BEGIN SELECT RAISE(ABORT, 'rate_price_band is immutable'); END;
CREATE TRIGGER trg_immutable_rate_band_delete BEFORE DELETE ON rate_price_band BEGIN SELECT RAISE(ABORT, 'rate_price_band is immutable'); END;
CREATE TRIGGER trg_immutable_rate_item_update BEFORE UPDATE ON rate_price_item BEGIN SELECT RAISE(ABORT, 'rate_price_item is immutable'); END;
CREATE TRIGGER trg_immutable_rate_item_delete BEFORE DELETE ON rate_price_item BEGIN SELECT RAISE(ABORT, 'rate_price_item is immutable'); END;
CREATE TRIGGER trg_immutable_rate_spec_update BEFORE UPDATE ON rate_image_spec_price BEGIN SELECT RAISE(ABORT, 'rate_image_spec_price is immutable'); END;
CREATE TRIGGER trg_immutable_rate_spec_delete BEFORE DELETE ON rate_image_spec_price BEGIN SELECT RAISE(ABORT, 'rate_image_spec_price is immutable'); END;
CREATE TRIGGER trg_immutable_cost_usd_fact_update BEFORE UPDATE ON cost_usd_fact BEGIN SELECT RAISE(ABORT, 'cost_usd_fact is immutable'); END;
CREATE TRIGGER trg_immutable_cost_usd_fact_delete BEFORE DELETE ON cost_usd_fact BEGIN SELECT RAISE(ABORT, 'cost_usd_fact is immutable'); END;
CREATE TRIGGER trg_immutable_cost_usd_component_update BEFORE UPDATE ON cost_usd_component BEGIN SELECT RAISE(ABORT, 'cost_usd_component is immutable'); END;
CREATE TRIGGER trg_immutable_cost_usd_component_delete BEFORE DELETE ON cost_usd_component BEGIN SELECT RAISE(ABORT, 'cost_usd_component is immutable'); END;

CREATE TRIGGER trg_logical_capability_policy BEFORE INSERT ON logical_model_version_capability
WHEN NOT EXISTS (SELECT 1 FROM logical_model_version v WHERE v.id=NEW.logical_model_version_id AND v.capability_policy='ALLOW_ONLY')
BEGIN SELECT RAISE(ABORT, 'FOLLOW_TARGET cannot persist declared capabilities'); END;

CREATE TRIGGER trg_billing_binding_scene BEFORE INSERT ON model_billing_profile_version
WHEN NEW.rate_card_id IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM model_billing_profile p
    JOIN rate_card c ON c.id=NEW.rate_card_id AND c.billing_scene=p.billing_scene
    JOIN rate_card_version v ON v.id=NEW.rate_card_version_id AND v.rate_card_id=c.id
    WHERE p.id=NEW.profile_id AND p.model_id=NEW.model_id
)
BEGIN SELECT RAISE(ABORT, 'billing profile binding owner or scene mismatch'); END;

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

DROP TABLE r102_keep_fx_rate_fact;
DROP TABLE r102_keep_fx_rate_observation;
DROP TABLE r102_keep_fx_rate_source_state;
DROP TABLE r102_keep_manager_totp_recovery_code;
DROP TABLE r102_keep_manager_auth_instance;
DROP TABLE r102_keep_manager_credential;
DROP TABLE r102_keep_credit_transaction;
DROP TABLE r102_keep_credit_replenishment_cycle;
DROP TABLE r102_keep_credit_replenishment_plan_version;
DROP TABLE r102_keep_credit_replenishment_plan;
DROP TABLE r102_keep_credit_adjustment_receipt;
DROP TABLE r102_keep_credit_balance_projection;
DROP TABLE r102_keep_credit_account;
DROP TABLE r102_keep_api_key_quota_rollup;
DROP TABLE r102_keep_api_key_version_acl_rule;
DROP TABLE r102_keep_api_key_credential;
DROP TABLE r102_keep_api_key_version;
DROP TABLE r102_keep_api_key;
DROP TABLE r102_keep_request_patch_variant_version;
DROP TABLE r102_keep_request_patch_variant;
DROP TABLE r102_keep_pricing_adjustment;
DROP TABLE r102_keep_logical_model_version;
DROP TABLE r102_keep_logical_model;
DROP TABLE r102_keep_model_version;
DROP TABLE r102_keep_model;
DROP TABLE r102_keep_provider_credential;
DROP TABLE r102_keep_provider_version;
DROP TABLE r102_keep_provider;
