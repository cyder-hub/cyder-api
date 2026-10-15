-- Transactional step 28; bootstrap validates and prepares the phase1 TEMP projections first.

-- No business initializer outside the registered chain.

CREATE TABLE "api_key_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    user_id INTEGER NOT NULL CHECK (user_id > 0),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    description TEXT,
    is_enabled BOOLEAN NOT NULL CHECK (is_enabled IN (0,1)),
    expires_at INTEGER CHECK (expires_at IS NULL OR expires_at >= 0),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    revoked_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (id,user_id),
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT
);

DROP TABLE "api_key";

ALTER TABLE "api_key_phase1_next" RENAME TO "api_key";

INSERT INTO "api_key"("id","user_id","name","description","is_enabled","expires_at","revision","revoked_at","created_at","updated_at") SELECT "id","user_id","name","description","is_enabled","expires_at","revision","revoked_at","created_at","updated_at" FROM phase1_keep_api_key;

CREATE TABLE "api_key_credential_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    api_key_id INTEGER NOT NULL,
    api_key_hash TEXT,
    key_mask TEXT NOT NULL CHECK (length(key_mask) BETWEEN 1 AND 128),
    secret_ciphertext BLOB,
    secret_nonce BLOB,
    secret_format_version INTEGER,
    secret_key_fingerprint TEXT,
    created_at INTEGER NOT NULL,
    revoked_at INTEGER,
    UNIQUE (api_key_id,id),
    FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT,
    CHECK ((revoked_at IS NULL AND api_key_hash IS NOT NULL) OR (revoked_at IS NOT NULL AND api_key_hash IS NULL AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL))
);

DROP TABLE "api_key_credential";

ALTER TABLE "api_key_credential_phase1_next" RENAME TO "api_key_credential";

INSERT INTO "api_key_credential"("id","api_key_id","api_key_hash","key_mask","secret_ciphertext","secret_nonce","secret_format_version","secret_key_fingerprint","created_at","revoked_at") SELECT "id","api_key_id","api_key_hash","key_mask","secret_ciphertext","secret_nonce","secret_format_version","secret_key_fingerprint","created_at","revoked_at" FROM phase1_keep_api_key_credential;

CREATE TABLE "cost_component_schedule_ref_phase1_next" (
    request_record_id INTEGER NOT NULL,
    component_ordinal INTEGER NOT NULL,
    rate_card_id INTEGER NOT NULL,
    rate_card_version_id INTEGER NOT NULL,
    schedule_id INTEGER NOT NULL,
    schedule_version_id INTEGER NOT NULL,
    schedule_sha256 BLOB NOT NULL CHECK (length(schedule_sha256)=32),
    matched BOOLEAN NOT NULL CHECK (matched IN (0,1)),
    PRIMARY KEY (request_record_id,component_ordinal),
    FOREIGN KEY (request_record_id,component_ordinal,rate_card_id,rate_card_version_id)
        REFERENCES cost_component(request_record_id,component_ordinal,rate_card_id,rate_card_version_id) ON DELETE RESTRICT,
    FOREIGN KEY (rate_card_version_id,schedule_id) REFERENCES rate_card_version(id,schedule_id) ON DELETE RESTRICT,
    FOREIGN KEY (schedule_id,schedule_version_id,schedule_sha256)
        REFERENCES pricing_schedule_version(schedule_id,id,canonical_sha256) ON DELETE RESTRICT
);

DROP TABLE "cost_component_schedule_ref";

ALTER TABLE "cost_component_schedule_ref_phase1_next" RENAME TO "cost_component_schedule_ref";

CREATE TABLE "cost_component_phase1_next" (
    request_record_id INTEGER NOT NULL,
    component_ordinal INTEGER NOT NULL,
    status TEXT NOT NULL,
    billing_mode TEXT NOT NULL CHECK (billing_mode IN ('VALUATION_ONLY','WALLET_ONLY','COST_ONLY','WALLET_AND_COST')),
    billing_scene TEXT NOT NULL,
    currency_code TEXT,
    known_subtotal_picos INTEGER,
    adjusted_subtotal_picos INTEGER,
    rate_card_id INTEGER,
    rate_card_version_id INTEGER,
    price_profile TEXT,
    pricing_adjustment_id INTEGER,
    adjustment_factor_ppm INTEGER,
    PRIMARY KEY (request_record_id,component_ordinal),
    FOREIGN KEY (request_record_id,component_ordinal) REFERENCES request_execution_component(request_record_id,component_ordinal) ON DELETE CASCADE
);

DROP TABLE "cost_component";

ALTER TABLE "cost_component_phase1_next" RENAME TO "cost_component";

CREATE TABLE "cost_fact_phase1_next" (
    request_record_id INTEGER PRIMARY KEY,
    schema_version INTEGER NOT NULL CHECK (schema_version = 7),
    status TEXT NOT NULL CHECK (status IN ('RATED','PARTIALLY_RATED','UNRATED','NOT_BILLABLE','RATING_FAILED')),
    pricing_at INTEGER,
    input_fingerprint BLOB NOT NULL,
    canonical_sha256 BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);

DROP TABLE "cost_fact";

ALTER TABLE "cost_fact_phase1_next" RENAME TO "cost_fact";

CREATE TABLE "logical_model_version_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    logical_model_id INTEGER NOT NULL CHECK (logical_model_id > 0),
    public_name TEXT NOT NULL,
    target_model_id INTEGER NOT NULL CHECK (target_model_id > 0),
    is_enabled BOOLEAN NOT NULL,
    capability_policy TEXT NOT NULL CHECK (capability_policy IN ('FOLLOW_TARGET','ALLOW_ONLY')),
    created_at INTEGER NOT NULL,
    UNIQUE (logical_model_id,id),
    FOREIGN KEY (logical_model_id) REFERENCES logical_model(id) ON DELETE RESTRICT,
    FOREIGN KEY (target_model_id) REFERENCES model(id) ON DELETE RESTRICT
);

DROP TABLE "logical_model_version";

ALTER TABLE "logical_model_version_phase1_next" RENAME TO "logical_model_version";

INSERT INTO "logical_model_version"("id","logical_model_id","public_name","target_model_id","is_enabled","capability_policy","created_at") SELECT "id","logical_model_id","public_name","target_model_id","is_enabled","capability_policy","created_at" FROM phase1_keep_logical_model_version;

-- Insert capability content before its immutable version row; commit validates ownership.
DROP TABLE "model_version_capability";
CREATE TABLE "model_version_capability" (
    model_version_id INTEGER NOT NULL,
    capability TEXT NOT NULL CHECK (capability IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','CONVERSATION_IMAGE_OUTPUT','HOSTED_IMAGE_TOOL')),
    PRIMARY KEY (model_version_id,capability),
    FOREIGN KEY (model_version_id) REFERENCES model_version(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED
);
INSERT INTO "model_version_capability"(model_version_id,capability) SELECT model_version_id,capability FROM phase1_keep_model_version_capability;

-- Insert capability content before its immutable version row; commit validates ownership.
DROP TABLE "logical_model_version_capability";
CREATE TABLE "logical_model_version_capability" (
    logical_model_version_id INTEGER NOT NULL,
    capability TEXT NOT NULL CHECK (capability IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','CONVERSATION_IMAGE_OUTPUT','HOSTED_IMAGE_TOOL')),
    PRIMARY KEY (logical_model_version_id,capability),
    FOREIGN KEY (logical_model_version_id) REFERENCES logical_model_version(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED
);
INSERT INTO "logical_model_version_capability"(logical_model_version_id,capability) SELECT logical_model_version_id,capability FROM phase1_keep_logical_model_version_capability;

CREATE TABLE "model_billing_profile_version_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    profile_id INTEGER NOT NULL,
    model_id INTEGER NOT NULL,
    accounting_mode TEXT NOT NULL CHECK (accounting_mode IN ('VALUATION_ONLY','WALLET_ONLY','COST_ONLY','WALLET_AND_COST')),
    rate_card_id INTEGER,
    created_at INTEGER NOT NULL,
    UNIQUE (profile_id,id),
    FOREIGN KEY (model_id,profile_id) REFERENCES model_billing_profile(model_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT,
    CHECK (accounting_mode NOT IN ('WALLET_ONLY','WALLET_AND_COST') OR rate_card_id IS NOT NULL)
);

DROP TABLE "model_billing_profile_version";

ALTER TABLE "model_billing_profile_version_phase1_next" RENAME TO "model_billing_profile_version";

INSERT INTO "model_billing_profile_version"("id","profile_id","model_id","accounting_mode","rate_card_id","created_at") SELECT "id","profile_id","model_id","accounting_mode","rate_card_id","created_at" FROM phase1_keep_model_billing_profile_version;

CREATE TABLE "model_version_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    model_id INTEGER NOT NULL CHECK (model_id > 0),
    provider_id INTEGER NOT NULL CHECK (provider_id > 0),
    public_name TEXT NOT NULL CHECK (length(public_name) BETWEEN 1 AND 255),
    upstream_model_name TEXT NOT NULL CHECK (length(upstream_model_name) BETWEEN 1 AND 1024),
    is_enabled BOOLEAN NOT NULL,
    direct_access_enabled BOOLEAN NOT NULL,
    default_image_tool_model_id INTEGER,
    created_at INTEGER NOT NULL,
    UNIQUE (model_id,id),
    UNIQUE (id,provider_id),
    FOREIGN KEY (provider_id,model_id) REFERENCES model(provider_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (provider_id,default_image_tool_model_id) REFERENCES model(provider_id,id) ON DELETE RESTRICT
);

DROP TABLE "model_version";

ALTER TABLE "model_version_phase1_next" RENAME TO "model_version";

INSERT INTO "model_version"("id","model_id","provider_id","public_name","upstream_model_name","is_enabled","direct_access_enabled","default_image_tool_model_id","created_at") SELECT "id","model_id","provider_id","public_name","upstream_model_name","is_enabled","direct_access_enabled","default_image_tool_model_id","created_at" FROM phase1_keep_model_version;

CREATE TABLE "pricing_adjustment_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    model_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    factor_ppm INTEGER NOT NULL CHECK (factor_ppm BETWEEN 0 AND 10000000),
    starts_at INTEGER NOT NULL,
    ends_at INTEGER NOT NULL,
    stopped_at INTEGER,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT,
    CHECK (created_at <= starts_at AND starts_at < ends_at),
    CHECK (stopped_at IS NULL OR (starts_at <= stopped_at AND stopped_at < ends_at))
);

DROP TABLE "pricing_adjustment";

ALTER TABLE "pricing_adjustment_phase1_next" RENAME TO "pricing_adjustment";

CREATE TABLE "pricing_schedule_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    name TEXT NOT NULL,
    description TEXT,
    revision INTEGER NOT NULL CHECK (revision >= 0),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    archived_at INTEGER,
    CHECK (length(name) BETWEEN 1 AND 120),
    CHECK (updated_at >= created_at),
    CHECK (archived_at IS NULL OR archived_at BETWEEN created_at AND updated_at),
    UNIQUE (name)
);

DROP TABLE "pricing_schedule";

ALTER TABLE "pricing_schedule_phase1_next" RENAME TO "pricing_schedule";

INSERT INTO "pricing_schedule"("id","name","description","revision","created_at","updated_at","archived_at") SELECT "id","name","description","revision","created_at","updated_at","archived_at" FROM phase1_keep_pricing_schedule;

CREATE TABLE "pricing_schedule_version_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    schedule_id INTEGER NOT NULL,
    effective_from INTEGER NOT NULL CHECK (effective_from >= 0),
    schema_version INTEGER NOT NULL CHECK (schema_version = 1),
    schedule_payload TEXT NOT NULL CHECK (length(CAST(schedule_payload AS BLOB)) <= 1048576 AND json_valid(schedule_payload) AND json_type(schedule_payload)='object'),
    canonical_sha256 BLOB NOT NULL CHECK (length(canonical_sha256)=32),
    cancelled_at INTEGER,
    cancellation_reason TEXT,
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    UNIQUE (schedule_id,id),
    UNIQUE (schedule_id,id,canonical_sha256),
    FOREIGN KEY (schedule_id) REFERENCES pricing_schedule(id) ON DELETE RESTRICT,
    CHECK (created_at <= effective_from),
    CHECK ((cancelled_at IS NULL AND cancellation_reason IS NULL) OR
           (cancelled_at IS NOT NULL AND cancellation_reason IS NOT NULL AND
            cancelled_at >= created_at AND cancelled_at < effective_from AND length(cancellation_reason) BETWEEN 1 AND 500))
);

DROP TABLE "pricing_schedule_version";

ALTER TABLE "pricing_schedule_version_phase1_next" RENAME TO "pricing_schedule_version";

INSERT INTO "pricing_schedule_version"("id","schedule_id","effective_from","schema_version","schedule_payload","canonical_sha256","cancelled_at","cancellation_reason","created_at") SELECT "id","schedule_id","effective_from","schema_version","schedule_payload","canonical_sha256","cancelled_at","cancellation_reason","created_at" FROM phase1_keep_pricing_schedule_version;

CREATE TABLE "provider_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    current_version_id INTEGER NOT NULL CHECK (current_version_id > 0),
    provider_key TEXT NOT NULL CHECK (length(provider_key) BETWEEN 1 AND 120),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    deleted_at INTEGER,
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
    UNIQUE (id, current_version_id),
    FOREIGN KEY (id, current_version_id) REFERENCES provider_version(provider_id, id) DEFERRABLE INITIALLY DEFERRED
);

DROP TABLE "provider";

ALTER TABLE "provider_phase1_next" RENAME TO "provider";

INSERT INTO "provider"("id","current_version_id","provider_key","name","revision","deleted_at","created_at","updated_at") SELECT "id","current_version_id","provider_key","name","revision","deleted_at","created_at","updated_at" FROM phase1_keep_provider;

CREATE TABLE "provider_credential_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    provider_id INTEGER NOT NULL CHECK (provider_id > 0),
    description TEXT,
    key_mask TEXT NOT NULL CHECK (length(key_mask) BETWEEN 1 AND 128),
    secret_ciphertext BLOB,
    secret_nonce BLOB,
    secret_format_version INTEGER,
    secret_key_fingerprint TEXT,
    secret_hmac TEXT,
    is_enabled BOOLEAN NOT NULL,
    deleted_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    credential_form TEXT NOT NULL CHECK (credential_form IN ('API_KEY','VERTEX_SERVICE_ACCOUNT')),
    revision INTEGER NOT NULL CHECK (revision >= 1),
    UNIQUE (provider_id,id),
    UNIQUE (provider_id,id,credential_form),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT,
    CHECK ((deleted_at IS NULL AND secret_ciphertext IS NOT NULL AND secret_nonce IS NOT NULL AND secret_format_version > 0 AND secret_key_fingerprint IS NOT NULL AND secret_hmac IS NOT NULL) OR (deleted_at IS NOT NULL AND is_enabled = 0 AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL AND secret_hmac IS NULL))
);

DROP TABLE "provider_credential";

ALTER TABLE "provider_credential_phase1_next" RENAME TO "provider_credential";

INSERT INTO "provider_credential"("id","provider_id","description","key_mask","secret_ciphertext","secret_nonce","secret_format_version","secret_key_fingerprint","secret_hmac","is_enabled","deleted_at","created_at","updated_at","credential_form","revision") SELECT "id","provider_id","description","key_mask","secret_ciphertext","secret_nonce","secret_format_version","secret_key_fingerprint","secret_hmac","is_enabled","deleted_at","created_at","updated_at","credential_form","revision" FROM phase1_keep_provider_credential;

CREATE TABLE "provider_version_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    provider_id INTEGER NOT NULL CHECK (provider_id > 0),
    is_enabled BOOLEAN NOT NULL,
    credential_selection_mode TEXT NOT NULL CHECK (credential_selection_mode IN ('QUEUE','RANDOM')),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    channel_type TEXT NOT NULL CHECK (channel_type IN ('OPENAI','ANTHROPIC','GEMINI','VERTEX_AI','OPENAI_COMPATIBLE','RESPONSES_COMPATIBLE','ANTHROPIC_COMPATIBLE','GEMINI_COMPATIBLE','DEEPSEEK','CLINEPASS','CLIPROXYAPI','SILICONFLOW','OPENROUTER','OPENCODE_ZEN','XAI','NEW_API')),
    config_structure_version INTEGER NOT NULL CHECK (config_structure_version IN (1,2)),
    config_json TEXT NOT NULL CHECK (length(config_json) <= 8192),
    CHECK (channel_type NOT IN ('XAI','NEW_API') OR config_structure_version = 2),
    UNIQUE (provider_id, id),
    UNIQUE (provider_id, id, channel_type),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT
);

DROP TABLE "provider_version";

ALTER TABLE "provider_version_phase1_next" RENAME TO "provider_version";

INSERT INTO "provider_version"("id","provider_id","is_enabled","credential_selection_mode","created_at","channel_type","config_structure_version","config_json") SELECT "id","provider_id","is_enabled","credential_selection_mode","created_at","channel_type","config_structure_version","config_json" FROM phase1_keep_provider_version;

CREATE TABLE "rate_card_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    name_key TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    description TEXT,
    billing_scene TEXT NOT NULL CHECK (billing_scene IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','HOSTED_IMAGE_TOOL')),
    currency_code TEXT NOT NULL CHECK (length(currency_code)=3),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    archived_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

DROP TABLE "rate_card";

ALTER TABLE "rate_card_phase1_next" RENAME TO "rate_card";

INSERT INTO "rate_card"("id","name_key","name","description","billing_scene","currency_code","revision","archived_at","created_at","updated_at") SELECT "id","name_key","name","description","billing_scene","currency_code","revision","archived_at","created_at","updated_at" FROM phase1_keep_rate_card;

CREATE TABLE "rate_card_version_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    rate_card_id INTEGER NOT NULL,
    effective_from INTEGER NOT NULL CHECK (effective_from >= 0),
    pricing_schema_version INTEGER NOT NULL CHECK (pricing_schema_version = 4),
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
);

DROP TABLE "rate_card_version";

ALTER TABLE "rate_card_version_phase1_next" RENAME TO "rate_card_version";

INSERT INTO "rate_card_version"("id","rate_card_id","effective_from","pricing_schema_version","pricing_payload","schedule_id","canonical_sha256","cancelled_at","cancellation_reason","created_at") SELECT "id","rate_card_id","effective_from","pricing_schema_version","pricing_payload","schedule_id","canonical_sha256","cancelled_at","cancellation_reason","created_at" FROM phase1_keep_rate_card_version;

CREATE TABLE "request_channel_api_snapshot_phase1_next" (
    request_record_id INTEGER PRIMARY KEY,
    provider_id INTEGER NOT NULL,
    provider_version_id INTEGER NOT NULL,
    channel_type TEXT NOT NULL,
    api_id TEXT NOT NULL,
    request_contract TEXT NOT NULL CHECK (rules_version <> 6 OR request_contract IN ('CHAT_COMPLETIONS','RESPONSES','IMAGES_GENERATIONS','IMAGES_EDITS','ANTHROPIC_MESSAGES','GEMINI_GENERATE_CONTENT','GEMINI_COUNT_TOKENS','OPENAI_EMBEDDINGS','COMPATIBLE_RERANK','SILICONFLOW_IMAGES','OPENROUTER_IMAGES','XAI_IMAGES_GENERATIONS','XAI_IMAGES_EDITS')),
    rules_version INTEGER NOT NULL CHECK (rules_version IN (3,4,5,6)),
    selection_reason TEXT NOT NULL,
    provider_credential_id INTEGER NOT NULL,
    credential_form TEXT NOT NULL,
    patch_snapshot_schema_version INTEGER,
    patch_snapshot_payload TEXT,
    patch_snapshot_sha256 BLOB,
    actual_upstream_method TEXT NOT NULL,
    actual_upstream_url TEXT NOT NULL,
    actual_upstream_url_truncated BOOLEAN NOT NULL,
    actual_upstream_url_original_bytes INTEGER NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    FOREIGN KEY (provider_id,provider_version_id,channel_type) REFERENCES provider_version(provider_id,id,channel_type),
    FOREIGN KEY (provider_id,provider_credential_id,credential_form) REFERENCES provider_credential(provider_id,id,credential_form)
);

DROP TABLE "request_channel_api_snapshot";

ALTER TABLE "request_channel_api_snapshot_phase1_next" RENAME TO "request_channel_api_snapshot";

CREATE TABLE "request_patch_variant_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    provider_id INTEGER NOT NULL,
    request_contract TEXT NOT NULL,
    model_id INTEGER,
    current_version_id INTEGER NOT NULL,
    current_suffix TEXT,
    revision INTEGER NOT NULL CHECK (revision >= 0),
    deleted_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (id,current_version_id),
    FOREIGN KEY (id,current_version_id) REFERENCES request_patch_variant_version(variant_id,id) DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (provider_id) REFERENCES provider(id),
    FOREIGN KEY (provider_id,model_id) REFERENCES model(provider_id,id)
);

DROP TABLE "request_patch_variant";

ALTER TABLE "request_patch_variant_phase1_next" RENAME TO "request_patch_variant";

INSERT INTO "request_patch_variant"("id","provider_id","request_contract","model_id","current_version_id","current_suffix","revision","deleted_at","created_at","updated_at") SELECT "id","provider_id","request_contract","model_id","current_version_id","current_suffix","revision","deleted_at","created_at","updated_at" FROM phase1_keep_request_patch_variant;

CREATE TABLE "request_patch_variant_version_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    variant_id INTEGER NOT NULL,
    suffix TEXT,
    is_enabled BOOLEAN NOT NULL,
    expose_in_models BOOLEAN NOT NULL,
    rules_schema_version INTEGER NOT NULL,
    rules_payload TEXT NOT NULL,
    payload_hash BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (variant_id,id),
    FOREIGN KEY (variant_id) REFERENCES request_patch_variant(id) ON DELETE RESTRICT
);

DROP TABLE "request_patch_variant_version";

ALTER TABLE "request_patch_variant_version_phase1_next" RENAME TO "request_patch_variant_version";

INSERT INTO "request_patch_variant_version"("id","variant_id","suffix","is_enabled","expose_in_models","rules_schema_version","rules_payload","payload_hash","created_at") SELECT "id","variant_id","suffix","is_enabled","expose_in_models","rules_schema_version","rules_payload","payload_hash","created_at" FROM phase1_keep_request_patch_variant_version;

CREATE TABLE "request_record_phase1_next" (
    record_id INTEGER PRIMARY KEY CHECK (record_id > 0),
    request_id TEXT NOT NULL UNIQUE,
    client_request_id TEXT,
    user_id INTEGER NOT NULL CHECK (user_id > 0),
    username_snapshot TEXT,
    api_key_id INTEGER NOT NULL,
    api_key_credential_id INTEGER NOT NULL,
    logical_model_id INTEGER,
    logical_model_version_id INTEGER,
    operation TEXT NOT NULL CHECK (operation IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS')),
    downstream_protocol TEXT NOT NULL CHECK (downstream_protocol IN ('OPENAI','RESPONSES','ANTHROPIC','GEMINI')),
    requested_model_name TEXT NOT NULL,
    requested_model_namespace TEXT NOT NULL CHECK (requested_model_namespace IN ('PHYSICAL','LOGICAL')),
    requested_model_variant TEXT NOT NULL CHECK (requested_model_variant IN ('BASE','SUFFIX')),
    status TEXT NOT NULL CHECK (status IN ('SUCCESS','ERROR','CANCELLED')),
    terminal_stage TEXT NOT NULL CHECK (terminal_stage IN ('PRE_DISPATCH','UPSTREAM','DOWNSTREAM_DELIVERY')),
    visibility TEXT NOT NULL CHECK (visibility IN ('not_visible','headers_committed','body_started','unknown')),
    error_code TEXT,
    received_at INTEGER NOT NULL,
    persisted_at INTEGER NOT NULL,
    total_duration_ms INTEGER NOT NULL,
    upstream_request_sent_after_ms INTEGER,
    first_response_body_after_ms INTEGER,
    first_token_after_ms INTEGER,
    evidence_schema_version INTEGER NOT NULL CHECK (evidence_schema_version = 21),
    evidence_content_sha256 BLOB NOT NULL,
    canonical_request_sha256 BLOB NOT NULL UNIQUE,
    CHECK ((evidence_schema_version=21 AND username_snapshot IS NOT NULL)
        OR (evidence_schema_version<>21 AND username_snapshot IS NULL)),
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT,
    FOREIGN KEY (user_id,username_snapshot) REFERENCES users(id,username) ON DELETE RESTRICT,
    FOREIGN KEY (api_key_id,user_id) REFERENCES api_key(id,user_id) ON DELETE RESTRICT,
    FOREIGN KEY (api_key_id,api_key_credential_id) REFERENCES api_key_credential(api_key_id,id),
    FOREIGN KEY (logical_model_id,logical_model_version_id)
        REFERENCES logical_model_version(logical_model_id,id)
);

DROP TABLE "request_record";

ALTER TABLE "request_record_phase1_next" RENAME TO "request_record";

CREATE TABLE system_setting_phase1_next (setting_key TEXT PRIMARY KEY NOT NULL CHECK (setting_key IN ('user.max_keys_per_user','user.default_group_id')),
 value_json TEXT NOT NULL CHECK (length(value_json) <= 128 AND json_valid(value_json)),schema_version INTEGER NOT NULL CHECK (schema_version=1),
 revision INTEGER NOT NULL CHECK (revision >= 0),updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
 CHECK (CASE WHEN json_valid(value_json) THEN ((setting_key='user.max_keys_per_user' AND json_type(value_json)='integer' AND json_extract(value_json,'$') BETWEEN 1 AND 2147483647) OR (setting_key='user.default_group_id' AND (json_type(value_json)='null' OR (json_type(value_json)='integer' AND json_extract(value_json,'$') BETWEEN 1 AND 9223372036854775807)))) ELSE 0 END));

ALTER TABLE "system_setting_phase1_next" RENAME TO "system_setting";

INSERT INTO "system_setting"("setting_key","value_json","schema_version","revision","updated_at") SELECT "setting_key","value_json","schema_version","revision","updated_at" FROM phase1_keep_system_setting;

CREATE TABLE user_admission_policy_phase1_next (user_id INTEGER PRIMARY KEY NOT NULL CHECK (user_id > 0) REFERENCES users(id) ON DELETE RESTRICT,
 rate_limit_rpm INTEGER CHECK (rate_limit_rpm IS NULL OR rate_limit_rpm BETWEEN 1 AND 2147483647),
 max_concurrent_requests INTEGER CHECK (max_concurrent_requests IS NULL OR max_concurrent_requests BETWEEN 1 AND 2147483647),
 revision INTEGER NOT NULL CHECK (revision >= 0),created_at INTEGER NOT NULL CHECK (created_at >= 0), updated_at INTEGER NOT NULL CHECK (updated_at >= created_at));

ALTER TABLE "user_admission_policy_phase1_next" RENAME TO "user_admission_policy";

INSERT INTO "user_admission_policy"("user_id","rate_limit_rpm","max_concurrent_requests","revision","created_at","updated_at") SELECT "user_id","rate_limit_rpm","max_concurrent_requests","revision","created_at","updated_at" FROM phase1_keep_user_admission_policy;

CREATE TABLE "user_auth_session_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    user_id INTEGER NOT NULL CHECK (user_id > 0),
    current_refresh_jti TEXT NOT NULL UNIQUE CHECK (length(current_refresh_jti) BETWEEN 1 AND 128),
    refresh_generation INTEGER NOT NULL CHECK (refresh_generation >= 0),
    signing_key_id TEXT NOT NULL CHECK (length(signing_key_id) BETWEEN 1 AND 128),
    credential_epoch TEXT NOT NULL CHECK (length(credential_epoch)=36 AND credential_epoch=lower(credential_epoch)),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    last_rotated_at INTEGER NOT NULL CHECK (last_rotated_at >= created_at),
    idle_expires_at INTEGER NOT NULL CHECK (idle_expires_at >= last_rotated_at),
    absolute_expires_at INTEGER NOT NULL CHECK (absolute_expires_at >= idle_expires_at),
    revoked_at INTEGER CHECK (revoked_at IS NULL OR revoked_at >= created_at),
    revoked_reason TEXT CHECK (revoked_reason IS NULL OR length(revoked_reason) BETWEEN 1 AND 128),
    CHECK ((revoked_at IS NULL) = (revoked_reason IS NULL)),
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT
);

DROP TABLE "user_auth_session";

ALTER TABLE "user_auth_session_phase1_next" RENAME TO "user_auth_session";

INSERT INTO "user_auth_session"("id","user_id","current_refresh_jti","refresh_generation","signing_key_id","credential_epoch","created_at","last_rotated_at","idle_expires_at","absolute_expires_at","revoked_at","revoked_reason") SELECT "id","user_id","current_refresh_jti","refresh_generation","signing_key_id","credential_epoch","created_at","last_rotated_at","idle_expires_at","absolute_expires_at","revoked_at","revoked_reason" FROM phase1_keep_user_auth_session;

CREATE TABLE "user_group_member_phase1_next" (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    group_id INTEGER NOT NULL REFERENCES user_group(id) ON DELETE RESTRICT,
    PRIMARY KEY (user_id,group_id)
);

DROP TABLE "user_group_member";

ALTER TABLE "user_group_member_phase1_next" RENAME TO "user_group_member";

INSERT INTO "user_group_member"("user_id","group_id") SELECT "user_id","group_id" FROM phase1_keep_user_group_member;

CREATE TABLE "user_totp_recovery_code_phase1_next" (
    user_id INTEGER NOT NULL CHECK (user_id > 0),
    code_id TEXT NOT NULL CHECK (length(code_id)=4 AND code_id=upper(code_id) AND code_id NOT GLOB '*[^0123456789ABCDEFGHJKMNPQRSTVWXYZ]*'),
    code_verifier TEXT NOT NULL CHECK (length(code_verifier) BETWEEN 20 AND 1024),
    PRIMARY KEY (user_id,code_id),
    FOREIGN KEY (user_id) REFERENCES user_totp(user_id) ON DELETE RESTRICT
);

DROP TABLE "user_totp_recovery_code";

ALTER TABLE "user_totp_recovery_code_phase1_next" RENAME TO "user_totp_recovery_code";

INSERT INTO "user_totp_recovery_code"("user_id","code_id","code_verifier") SELECT "user_id","code_id","code_verifier" FROM phase1_keep_user_totp_recovery_code;

CREATE TABLE "users_phase1_next" (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    username TEXT COLLATE BINARY NOT NULL UNIQUE
        CHECK (length(username) BETWEEN 1 AND 64 AND username NOT GLOB '*[^a-z0-9_-]*'),
    nickname TEXT NOT NULL CHECK (length(trim(nickname,
        char(9,10,11,12,13,32,133,160,5760,8192,8193,8194,8195,8196,8197,
             8198,8199,8200,8201,8202,8232,8233,8239,8287,12288))) > 0),
    is_enabled BOOLEAN NOT NULL CHECK (is_enabled IN (0,1)),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
    role TEXT NOT NULL DEFAULT 'user'
        CHECK (role IN ('admin','manager','user') AND (role <> 'admin' OR is_enabled=1)),
    password_verifier TEXT CHECK (password_verifier IS NULL OR
        (length(password_verifier) BETWEEN 20 AND 1024 AND substr(password_verifier,1,10)='$argon2id$')),
    credential_epoch TEXT NOT NULL CHECK (length(credential_epoch)=36 AND credential_epoch=lower(credential_epoch)),
    credential_revision INTEGER NOT NULL DEFAULT 0 CHECK (credential_revision >= 0),
    UNIQUE (id,username),
    CHECK ((password_verifier IS NULL AND role='user' AND credential_revision=0) OR (password_verifier IS NOT NULL AND credential_revision>=1))
);

DROP TABLE "users";

ALTER TABLE "users_phase1_next" RENAME TO "users";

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

CREATE INDEX idx_api_key_user ON api_key(user_id,id);

CREATE TRIGGER trg_user_key_owner_immutable BEFORE UPDATE OF user_id ON api_key
WHEN NEW.user_id <> OLD.user_id
BEGIN SELECT RAISE(ABORT,'API Key User owner is immutable'); END;

CREATE UNIQUE INDEX uq_api_key_active_credential ON api_key_credential(api_key_id) WHERE revoked_at IS NULL;

CREATE UNIQUE INDEX uq_api_key_active_hash ON api_key_credential(api_key_hash) WHERE api_key_hash IS NOT NULL;

CREATE TRIGGER trg_accounting_cost_component_graph BEFORE INSERT ON cost_component
WHEN EXISTS (SELECT 1 FROM cost_fact f WHERE f.request_record_id=NEW.request_record_id AND f.schema_version=7)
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
)
BEGIN SELECT RAISE(ABORT,'accounting component or schema mismatch'); END;

CREATE TRIGGER trg_accounting_immutable_cost_component_delete BEFORE DELETE ON cost_component
WHEN EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=7)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_cost_component_update BEFORE UPDATE ON cost_component
WHEN EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=7)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_cost_component_schedule_ref_immutable_delete BEFORE DELETE ON cost_component_schedule_ref
BEGIN SELECT RAISE(ABORT,'cost_component_schedule_ref is immutable'); END;

CREATE TRIGGER trg_cost_component_schedule_ref_immutable_update BEFORE UPDATE ON cost_component_schedule_ref
BEGIN SELECT RAISE(ABORT,'cost_component_schedule_ref is immutable'); END;

CREATE TRIGGER trg_cost_component_schedule_ref_v5 BEFORE INSERT ON cost_component_schedule_ref
WHEN NOT EXISTS (SELECT 1 FROM cost_fact f JOIN rate_card_version v ON v.id=NEW.rate_card_version_id
                 WHERE f.request_record_id=NEW.request_record_id AND f.schema_version=7
                   AND v.pricing_schema_version=4)
BEGIN SELECT RAISE(ABORT,'schedule cost reference requires CostFact V7 and Rate Card V4'); END;

CREATE TRIGGER trg_accounting_immutable_cost_fact_delete BEFORE DELETE ON cost_fact
WHEN OLD.schema_version=7
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_cost_fact_update BEFORE UPDATE ON cost_fact
WHEN OLD.schema_version=7
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_cost_fact_matches_evidence BEFORE INSERT ON cost_fact WHEN NOT EXISTS (SELECT 1 FROM request_record r WHERE r.record_id=NEW.request_record_id AND r.evidence_schema_version=21 AND NEW.schema_version=7) BEGIN SELECT RAISE(ABORT,'CostFact schema does not match Evidence'); END;

CREATE TRIGGER trg_accounting_immutable_cost_issue_delete BEFORE DELETE ON cost_issue
WHEN EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=7)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_cost_issue_update BEFORE UPDATE ON cost_issue
WHEN EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=7)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_cost_line_delete BEFORE DELETE ON cost_line
WHEN EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=7)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_cost_line_update BEFORE UPDATE ON cost_line
WHEN EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=7)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_immutable_cost_usd_component_delete BEFORE DELETE ON cost_usd_component
BEGIN SELECT RAISE(ABORT, 'cost_usd_component is immutable'); END;

CREATE TRIGGER trg_immutable_cost_usd_component_update BEFORE UPDATE ON cost_usd_component
BEGIN SELECT RAISE(ABORT, 'cost_usd_component is immutable'); END;

CREATE TRIGGER trg_immutable_cost_usd_fact_delete BEFORE DELETE ON cost_usd_fact
BEGIN SELECT RAISE(ABORT, 'cost_usd_fact is immutable'); END;

CREATE TRIGGER trg_immutable_cost_usd_fact_update BEFORE UPDATE ON cost_usd_fact
BEGIN SELECT RAISE(ABORT, 'cost_usd_fact is immutable'); END;

CREATE TRIGGER trg_credit_replenishment_cycle_contract BEFORE INSERT ON credit_replenishment_cycle
WHEN NEW.executed_at < NEW.scheduled_at
    OR NEW.created_at <> NEW.executed_at
    OR NEW.plan_version_id IS NOT (
        SELECT v.id FROM credit_replenishment_plan_version v
        WHERE v.plan_id=NEW.plan_id
          AND v.effective_from <= CASE WHEN NEW.execution_reason='SCHEDULED'
                                      THEN NEW.scheduled_at ELSE NEW.executed_at END
        ORDER BY v.effective_from DESC,v.version_no DESC LIMIT 1)
    OR substr(NEW.local_cycle_key,1,instr(NEW.local_cycle_key,':')-1) IS NOT (
        SELECT interval_kind FROM credit_replenishment_plan_version WHERE id=NEW.plan_version_id)
    OR NOT EXISTS (
        SELECT 1 FROM credit_replenishment_plan p
        JOIN credit_account a ON a.id=p.credit_account_id
        JOIN users u ON u.id=a.user_id
        WHERE p.id=NEW.plan_id AND p.credit_account_id=NEW.credit_account_id
          AND p.enabled=1 AND a.status='OPEN' AND u.is_enabled=1
          AND (NEW.execution_reason<>'SCHEDULED' OR p.next_scheduled_at=NEW.scheduled_at))
    OR NEW.granted_amount_picos <> (
        SELECT CASE WHEN v.mode='FIXED_GRANT' THEN CASE
            WHEN NEW.balance_before_picos >= v.cap_amount_picos THEN 0
            WHEN NEW.balance_before_picos <= v.cap_amount_picos-v.amount_picos THEN v.amount_picos
            ELSE v.cap_amount_picos-NEW.balance_before_picos END
        ELSE CASE WHEN NEW.balance_before_picos >= v.amount_picos THEN 0
            ELSE v.amount_picos-NEW.balance_before_picos END END
        FROM credit_replenishment_plan_version v WHERE v.id=NEW.plan_version_id)
    OR (NEW.execution_reason<>'SCHEDULED' AND
        (SELECT mode FROM credit_replenishment_plan_version WHERE id=NEW.plan_version_id)<>'TOP_UP_TO')
    OR (NEW.granted_amount_picos=0 AND
        (SELECT mode FROM credit_replenishment_plan_version WHERE id=NEW.plan_version_id)='TOP_UP_TO')
BEGIN SELECT RAISE(ABORT,'User replenishment cycle owner, version, reason or amount mismatch'); END;

CREATE TRIGGER trg_user_replenishment_cycle_immutable_delete BEFORE DELETE ON credit_replenishment_cycle
BEGIN SELECT RAISE(ABORT,'User replenishment cycle is immutable'); END;

CREATE TRIGGER trg_user_replenishment_cycle_immutable_update BEFORE UPDATE ON credit_replenishment_cycle
BEGIN SELECT RAISE(ABORT,'User replenishment cycle is immutable'); END;

CREATE TRIGGER trg_accounting_credit_settlement_graph BEFORE INSERT ON credit_settlement
WHEN NOT EXISTS (SELECT 1 FROM cost_fact f
    JOIN request_record r ON r.record_id=f.request_record_id
    JOIN credit_account a ON a.id=NEW.credit_account_id AND a.user_id=r.user_id
    WHERE f.request_record_id=NEW.request_record_id AND r.api_key_id=NEW.api_key_id
      AND a.currency_code=NEW.account_currency_code
      AND ((NEW.schema_version=2 AND f.schema_version IN (4,5)) OR
           (NEW.schema_version=3 AND f.schema_version=7
            AND EXISTS (SELECT 1 FROM cost_component c WHERE c.request_record_id=f.request_record_id
                        AND c.billing_mode IN ('WALLET_ONLY','WALLET_AND_COST')))))
BEGIN SELECT RAISE(ABORT,'accounting component or schema mismatch'); END;

CREATE TRIGGER trg_accounting_immutable_credit_settlement_delete BEFORE DELETE ON credit_settlement
WHEN OLD.schema_version=3
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_credit_settlement_update BEFORE UPDATE ON credit_settlement
WHEN OLD.schema_version=3
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_credit_settlement_component_graph BEFORE INSERT ON credit_settlement_component
WHEN EXISTS (SELECT 1 FROM credit_settlement s WHERE s.request_record_id=NEW.request_record_id AND s.schema_version=3)
AND NOT EXISTS (SELECT 1 FROM cost_component c WHERE c.request_record_id=NEW.request_record_id
    AND c.component_ordinal=NEW.component_ordinal AND c.billing_mode IN ('WALLET_ONLY','WALLET_AND_COST')
    AND (c.currency_code=NEW.source_currency_code OR (c.currency_code IS NULL AND NEW.source_currency_code IS NULL))
    AND (c.adjusted_subtotal_picos=NEW.source_amount_picos OR (c.adjusted_subtotal_picos IS NULL AND NEW.source_amount_picos IS NULL))
    AND EXISTS (SELECT 1 FROM credit_settlement s WHERE s.request_record_id=NEW.request_record_id
                AND s.account_currency_code=NEW.account_currency_code))
BEGIN SELECT RAISE(ABORT,'accounting component or schema mismatch'); END;

CREATE TRIGGER trg_accounting_immutable_credit_settlement_component_delete BEFORE DELETE ON credit_settlement_component
WHEN EXISTS (SELECT 1 FROM credit_settlement WHERE request_record_id=OLD.request_record_id AND schema_version=3)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_credit_settlement_component_update BEFORE UPDATE ON credit_settlement_component
WHEN EXISTS (SELECT 1 FROM credit_settlement WHERE request_record_id=OLD.request_record_id AND schema_version=3)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_immutable_logical_version_delete BEFORE DELETE ON logical_model_version BEGIN SELECT RAISE(ABORT, 'logical_model_version is immutable'); END;

CREATE TRIGGER trg_immutable_logical_version_update BEFORE UPDATE ON logical_model_version BEGIN SELECT RAISE(ABORT, 'logical_model_version is immutable'); END;

CREATE TRIGGER trg_billing_binding_scene
BEFORE INSERT ON model_billing_profile_version
WHEN NEW.rate_card_id IS NOT NULL AND NOT EXISTS (
    SELECT 1
    FROM model_billing_profile p
    JOIN rate_card c ON c.id=NEW.rate_card_id AND c.billing_scene=p.billing_scene
    WHERE p.id=NEW.profile_id AND p.model_id=NEW.model_id
)
BEGIN
    SELECT RAISE(ABORT, 'billing profile binding owner or scene mismatch');
END;

CREATE TRIGGER trg_immutable_billing_version_delete
BEFORE DELETE ON model_billing_profile_version
BEGIN
    SELECT RAISE(ABORT, 'model_billing_profile_version is immutable');
END;

CREATE TRIGGER trg_immutable_billing_version_update
BEFORE UPDATE ON model_billing_profile_version
BEGIN
    SELECT RAISE(ABORT, 'model_billing_profile_version is immutable');
END;

CREATE TRIGGER trg_immutable_model_version_delete BEFORE DELETE ON model_version BEGIN SELECT RAISE(ABORT, 'model_version is immutable'); END;

CREATE TRIGGER trg_immutable_model_version_update BEFORE UPDATE ON model_version BEGIN SELECT RAISE(ABORT, 'model_version is immutable'); END;

CREATE INDEX idx_pricing_schedule_version_effective ON pricing_schedule_version(schedule_id,effective_from);

CREATE TRIGGER trg_pricing_schedule_version_immutable_delete BEFORE DELETE ON pricing_schedule_version
BEGIN SELECT RAISE(ABORT,'pricing_schedule_version is immutable'); END;

CREATE TRIGGER trg_pricing_schedule_version_immutable_update BEFORE UPDATE ON pricing_schedule_version
WHEN NEW.id IS NOT OLD.id OR NEW.schedule_id IS NOT OLD.schedule_id
  OR NEW.effective_from IS NOT OLD.effective_from OR NEW.schema_version IS NOT OLD.schema_version OR NEW.schedule_payload IS NOT OLD.schedule_payload
  OR NEW.canonical_sha256 IS NOT OLD.canonical_sha256 OR NEW.created_at IS NOT OLD.created_at
  OR OLD.cancelled_at IS NOT NULL OR NEW.cancelled_at IS NULL OR NEW.cancellation_reason IS NULL
BEGIN SELECT RAISE(ABORT,'pricing_schedule_version content is immutable'); END;

CREATE UNIQUE INDEX uq_pricing_schedule_effective_live ON pricing_schedule_version(schedule_id,effective_from) WHERE cancelled_at IS NULL;

CREATE UNIQUE INDEX uq_provider_live_key ON provider(provider_key) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_provider_live_name ON provider(name) WHERE deleted_at IS NULL;

CREATE TRIGGER trg_provider_credential_lifecycle
BEFORE UPDATE ON provider_credential
WHEN NOT (
    NEW.id = OLD.id AND NEW.provider_id = OLD.provider_id AND NEW.credential_form = OLD.credential_form
    AND NEW.key_mask = OLD.key_mask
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

CREATE TRIGGER trg_immutable_provider_version_delete
BEFORE DELETE ON provider_version
BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;

CREATE TRIGGER trg_immutable_provider_version_update
BEFORE UPDATE ON provider_version
BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;

CREATE TRIGGER trg_phase1_rate_card_version_immutable_update BEFORE UPDATE ON rate_card_version WHEN NEW.id IS NOT OLD.id OR NEW.rate_card_id IS NOT OLD.rate_card_id OR NEW.effective_from IS NOT OLD.effective_from OR NEW.pricing_schema_version IS NOT OLD.pricing_schema_version OR NEW.pricing_payload IS NOT OLD.pricing_payload OR NEW.schedule_id IS NOT OLD.schedule_id OR NEW.canonical_sha256 IS NOT OLD.canonical_sha256 OR NEW.created_at IS NOT OLD.created_at OR OLD.cancelled_at IS NOT NULL OR NEW.cancelled_at IS NULL OR NEW.cancellation_reason IS NULL BEGIN SELECT RAISE(ABORT,'configuration version is immutable'); END;

CREATE TRIGGER trg_phase1_rate_card_version_immutable_delete BEFORE DELETE ON rate_card_version BEGIN SELECT RAISE(ABORT,'configuration version is immutable'); END;

CREATE UNIQUE INDEX uq_rate_card_effective_live ON rate_card_version(rate_card_id,effective_from) WHERE cancelled_at IS NULL;

CREATE INDEX idx_rate_card_effective ON rate_card_version(rate_card_id,effective_from DESC,created_at DESC,id DESC);

CREATE TRIGGER trg_immutable_channel_snapshot_delete BEFORE DELETE ON request_channel_api_snapshot
BEGIN SELECT RAISE(ABORT, 'request_channel_api_snapshot is immutable'); END;

CREATE TRIGGER trg_immutable_channel_snapshot_update BEFORE UPDATE ON request_channel_api_snapshot
BEGIN SELECT RAISE(ABORT, 'request_channel_api_snapshot is immutable'); END;

CREATE TRIGGER trg_request_channel_snapshot_matches_record BEFORE INSERT ON request_channel_api_snapshot
WHEN NOT EXISTS (SELECT 1 FROM request_record AS r
        WHERE r.record_id = NEW.request_record_id
          AND (NEW.patch_snapshot_payload IS NULL OR (
              json_type(NEW.patch_snapshot_payload, '$.provider_id') = 'integer' AND
              json_extract(NEW.patch_snapshot_payload, '$.provider_id') = NEW.provider_id AND
              json_extract(NEW.patch_snapshot_payload, '$.request_contract') = NEW.request_contract AND
              json_type(NEW.patch_snapshot_payload, '$.executable') IN ('true', 'false') AND
              json_type(NEW.patch_snapshot_payload, '$.has_conflicts') IN ('true', 'false') AND
              (json_extract(NEW.patch_snapshot_payload, '$.executable') = 0 OR
               json_extract(NEW.patch_snapshot_payload, '$.has_conflicts') = 0)))
          AND (NEW.selection_reason <> 'PROTOCOL_MATCH' OR r.downstream_protocol = CASE NEW.request_contract WHEN 'RESPONSES' THEN 'RESPONSES' WHEN 'ANTHROPIC_MESSAGES' THEN 'ANTHROPIC' WHEN 'GEMINI_GENERATE_CONTENT' THEN 'GEMINI' WHEN 'GEMINI_COUNT_TOKENS' THEN 'GEMINI' ELSE 'OPENAI' END)
          AND ((NEW.selection_reason = 'ADMIN_DIAGNOSTIC' AND EXISTS (
                SELECT 1 FROM request_diagnostic_context AS d
                WHERE d.request_record_id = NEW.request_record_id
                  AND d.provider_id = NEW.provider_id
                  AND d.provider_version_id = NEW.provider_version_id
                  AND d.channel_type = NEW.channel_type
                  AND d.api_id = NEW.api_id
                  AND d.request_contract = NEW.request_contract
                  AND d.provider_credential_id = NEW.provider_credential_id
                  AND d.credential_form = NEW.credential_form
              )) OR (NEW.selection_reason <> 'ADMIN_DIAGNOSTIC' AND NOT EXISTS (
                SELECT 1 FROM request_diagnostic_context AS d WHERE d.request_record_id = NEW.request_record_id
              ))))
BEGIN SELECT RAISE(ABORT, 'channel API snapshot does not match immutable request record'); END;

CREATE TRIGGER trg_immutable_request_diagnostic_context_update BEFORE UPDATE ON request_diagnostic_context
BEGIN SELECT RAISE(ABORT, 'request_diagnostic_context is immutable'); END;

CREATE TRIGGER trg_request_diagnostic_context_matches_record BEFORE INSERT ON request_diagnostic_context
WHEN NOT EXISTS (
    SELECT 1 FROM request_record AS r
    WHERE r.record_id = NEW.request_record_id
      AND json_extract(NEW.context_payload, '$.request_id') = r.request_id
      AND NEW.operation = r.operation
      AND NOT EXISTS (
          SELECT 1 FROM request_channel_api_snapshot AS c
          WHERE c.request_record_id = r.record_id
            AND c.selection_reason <> 'ADMIN_DIAGNOSTIC'
      )
)
BEGIN SELECT RAISE(ABORT, 'diagnostic context does not match immutable request record'); END;

CREATE TRIGGER trg_request_diagnostic_component_matches_context BEFORE INSERT ON request_execution_component
WHEN NEW.component_role = 'PRIMARY' AND EXISTS (
    SELECT 1 FROM request_diagnostic_context AS d
    WHERE d.request_record_id = NEW.request_record_id
      AND (d.provider_id <> NEW.provider_id OR d.provider_version_id <> NEW.provider_version_id OR
           d.model_id <> NEW.model_id OR d.model_version_id <> NEW.model_version_id)
)
BEGIN SELECT RAISE(ABORT, 'diagnostic primary component does not match context'); END;

CREATE UNIQUE INDEX uq_request_patch_variant_scope
ON request_patch_variant(provider_id,request_contract,COALESCE(model_id,0),COALESCE(current_suffix,''))
WHERE deleted_at IS NULL;

CREATE TRIGGER trg_phase1_request_patch_variant_version_immutable_update BEFORE UPDATE ON request_patch_variant_version BEGIN SELECT RAISE(ABORT,'configuration version is immutable'); END;

CREATE TRIGGER trg_phase1_request_patch_variant_version_immutable_delete BEFORE DELETE ON request_patch_variant_version BEGIN SELECT RAISE(ABORT,'configuration version is immutable'); END;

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

CREATE TRIGGER trg_accounting_immutable_request_record_delete BEFORE DELETE ON request_record
WHEN OLD.evidence_schema_version=21
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_request_record_update BEFORE UPDATE ON request_record
WHEN OLD.evidence_schema_version=21
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_user_request_owner_immutable BEFORE UPDATE OF user_id ON request_record
WHEN NEW.user_id <> OLD.user_id
BEGIN SELECT RAISE(ABORT,'Request User owner is immutable'); END;

CREATE TRIGGER trg_immutable_sensitive_summary_update BEFORE UPDATE ON request_sensitive_content_summary
BEGIN SELECT RAISE(ABORT, 'sensitive summary is immutable'); END;

CREATE TRIGGER trg_sensitive_summary_matches_record BEFORE INSERT ON request_sensitive_content_summary
WHEN NOT EXISTS (
    SELECT 1 FROM request_record r WHERE r.record_id = NEW.request_record_id
    AND r.request_id = json_extract(NEW.summary_payload, '$.request_id')
    AND r.user_id = json_extract(NEW.summary_payload, '$.user_id')
)
BEGIN SELECT RAISE(ABORT, 'sensitive summary does not match request ownership'); END;

CREATE INDEX idx_user_auth_session_user_idle ON user_auth_session(user_id,idle_expires_at,id);

CREATE INDEX idx_user_group_member_group ON user_group_member(group_id,user_id);

CREATE UNIQUE INDEX uq_users_single_admin ON users(role) WHERE role='admin';

CREATE TRIGGER trg_admin_enabled BEFORE UPDATE OF is_enabled ON users
WHEN OLD.role='admin' AND NEW.is_enabled<>1
BEGIN SELECT RAISE(ABORT,'admin cannot be disabled'); END;

CREATE TRIGGER trg_admin_no_delete BEFORE DELETE ON users WHEN OLD.role='admin'
BEGIN SELECT RAISE(ABORT,'admin cannot be deleted'); END;

CREATE TRIGGER trg_user_credential_required BEFORE INSERT ON users
WHEN NEW.credential_epoch='00000000-0000-0000-0000-000000000000'
BEGIN SELECT RAISE(ABORT,'new User requires credential epoch'); END;

CREATE TRIGGER trg_user_disable_epoch BEFORE UPDATE OF is_enabled ON users
WHEN OLD.role IN ('user','manager') AND OLD.is_enabled=1 AND NEW.is_enabled=0
    AND NEW.credential_epoch=OLD.credential_epoch
BEGIN SELECT RAISE(ABORT,'disabling User requires a new credential epoch'); END;

CREATE TRIGGER trg_user_identity_immutable BEFORE UPDATE OF id,username ON users
WHEN NEW.id<>OLD.id OR NEW.username<>OLD.username
BEGIN SELECT RAISE(ABORT,'User identity is immutable'); END;

CREATE TRIGGER trg_user_role_change BEFORE UPDATE OF role ON users
WHEN NEW.role<>OLD.role AND (
    OLD.role='admin' OR NEW.role='admin'
    OR NEW.revision<>OLD.revision+1 OR NEW.credential_revision<>OLD.credential_revision+1
    OR NEW.credential_epoch=OLD.credential_epoch
    OR NEW.updated_at<OLD.updated_at
    OR NEW.password_verifier IS NOT OLD.password_verifier
    OR NEW.nickname IS NOT OLD.nickname OR NEW.is_enabled IS NOT OLD.is_enabled)
BEGIN SELECT RAISE(ABORT,'role change requires both revisions and a new credential epoch'); END;

CREATE TRIGGER trg_phase1_pricing_adjustment_content_immutable BEFORE UPDATE ON pricing_adjustment WHEN NEW.id IS NOT OLD.id OR NEW.model_id IS NOT OLD.model_id OR NEW.name IS NOT OLD.name OR NEW.description IS NOT OLD.description OR NEW.factor_ppm IS NOT OLD.factor_ppm OR NEW.starts_at IS NOT OLD.starts_at OR NEW.ends_at IS NOT OLD.ends_at OR NEW.created_at IS NOT OLD.created_at OR OLD.stopped_at IS NOT NULL OR NEW.stopped_at IS NULL BEGIN SELECT RAISE(ABORT,'pricing adjustment content is immutable'); END;

CREATE TRIGGER trg_immutable_model_capability_update BEFORE UPDATE ON model_version_capability BEGIN SELECT RAISE(ABORT,'model_version_capability is immutable'); END;
CREATE TRIGGER trg_immutable_model_capability_delete BEFORE DELETE ON model_version_capability BEGIN SELECT RAISE(ABORT,'model_version_capability is immutable'); END;
CREATE TRIGGER trg_sealed_model_capability_insert BEFORE INSERT ON model_version_capability
WHEN EXISTS (SELECT 1 FROM model_version WHERE id=NEW.model_version_id)
BEGIN SELECT RAISE(ABORT,'model_version capability content is already sealed'); END;

CREATE TRIGGER trg_immutable_logical_capability_update BEFORE UPDATE ON logical_model_version_capability BEGIN SELECT RAISE(ABORT,'logical_model_version_capability is immutable'); END;
CREATE TRIGGER trg_immutable_logical_capability_delete BEFORE DELETE ON logical_model_version_capability BEGIN SELECT RAISE(ABORT,'logical_model_version_capability is immutable'); END;
CREATE TRIGGER trg_sealed_logical_capability_insert BEFORE INSERT ON logical_model_version_capability
WHEN EXISTS (SELECT 1 FROM logical_model_version WHERE id=NEW.logical_model_version_id)
BEGIN SELECT RAISE(ABORT,'logical_model_version capability content is already sealed'); END;

CREATE TRIGGER trg_logical_version_policy BEFORE INSERT ON logical_model_version
WHEN NEW.capability_policy='FOLLOW_TARGET' AND EXISTS (
    SELECT 1 FROM logical_model_version_capability WHERE logical_model_version_id=NEW.id)
BEGIN SELECT RAISE(ABORT,'FOLLOW_TARGET cannot persist declared capabilities'); END;

-- Root identity/scope cannot change after publication.
CREATE TRIGGER trg_phase1_request_patch_variant_scope_immutable BEFORE UPDATE ON request_patch_variant
WHEN NEW.id IS NOT OLD.id OR NEW.provider_id IS NOT OLD.provider_id
 OR NEW.request_contract IS NOT OLD.request_contract OR NEW.model_id IS NOT OLD.model_id
 OR NEW.created_at IS NOT OLD.created_at
BEGIN SELECT RAISE(ABORT,'request patch scope is immutable'); END;

CREATE TRIGGER trg_phase1_rate_card_identity BEFORE UPDATE ON rate_card WHEN NEW.id IS NOT OLD.id OR NEW.billing_scene IS NOT OLD.billing_scene OR NEW.currency_code IS NOT OLD.currency_code OR NEW.created_at IS NOT OLD.created_at BEGIN SELECT RAISE(ABORT,'Rate Card identity is immutable'); END;

CREATE TRIGGER trg_phase1_accounting_profile_identity BEFORE UPDATE ON model_billing_profile WHEN NEW.id IS NOT OLD.id OR NEW.model_id IS NOT OLD.model_id OR NEW.billing_scene IS NOT OLD.billing_scene OR NEW.created_at IS NOT OLD.created_at BEGIN SELECT RAISE(ABORT,'accounting profile identity is immutable'); END;


CREATE TRIGGER trg_phase1_pricing_adjustment_insert_guard BEFORE INSERT ON pricing_adjustment
WHEN NEW.stopped_at IS NOT NULL
 OR NOT EXISTS (SELECT 1 FROM model WHERE id=NEW.model_id AND deleted_at IS NULL)
 OR EXISTS (SELECT 1 FROM pricing_adjustment a WHERE a.model_id=NEW.model_id AND NEW.starts_at<COALESCE(a.stopped_at,a.ends_at) AND a.starts_at<NEW.ends_at)
BEGIN SELECT RAISE(ABORT,'pricing adjustment creation or interval is invalid'); END;
