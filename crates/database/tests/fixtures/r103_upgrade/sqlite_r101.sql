-- R10.1 channel baseline. Bootstrap wraps it for the admitted in-place legacy transition.
-- Channel API declarations remain code-owned; this table stores request facts only.

PRAGMA foreign_keys = ON;

CREATE TABLE provider (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    current_version_id INTEGER NOT NULL CHECK (typeof(current_version_id) = 'integer' AND current_version_id > 0),
    provider_key TEXT NOT NULL CHECK (length(provider_key) BETWEEN 1 AND 120),
    current_name TEXT NOT NULL CHECK (length(current_name) BETWEEN 1 AND 120),
    revision INTEGER NOT NULL CHECK (typeof(revision) = 'integer' AND revision >= 0),
    deleted_at INTEGER CHECK (deleted_at IS NULL OR (typeof(deleted_at) = 'integer' AND deleted_at >= 0)),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= created_at),
    balance_query_config_json TEXT,
    UNIQUE (id, current_version_id),
    FOREIGN KEY (id, current_version_id) REFERENCES provider_version(provider_id, id)
        ON DELETE NO ACTION ON UPDATE RESTRICT DEFERRABLE INITIALLY DEFERRED
);

CREATE UNIQUE INDEX uq_provider_live_key ON provider(provider_key) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_provider_live_name ON provider(current_name) WHERE deleted_at IS NULL;

CREATE TABLE provider_version (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    provider_id INTEGER NOT NULL CHECK (typeof(provider_id) = 'integer' AND provider_id > 0),
    version_no INTEGER NOT NULL CHECK (typeof(version_no) = 'integer' AND version_no > 0),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    is_enabled BOOLEAN NOT NULL CHECK (typeof(is_enabled) = 'integer' AND is_enabled IN (0, 1)),
    credential_selection_mode TEXT NOT NULL CHECK (credential_selection_mode IN ('QUEUE', 'RANDOM')),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    channel_type TEXT NOT NULL CHECK (channel_type IN ('OPENAI', 'ANTHROPIC', 'GEMINI', 'VERTEX_AI', 'OPENAI_COMPATIBLE', 'RESPONSES_COMPATIBLE', 'ANTHROPIC_COMPATIBLE', 'GEMINI_COMPATIBLE')),
    config_structure_version INTEGER NOT NULL CHECK (typeof(config_structure_version) = 'integer' AND config_structure_version = 1),
    config_json TEXT NOT NULL CHECK (length(CAST(config_json AS BLOB)) <= 8192 AND CASE WHEN json_valid(config_json) THEN json_type(config_json) = 'object' ELSE 0 END),
    UNIQUE (provider_id, version_no),
    UNIQUE (provider_id, id),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    UNIQUE (provider_id, id, channel_type)
);

CREATE TABLE provider_credential (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    provider_id INTEGER NOT NULL CHECK (typeof(provider_id) = 'integer' AND provider_id > 0),
    description TEXT CHECK (description IS NULL OR length(description) <= 500),
    key_prefix TEXT NOT NULL CHECK (length(key_prefix) BETWEEN 1 AND 64),
    key_last4 TEXT NOT NULL CHECK (length(key_last4) BETWEEN 1 AND 4),
    secret_ciphertext BLOB,
    secret_nonce BLOB,
    secret_format_version INTEGER,
    secret_key_fingerprint TEXT,
    secret_hmac TEXT,
    is_enabled BOOLEAN NOT NULL CHECK (typeof(is_enabled) = 'integer' AND is_enabled IN (0, 1)),
    deleted_at INTEGER CHECK (deleted_at IS NULL OR (typeof(deleted_at) = 'integer' AND deleted_at >= 0)),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= created_at),
    credential_form TEXT NOT NULL CHECK (credential_form IN ('API_KEY', 'VERTEX_SERVICE_ACCOUNT')),
    UNIQUE (provider_id, id),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK (
        (deleted_at IS NULL AND secret_ciphertext IS NOT NULL AND typeof(secret_ciphertext) = 'blob'
            AND secret_nonce IS NOT NULL AND typeof(secret_nonce) = 'blob'
            AND secret_format_version IS NOT NULL AND typeof(secret_format_version) = 'integer' AND secret_format_version > 0
            AND secret_key_fingerprint IS NOT NULL AND secret_hmac IS NOT NULL)
        OR
        (deleted_at IS NOT NULL AND is_enabled = 0 AND secret_ciphertext IS NULL AND secret_nonce IS NULL
            AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL AND secret_hmac IS NULL)
    ),
    UNIQUE (provider_id, id, credential_form)
);

CREATE TABLE rate_card (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    name_key TEXT NOT NULL UNIQUE CHECK (length(name_key) BETWEEN 1 AND 120),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    description TEXT CHECK (description IS NULL OR length(description) <= 1000),
    model_kind TEXT NOT NULL CHECK (model_kind IN ('CHAT', 'EMBEDDING', 'RERANK')),
    currency_code TEXT NOT NULL CHECK (currency_code IN ('CNY', 'USD', 'JPY', 'EUR', 'GBP')),
    archived_at INTEGER CHECK (archived_at IS NULL OR (typeof(archived_at) = 'integer' AND archived_at >= 0)),
    revision INTEGER NOT NULL CHECK (typeof(revision) = 'integer' AND revision >= 0),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= created_at),
    UNIQUE (id, model_kind)
);

CREATE TABLE model (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    provider_id INTEGER NOT NULL CHECK (typeof(provider_id) = 'integer' AND provider_id > 0),
    current_version_id INTEGER NOT NULL CHECK (typeof(current_version_id) = 'integer' AND current_version_id > 0),
    current_public_name TEXT NOT NULL CHECK (length(current_public_name) BETWEEN 1 AND 255),
    model_kind TEXT NOT NULL CHECK (model_kind IN ('CHAT', 'EMBEDDING', 'RERANK')),
    billing_mode TEXT NOT NULL CHECK (billing_mode IN ('FREE', 'METERED')),
    current_rate_card_id INTEGER CHECK (current_rate_card_id IS NULL OR (typeof(current_rate_card_id) = 'integer' AND current_rate_card_id > 0)),
    revision INTEGER NOT NULL CHECK (typeof(revision) = 'integer' AND revision >= 0),
    deleted_at INTEGER CHECK (deleted_at IS NULL OR (typeof(deleted_at) = 'integer' AND deleted_at >= 0)),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= created_at),
    UNIQUE (provider_id, id),
    UNIQUE (id, current_version_id),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (id, current_version_id) REFERENCES model_version(model_id, id)
        ON DELETE NO ACTION ON UPDATE RESTRICT DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (current_rate_card_id, model_kind) REFERENCES rate_card(id, model_kind)
        ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE UNIQUE INDEX uq_model_live_public_name ON model(provider_id, current_public_name) WHERE deleted_at IS NULL;

CREATE TABLE model_version (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    model_id INTEGER NOT NULL CHECK (typeof(model_id) = 'integer' AND model_id > 0),
    provider_id INTEGER NOT NULL CHECK (typeof(provider_id) = 'integer' AND provider_id > 0),
    version_no INTEGER NOT NULL CHECK (typeof(version_no) = 'integer' AND version_no > 0),
    public_name TEXT NOT NULL CHECK (length(public_name) BETWEEN 1 AND 255),
    upstream_model_name TEXT NOT NULL CHECK (length(upstream_model_name) BETWEEN 1 AND 1024),
    is_enabled BOOLEAN NOT NULL CHECK (typeof(is_enabled) = 'integer' AND is_enabled IN (0, 1)),
    direct_access_enabled BOOLEAN NOT NULL CHECK (typeof(direct_access_enabled) = 'integer' AND direct_access_enabled IN (0, 1)),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    UNIQUE (model_id, version_no),
    UNIQUE (model_id, id),
    UNIQUE (id, provider_id),
    FOREIGN KEY (provider_id, model_id) REFERENCES model(provider_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE TABLE api_key (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    current_version_id INTEGER NOT NULL CHECK (typeof(current_version_id) = 'integer' AND current_version_id > 0),
    current_name TEXT NOT NULL CHECK (length(current_name) BETWEEN 1 AND 120),
    description TEXT CHECK (description IS NULL OR length(description) <= 500),
    revision INTEGER NOT NULL CHECK (typeof(revision) = 'integer' AND revision >= 0),
    deleted_at INTEGER CHECK (deleted_at IS NULL OR (typeof(deleted_at) = 'integer' AND deleted_at >= 0)),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= created_at),
    UNIQUE (id, current_version_id),
    FOREIGN KEY (id, current_version_id) REFERENCES api_key_version(api_key_id, id)
        ON DELETE NO ACTION ON UPDATE RESTRICT DEFERRABLE INITIALLY DEFERRED
);

CREATE UNIQUE INDEX uq_api_key_live_name ON api_key(current_name) WHERE deleted_at IS NULL;

CREATE TABLE api_key_version (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    api_key_id INTEGER NOT NULL CHECK (typeof(api_key_id) = 'integer' AND api_key_id > 0),
    version_no INTEGER NOT NULL CHECK (typeof(version_no) = 'integer' AND version_no > 0),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    is_enabled BOOLEAN NOT NULL CHECK (typeof(is_enabled) = 'integer' AND is_enabled IN (0, 1)),
    expires_at INTEGER CHECK (expires_at IS NULL OR (typeof(expires_at) = 'integer' AND expires_at >= 0)),
    default_action TEXT NOT NULL CHECK (default_action IN ('ALLOW', 'DENY')),
    rate_limit_rpm INTEGER CHECK (rate_limit_rpm IS NULL OR (typeof(rate_limit_rpm) = 'integer' AND rate_limit_rpm > 0)),
    max_concurrent_requests INTEGER CHECK (max_concurrent_requests IS NULL OR (typeof(max_concurrent_requests) = 'integer' AND max_concurrent_requests > 0)),
    quota_daily_requests INTEGER CHECK (quota_daily_requests IS NULL OR (typeof(quota_daily_requests) = 'integer' AND quota_daily_requests >= 0)),
    quota_daily_tokens INTEGER CHECK (quota_daily_tokens IS NULL OR (typeof(quota_daily_tokens) = 'integer' AND quota_daily_tokens >= 0)),
    quota_monthly_tokens INTEGER CHECK (quota_monthly_tokens IS NULL OR (typeof(quota_monthly_tokens) = 'integer' AND quota_monthly_tokens >= 0)),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    UNIQUE (api_key_id, version_no),
    UNIQUE (api_key_id, id),
    FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE TABLE api_key_credential (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    api_key_id INTEGER NOT NULL CHECK (typeof(api_key_id) = 'integer' AND api_key_id > 0),
    api_key_hash TEXT,
    key_prefix TEXT NOT NULL CHECK (length(key_prefix) BETWEEN 1 AND 64),
    key_last4 TEXT NOT NULL CHECK (length(key_last4) BETWEEN 1 AND 4),
    secret_ciphertext BLOB,
    secret_nonce BLOB,
    secret_format_version INTEGER,
    secret_key_fingerprint TEXT,
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    revoked_at INTEGER CHECK (revoked_at IS NULL OR (typeof(revoked_at) = 'integer' AND revoked_at >= created_at)),
    UNIQUE (api_key_id, id),
    FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK (
        (revoked_at IS NULL AND api_key_hash IS NOT NULL AND (
            (secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL) OR
            (secret_ciphertext IS NOT NULL AND typeof(secret_ciphertext) = 'blob'
                AND secret_nonce IS NOT NULL AND typeof(secret_nonce) = 'blob'
                AND secret_format_version IS NOT NULL AND typeof(secret_format_version) = 'integer' AND secret_format_version > 0
                AND secret_key_fingerprint IS NOT NULL)))
        OR
        (revoked_at IS NOT NULL AND api_key_hash IS NULL AND secret_ciphertext IS NULL AND secret_nonce IS NULL
            AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL)
    )
);

CREATE UNIQUE INDEX uq_api_key_active_credential ON api_key_credential(api_key_id) WHERE revoked_at IS NULL;

CREATE UNIQUE INDEX uq_api_key_active_hash ON api_key_credential(api_key_hash) WHERE api_key_hash IS NOT NULL;

CREATE TABLE api_key_version_acl_rule (
    api_key_version_id INTEGER NOT NULL CHECK (typeof(api_key_version_id) = 'integer' AND api_key_version_id > 0),
    rule_order INTEGER NOT NULL CHECK (typeof(rule_order) = 'integer' AND rule_order > 0),
    is_enabled BOOLEAN NOT NULL CHECK (typeof(is_enabled) = 'integer' AND is_enabled IN (0, 1)),
    effect TEXT NOT NULL CHECK (effect IN ('ALLOW', 'DENY')),
    target_kind TEXT NOT NULL CHECK (target_kind IN ('PROVIDER', 'MODEL', 'LOGICAL_MODEL')),
    provider_id INTEGER CHECK (provider_id IS NULL OR (typeof(provider_id) = 'integer' AND provider_id > 0)),
    model_id INTEGER CHECK (model_id IS NULL OR (typeof(model_id) = 'integer' AND model_id > 0)),
    logical_model_id INTEGER CHECK (logical_model_id IS NULL OR (typeof(logical_model_id) = 'integer' AND logical_model_id > 0)),
    note TEXT CHECK (note IS NULL OR length(note) <= 500),
    PRIMARY KEY (api_key_version_id, rule_order),
    FOREIGN KEY (api_key_version_id) REFERENCES api_key_version(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (logical_model_id) REFERENCES logical_model(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK (
        (target_kind = 'PROVIDER' AND provider_id IS NOT NULL AND model_id IS NULL AND logical_model_id IS NULL) OR
        (target_kind = 'MODEL' AND provider_id IS NULL AND model_id IS NOT NULL AND logical_model_id IS NULL) OR
        (target_kind = 'LOGICAL_MODEL' AND provider_id IS NULL AND model_id IS NULL AND logical_model_id IS NOT NULL)
    )
);

CREATE UNIQUE INDEX uq_acl_provider_scope ON api_key_version_acl_rule(api_key_version_id, provider_id) WHERE target_kind = 'PROVIDER';

CREATE UNIQUE INDEX uq_acl_model_scope ON api_key_version_acl_rule(api_key_version_id, model_id) WHERE target_kind = 'MODEL';

CREATE UNIQUE INDEX uq_acl_logical_scope ON api_key_version_acl_rule(api_key_version_id, logical_model_id) WHERE target_kind = 'LOGICAL_MODEL';

CREATE TABLE api_key_quota_rollup (
    api_key_id INTEGER NOT NULL CHECK (typeof(api_key_id) = 'integer' AND api_key_id > 0),
    window_kind TEXT NOT NULL CHECK (window_kind IN ('DAY', 'MONTH')),
    window_start INTEGER NOT NULL CHECK (typeof(window_start) = 'integer' AND window_start >= 0),
    request_count INTEGER NOT NULL CHECK (typeof(request_count) = 'integer' AND request_count >= 0),
    known_token_lower_bound INTEGER NOT NULL CHECK (typeof(known_token_lower_bound) = 'integer' AND known_token_lower_bound >= 0),
    token_usage_gap_count INTEGER NOT NULL CHECK (typeof(token_usage_gap_count) = 'integer' AND token_usage_gap_count >= 0),
    CHECK (token_usage_gap_count <= request_count),
    PRIMARY KEY (api_key_id, window_kind, window_start),
    FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE INDEX idx_api_key_quota_current_window
ON api_key_quota_rollup(window_kind, window_start, api_key_id);

CREATE TABLE logical_model (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    current_version_id INTEGER NOT NULL CHECK (typeof(current_version_id) = 'integer' AND current_version_id > 0),
    current_public_name TEXT NOT NULL CHECK (length(current_public_name) BETWEEN 1 AND 255),
    model_kind TEXT NOT NULL CHECK (model_kind IN ('CHAT', 'EMBEDDING', 'RERANK')),
    description TEXT CHECK (description IS NULL OR length(description) <= 500),
    revision INTEGER NOT NULL CHECK (typeof(revision) = 'integer' AND revision >= 0),
    deleted_at INTEGER CHECK (deleted_at IS NULL OR (typeof(deleted_at) = 'integer' AND deleted_at >= 0)),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= created_at),
    UNIQUE (id, current_version_id),
    FOREIGN KEY (id, current_version_id) REFERENCES logical_model_version(logical_model_id, id)
        ON DELETE NO ACTION ON UPDATE RESTRICT DEFERRABLE INITIALLY DEFERRED
);

CREATE UNIQUE INDEX uq_logical_model_live_public_name ON logical_model(current_public_name) WHERE deleted_at IS NULL;

CREATE TABLE logical_model_version (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    logical_model_id INTEGER NOT NULL CHECK (typeof(logical_model_id) = 'integer' AND logical_model_id > 0),
    version_no INTEGER NOT NULL CHECK (typeof(version_no) = 'integer' AND version_no > 0),
    public_name TEXT NOT NULL CHECK (length(public_name) BETWEEN 1 AND 255),
    target_model_id INTEGER NOT NULL CHECK (typeof(target_model_id) = 'integer' AND target_model_id > 0),
    is_enabled BOOLEAN NOT NULL CHECK (typeof(is_enabled) = 'integer' AND is_enabled IN (0, 1)),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    UNIQUE (logical_model_id, version_no),
    UNIQUE (logical_model_id, id),
    FOREIGN KEY (logical_model_id) REFERENCES logical_model(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (target_model_id) REFERENCES model(id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE TABLE request_patch_variant (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    model_id INTEGER CHECK (model_id IS NULL OR (typeof(model_id) = 'integer' AND model_id > 0)),
    current_version_id INTEGER NOT NULL CHECK (typeof(current_version_id) = 'integer' AND current_version_id > 0),
    current_suffix TEXT CHECK (current_suffix IS NULL OR length(current_suffix) BETWEEN 1 AND 64),
    revision INTEGER NOT NULL CHECK (typeof(revision) = 'integer' AND revision >= 0),
    deleted_at INTEGER CHECK (deleted_at IS NULL OR (typeof(deleted_at) = 'integer' AND deleted_at >= 0)),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= created_at),
    provider_id INTEGER NOT NULL CHECK (typeof(provider_id) = 'integer' AND provider_id > 0),
    request_contract TEXT NOT NULL CHECK (request_contract IN ('CHAT_COMPLETIONS', 'RESPONSES', 'ANTHROPIC_MESSAGES', 'GEMINI_GENERATE_CONTENT')),
    UNIQUE (id, current_version_id),
    FOREIGN KEY (id, current_version_id) REFERENCES request_patch_variant_version(variant_id, id)
        ON DELETE NO ACTION ON UPDATE RESTRICT DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (provider_id, model_id) REFERENCES model(provider_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE UNIQUE INDEX uq_patch_provider_base ON request_patch_variant(provider_id, request_contract) WHERE model_id IS NULL AND current_suffix IS NULL AND deleted_at IS NULL;

CREATE UNIQUE INDEX uq_patch_provider_suffix ON request_patch_variant(provider_id, request_contract, current_suffix) WHERE model_id IS NULL AND current_suffix IS NOT NULL AND deleted_at IS NULL;

CREATE UNIQUE INDEX uq_patch_model_base ON request_patch_variant(provider_id, request_contract, model_id) WHERE model_id IS NOT NULL AND current_suffix IS NULL AND deleted_at IS NULL;

CREATE UNIQUE INDEX uq_patch_model_suffix ON request_patch_variant(provider_id, request_contract, model_id, current_suffix) WHERE model_id IS NOT NULL AND current_suffix IS NOT NULL AND deleted_at IS NULL;

CREATE TABLE request_patch_variant_version (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    variant_id INTEGER NOT NULL CHECK (typeof(variant_id) = 'integer' AND variant_id > 0),
    version_no INTEGER NOT NULL CHECK (typeof(version_no) = 'integer' AND version_no > 0),
    suffix TEXT CHECK (suffix IS NULL OR length(suffix) BETWEEN 1 AND 64),
    is_enabled BOOLEAN NOT NULL CHECK (typeof(is_enabled) = 'integer' AND is_enabled IN (0, 1)),
    expose_in_models BOOLEAN NOT NULL CHECK (typeof(expose_in_models) = 'integer' AND expose_in_models IN (0, 1)),
    rules_schema_version INTEGER NOT NULL CHECK (typeof(rules_schema_version) = 'integer' AND rules_schema_version > 0),
    rules_payload TEXT NOT NULL CHECK (length(CAST(rules_payload AS BLOB)) <= 9592320),
    payload_hash BLOB NOT NULL CHECK (typeof(payload_hash) = 'blob' AND length(payload_hash) = 32),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    UNIQUE (variant_id, version_no),
    UNIQUE (variant_id, id),
    FOREIGN KEY (variant_id) REFERENCES request_patch_variant(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK (expose_in_models = 0 OR (is_enabled = 1 AND suffix IS NOT NULL))
);

CREATE TABLE rate_card_version (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    rate_card_id INTEGER NOT NULL CHECK (typeof(rate_card_id) = 'integer' AND rate_card_id > 0),
    version_no INTEGER NOT NULL CHECK (typeof(version_no) = 'integer' AND version_no > 0),
    effective_from INTEGER NOT NULL CHECK (typeof(effective_from) = 'integer' AND effective_from >= 0),
    pricing_schema_version INTEGER NOT NULL CHECK (typeof(pricing_schema_version) = 'integer' AND pricing_schema_version > 0),
    pricing_payload TEXT NOT NULL CHECK (length(CAST(pricing_payload AS BLOB)) <= 154368),
    payload_hash BLOB NOT NULL CHECK (typeof(payload_hash) = 'blob' AND length(payload_hash) = 32),
    cancelled_at INTEGER CHECK (cancelled_at IS NULL OR (typeof(cancelled_at) = 'integer' AND cancelled_at >= 0)),
    cancellation_reason TEXT CHECK (cancellation_reason IS NULL OR length(cancellation_reason) BETWEEN 1 AND 500),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    UNIQUE (rate_card_id, version_no),
    UNIQUE (rate_card_id, id),
    FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK ((cancelled_at IS NULL) = (cancellation_reason IS NULL)),
    CHECK (cancelled_at IS NULL OR (cancelled_at >= created_at AND cancelled_at < effective_from))
);

CREATE UNIQUE INDEX uq_rate_card_effective_live
    ON rate_card_version(rate_card_id, effective_from) WHERE cancelled_at IS NULL;

CREATE INDEX idx_rate_card_effective ON rate_card_version(rate_card_id, effective_from DESC);

CREATE TABLE pricing_adjustment (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    model_id INTEGER NOT NULL CHECK (typeof(model_id) = 'integer' AND model_id > 0),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    description TEXT CHECK (description IS NULL OR length(description) <= 1000),
    factor_ppm INTEGER NOT NULL CHECK (typeof(factor_ppm) = 'integer' AND factor_ppm BETWEEN 0 AND 10000000),
    starts_at INTEGER NOT NULL CHECK (typeof(starts_at) = 'integer' AND starts_at >= 0),
    ends_at INTEGER NOT NULL CHECK (typeof(ends_at) = 'integer' AND ends_at > starts_at),
    stopped_at INTEGER CHECK (stopped_at IS NULL OR (typeof(stopped_at) = 'integer' AND stopped_at >= starts_at AND stopped_at < ends_at)),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE INDEX idx_pricing_adjustment_model_window ON pricing_adjustment(model_id, starts_at, ends_at);

CREATE TABLE request_record (
    record_id INTEGER PRIMARY KEY CHECK (typeof(record_id) = 'integer' AND record_id > 0),
    request_id TEXT NOT NULL UNIQUE CHECK (length(request_id) BETWEEN 1 AND 64),
    client_request_id TEXT CHECK (client_request_id IS NULL OR length(client_request_id) BETWEEN 1 AND 255),
    api_key_id INTEGER NOT NULL CHECK (typeof(api_key_id) = 'integer' AND api_key_id > 0),
    api_key_version_id INTEGER NOT NULL CHECK (typeof(api_key_version_id) = 'integer' AND api_key_version_id > 0),
    api_key_credential_id INTEGER NOT NULL CHECK (typeof(api_key_credential_id) = 'integer' AND api_key_credential_id > 0),
    logical_model_id INTEGER CHECK (logical_model_id IS NULL OR (typeof(logical_model_id) = 'integer' AND logical_model_id > 0)),
    logical_model_version_id INTEGER CHECK (logical_model_version_id IS NULL OR (typeof(logical_model_version_id) = 'integer' AND logical_model_version_id > 0)),
    provider_id INTEGER CHECK (provider_id IS NULL OR (typeof(provider_id) = 'integer' AND provider_id > 0)),
    provider_version_id INTEGER CHECK (provider_version_id IS NULL OR (typeof(provider_version_id) = 'integer' AND provider_version_id > 0)),
    model_id INTEGER CHECK (model_id IS NULL OR (typeof(model_id) = 'integer' AND model_id > 0)),
    model_version_id INTEGER CHECK (model_version_id IS NULL OR (typeof(model_version_id) = 'integer' AND model_version_id > 0)),
    provider_credential_id INTEGER CHECK (provider_credential_id IS NULL OR (typeof(provider_credential_id) = 'integer' AND provider_credential_id > 0)),
    operation TEXT NOT NULL CHECK (operation IN ('GENERATION', 'EMBEDDING', 'RERANK', 'COUNT_TOKENS', 'MODELS_LIST')),
    downstream_protocol TEXT NOT NULL CHECK (downstream_protocol IN ('OPENAI', 'RESPONSES', 'ANTHROPIC', 'GEMINI')),
    upstream_protocol TEXT CHECK (upstream_protocol IS NULL OR upstream_protocol IN ('OPENAI', 'RESPONSES', 'ANTHROPIC', 'GEMINI')),
    stream_mode TEXT NOT NULL CHECK (stream_mode IN ('STREAMING', 'NON_STREAMING', 'UNKNOWN')),
    requested_model_name TEXT CHECK (requested_model_name IS NULL OR length(requested_model_name) BETWEEN 1 AND 1024),
    requested_model_namespace TEXT NOT NULL CHECK (requested_model_namespace IN ('PHYSICAL', 'LOGICAL')),
    requested_model_variant TEXT NOT NULL CHECK (requested_model_variant IN ('BASE', 'SUFFIX')),
    status TEXT NOT NULL CHECK (status IN ('SUCCESS', 'ERROR', 'CANCELLED')),
    terminal_stage TEXT NOT NULL CHECK (terminal_stage IN ('receive', 'authentication', 'parse', 'capability', 'patch', 'transform', 'materialize', 'governance', 'connect', 'upstream_response', 'downstream_send')),
    visibility TEXT NOT NULL CHECK (visibility IN ('not_visible', 'headers_committed', 'body_started', 'unknown')),
    error_code TEXT CHECK (error_code IS NULL OR length(error_code) BETWEEN 1 AND 128),
    received_at INTEGER NOT NULL CHECK (typeof(received_at) = 'integer' AND received_at >= 0),
    persisted_at INTEGER NOT NULL CHECK (typeof(persisted_at) = 'integer' AND persisted_at >= received_at),
    total_duration_ms INTEGER NOT NULL CHECK (typeof(total_duration_ms) = 'integer' AND total_duration_ms >= 0),
    upstream_request_sent_after_ms INTEGER CHECK (upstream_request_sent_after_ms IS NULL OR (typeof(upstream_request_sent_after_ms) = 'integer' AND upstream_request_sent_after_ms BETWEEN 0 AND total_duration_ms)),
    first_response_body_after_ms INTEGER CHECK (first_response_body_after_ms IS NULL OR (typeof(first_response_body_after_ms) = 'integer' AND first_response_body_after_ms BETWEEN 0 AND total_duration_ms)),
    first_token_after_ms INTEGER CHECK (first_token_after_ms IS NULL OR (typeof(first_token_after_ms) = 'integer' AND first_token_after_ms BETWEEN 0 AND total_duration_ms)),
    channel_snapshot_record_id INTEGER CHECK (channel_snapshot_record_id IS NULL OR (typeof(channel_snapshot_record_id) = 'integer' AND channel_snapshot_record_id > 0)),
    UNIQUE (api_key_id, record_id),
    FOREIGN KEY (api_key_id, api_key_version_id) REFERENCES api_key_version(api_key_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (api_key_id, api_key_credential_id) REFERENCES api_key_credential(api_key_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (logical_model_id, logical_model_version_id) REFERENCES logical_model_version(logical_model_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (provider_id, provider_version_id) REFERENCES provider_version(provider_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (provider_id, model_id) REFERENCES model(provider_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (model_id, model_version_id) REFERENCES model_version(model_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (provider_id, provider_credential_id) REFERENCES provider_credential(provider_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK ((logical_model_id IS NULL) = (logical_model_version_id IS NULL)),
    CHECK ((provider_id IS NULL) = (provider_version_id IS NULL)),
    CHECK ((model_id IS NULL) = (model_version_id IS NULL)),
    CHECK (model_id IS NULL OR provider_id IS NOT NULL),
    CHECK (provider_credential_id IS NULL OR provider_id IS NOT NULL),
    CHECK ((upstream_request_sent_after_ms IS NULL) = (upstream_protocol IS NULL)),
    CHECK (first_token_after_ms IS NULL OR first_response_body_after_ms IS NOT NULL),
    UNIQUE (record_id, provider_id, provider_version_id, model_id, model_version_id),
    CHECK (channel_snapshot_record_id IS NULL OR (channel_snapshot_record_id = record_id AND provider_id IS NOT NULL AND model_id IS NOT NULL)),
    CHECK (provider_credential_id IS NULL OR channel_snapshot_record_id IS NOT NULL),
    CHECK (upstream_request_sent_after_ms IS NULL OR channel_snapshot_record_id IS NOT NULL),
    CHECK (operation = 'GENERATION' OR stream_mode = 'NON_STREAMING'),
    CHECK (requested_model_variant <> 'SUFFIX' OR operation = 'GENERATION'),
    FOREIGN KEY (channel_snapshot_record_id) REFERENCES request_channel_api_snapshot(request_record_id) ON DELETE NO ACTION ON UPDATE RESTRICT DEFERRABLE INITIALLY DEFERRED
);

CREATE TABLE request_channel_api_snapshot (
    request_record_id INTEGER NOT NULL CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0) PRIMARY KEY,
    provider_id INTEGER NOT NULL CHECK (typeof(provider_id) = 'integer' AND provider_id > 0),
    provider_version_id INTEGER NOT NULL CHECK (typeof(provider_version_id) = 'integer' AND provider_version_id > 0),
    model_id INTEGER NOT NULL CHECK (typeof(model_id) = 'integer' AND model_id > 0),
    model_version_id INTEGER NOT NULL CHECK (typeof(model_version_id) = 'integer' AND model_version_id > 0),
    channel_type TEXT NOT NULL CHECK (channel_type IN ('OPENAI', 'ANTHROPIC', 'GEMINI', 'VERTEX_AI', 'OPENAI_COMPATIBLE', 'RESPONSES_COMPATIBLE', 'ANTHROPIC_COMPATIBLE', 'GEMINI_COMPATIBLE')),
    api_id TEXT NOT NULL,
    request_contract TEXT NOT NULL,
    rules_version INTEGER NOT NULL CHECK (typeof(rules_version) = 'integer' AND rules_version = 1),
    selection_reason TEXT NOT NULL CHECK (selection_reason IN ('ONLY_LEGAL_API', 'LOWEST_LOSS', 'PROTOCOL_MATCH', 'CHANNEL_DEFAULT')),
    provider_credential_id INTEGER CHECK (provider_credential_id IS NULL OR (typeof(provider_credential_id) = 'integer' AND provider_credential_id > 0)),
    credential_form TEXT CHECK (credential_form IS NULL OR credential_form IN ('API_KEY', 'VERTEX_SERVICE_ACCOUNT')),
    credential_key_prefix TEXT CHECK (credential_key_prefix IS NULL OR length(credential_key_prefix) BETWEEN 1 AND 16),
    credential_key_last4 TEXT CHECK (credential_key_last4 IS NULL OR length(credential_key_last4) BETWEEN 1 AND 4),
    patch_snapshot_schema_version INTEGER CHECK (patch_snapshot_schema_version IS NULL OR (typeof(patch_snapshot_schema_version) = 'integer' AND patch_snapshot_schema_version = 1)),
    patch_snapshot_payload TEXT CHECK (patch_snapshot_payload IS NULL OR (length(CAST(patch_snapshot_payload AS BLOB)) <= 4096 AND CASE WHEN json_valid(patch_snapshot_payload) THEN json_type(patch_snapshot_payload) = 'object' ELSE 0 END)),
    patch_snapshot_sha256 BLOB CHECK (patch_snapshot_sha256 IS NULL OR (typeof(patch_snapshot_sha256) = 'blob' AND length(patch_snapshot_sha256) = 32)),
    actual_upstream_method TEXT CHECK (actual_upstream_method IS NULL OR length(actual_upstream_method) > 0),
    actual_upstream_url TEXT CHECK (actual_upstream_url IS NULL OR length(CAST(actual_upstream_url AS BLOB)) <= 4096),
    actual_upstream_url_truncated BOOLEAN CHECK (actual_upstream_url_truncated IS NULL OR (typeof(actual_upstream_url_truncated) = 'integer' AND actual_upstream_url_truncated IN (0, 1))),
    actual_upstream_url_original_bytes INTEGER CHECK (actual_upstream_url_original_bytes IS NULL OR (typeof(actual_upstream_url_original_bytes) = 'integer' AND actual_upstream_url_original_bytes >= 0)),
    FOREIGN KEY (request_record_id, provider_id, provider_version_id, model_id, model_version_id) REFERENCES request_record(record_id, provider_id, provider_version_id, model_id, model_version_id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (provider_id, provider_version_id, channel_type) REFERENCES provider_version(provider_id, id, channel_type) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (provider_id, provider_credential_id, credential_form) REFERENCES provider_credential(provider_id, id, credential_form) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK ((channel_type = 'OPENAI' AND api_id = 'responses' AND request_contract = 'RESPONSES') OR
        (channel_type = 'OPENAI' AND api_id = 'chat_completions' AND request_contract = 'CHAT_COMPLETIONS') OR
        (channel_type = 'OPENAI' AND api_id = 'embeddings' AND request_contract = 'OPENAI_EMBEDDINGS') OR
        (channel_type = 'ANTHROPIC' AND api_id = 'messages' AND request_contract = 'ANTHROPIC_MESSAGES') OR
        (channel_type = 'GEMINI' AND api_id = 'generate_content' AND request_contract = 'GEMINI_GENERATE_CONTENT') OR
        (channel_type = 'GEMINI' AND api_id = 'count_tokens' AND request_contract = 'GEMINI_COUNT_TOKENS') OR
        (channel_type = 'GEMINI' AND api_id = 'openai_chat' AND request_contract = 'CHAT_COMPLETIONS') OR
        (channel_type = 'GEMINI' AND api_id = 'openai_embeddings' AND request_contract = 'OPENAI_EMBEDDINGS') OR
        (channel_type = 'VERTEX_AI' AND api_id = 'generate_content' AND request_contract = 'GEMINI_GENERATE_CONTENT') OR
        (channel_type = 'VERTEX_AI' AND api_id = 'count_tokens' AND request_contract = 'GEMINI_COUNT_TOKENS') OR
        (channel_type = 'OPENAI_COMPATIBLE' AND api_id = 'chat_completions' AND request_contract = 'CHAT_COMPLETIONS') OR
        (channel_type = 'OPENAI_COMPATIBLE' AND api_id = 'embeddings' AND request_contract = 'OPENAI_EMBEDDINGS') OR
        (channel_type = 'OPENAI_COMPATIBLE' AND api_id = 'rerank' AND request_contract = 'COMPATIBLE_RERANK') OR
        (channel_type = 'RESPONSES_COMPATIBLE' AND api_id = 'responses' AND request_contract = 'RESPONSES') OR
        (channel_type = 'ANTHROPIC_COMPATIBLE' AND api_id = 'messages' AND request_contract = 'ANTHROPIC_MESSAGES') OR
        (channel_type = 'GEMINI_COMPATIBLE' AND api_id = 'generate_content' AND request_contract = 'GEMINI_GENERATE_CONTENT') OR
        (channel_type = 'GEMINI_COMPATIBLE' AND api_id = 'count_tokens' AND request_contract = 'GEMINI_COUNT_TOKENS')),
    CHECK (selection_reason <> 'CHANNEL_DEFAULT' OR ((channel_type = 'OPENAI' AND api_id = 'responses') OR (channel_type = 'ANTHROPIC' AND api_id = 'messages') OR (channel_type = 'GEMINI' AND api_id = 'generate_content') OR (channel_type = 'VERTEX_AI' AND api_id = 'generate_content') OR (channel_type = 'OPENAI_COMPATIBLE' AND api_id = 'chat_completions') OR (channel_type = 'RESPONSES_COMPATIBLE' AND api_id = 'responses') OR (channel_type = 'ANTHROPIC_COMPATIBLE' AND api_id = 'messages') OR (channel_type = 'GEMINI_COMPATIBLE' AND api_id = 'generate_content'))),
    CHECK ((provider_credential_id IS NULL) = (credential_form IS NULL)),
    CHECK ((provider_credential_id IS NULL) = (credential_key_prefix IS NULL)),
    CHECK ((provider_credential_id IS NULL) = (credential_key_last4 IS NULL)),
    CHECK (credential_form IS NULL OR ((channel_type = 'VERTEX_AI' AND credential_form = 'VERTEX_SERVICE_ACCOUNT') OR (channel_type <> 'VERTEX_AI' AND credential_form = 'API_KEY'))),
    CHECK ((patch_snapshot_schema_version IS NULL) = (patch_snapshot_payload IS NULL)),
    CHECK ((patch_snapshot_schema_version IS NULL) = (patch_snapshot_sha256 IS NULL)),
    CHECK (patch_snapshot_payload IS NULL OR request_contract IN ('CHAT_COMPLETIONS', 'RESPONSES', 'ANTHROPIC_MESSAGES', 'GEMINI_GENERATE_CONTENT')),
    CHECK ((actual_upstream_url IS NULL) = (actual_upstream_url_truncated IS NULL)),
    CHECK ((actual_upstream_url IS NULL) = (actual_upstream_url_original_bytes IS NULL)),
    CHECK (actual_upstream_url IS NULL OR actual_upstream_url_original_bytes >= length(CAST(actual_upstream_url AS BLOB)))
);

CREATE INDEX idx_request_record_received_keyset ON request_record(received_at DESC, record_id DESC);

CREATE INDEX idx_request_record_api_key_time ON request_record(api_key_id, received_at DESC, record_id DESC);

CREATE TABLE request_record_detail (
    request_record_id INTEGER PRIMARY KEY CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    evidence_schema_version INTEGER NOT NULL CHECK (typeof(evidence_schema_version) = 'integer' AND evidence_schema_version = 15),
    evidence_content_sha256 BLOB NOT NULL CHECK (typeof(evidence_content_sha256) = 'blob' AND length(evidence_content_sha256) = 32),
    client_ip TEXT CHECK (client_ip IS NULL OR length(client_ip) BETWEEN 1 AND 45),
    downstream_route_id TEXT NOT NULL CHECK (downstream_route_id IN ('OPENAI_CHAT_COMPLETIONS', 'OPENAI_EMBEDDINGS', 'OPENAI_RERANK', 'OPENAI_MODELS', 'RESPONSES_CREATE', 'RESPONSES_MODELS', 'ANTHROPIC_MESSAGES', 'ANTHROPIC_COUNT_TOKENS', 'ANTHROPIC_MODELS', 'GEMINI_GENERATE_CONTENT', 'GEMINI_STREAM_GENERATE_CONTENT', 'GEMINI_EMBED_CONTENT', 'GEMINI_BATCH_EMBED_CONTENT', 'GEMINI_COUNT_TOKENS', 'GEMINI_MODELS')),
    base_requested_model_name TEXT CHECK (base_requested_model_name IS NULL OR length(base_requested_model_name) BETWEEN 1 AND 1024),
    resolved_patch_suffix TEXT CHECK (resolved_patch_suffix IS NULL OR length(resolved_patch_suffix) BETWEEN 1 AND 64),
    upstream_outcome TEXT NOT NULL CHECK (upstream_outcome IN ('NOT_DISPATCHED', 'SUCCEEDED', 'FAILED', 'INDETERMINATE')),
    actual_response_mode TEXT NOT NULL CHECK (actual_response_mode IN ('NOT_FORMED', 'NON_STREAMING', 'STREAMING')),
    upstream_http_status INTEGER CHECK (upstream_http_status IS NULL OR (typeof(upstream_http_status) = 'integer' AND upstream_http_status BETWEEN 100 AND 599)),
    downstream_http_status INTEGER CHECK (downstream_http_status IS NULL OR (typeof(downstream_http_status) = 'integer' AND downstream_http_status BETWEEN 100 AND 599)),
    error_http_status INTEGER CHECK (error_http_status IS NULL OR (typeof(error_http_status) = 'integer' AND error_http_status BETWEEN 100 AND 599)),
    timeout_phase TEXT CHECK (timeout_phase IS NULL OR timeout_phase IN ('connect', 'request_send', 'first_byte', 'response_idle', 'total')),
    retry_after_seconds INTEGER CHECK (retry_after_seconds IS NULL OR (typeof(retry_after_seconds) = 'integer' AND retry_after_seconds >= 0)),
    error_summary TEXT CHECK (error_summary IS NULL OR length(CAST(error_summary AS BLOB)) <= 1024),
    error_summary_truncated BOOLEAN CHECK (error_summary_truncated IS NULL OR (typeof(error_summary_truncated) = 'integer' AND error_summary_truncated IN (0, 1))),
    error_summary_original_bytes INTEGER CHECK (error_summary_original_bytes IS NULL OR (typeof(error_summary_original_bytes) = 'integer' AND error_summary_original_bytes >= 0)),
    upstream_request_sent_at INTEGER CHECK (upstream_request_sent_at IS NULL OR (typeof(upstream_request_sent_at) = 'integer' AND upstream_request_sent_at >= 0)),
    upstream_response_headers_after_ms INTEGER CHECK (upstream_response_headers_after_ms IS NULL OR (typeof(upstream_response_headers_after_ms) = 'integer' AND upstream_response_headers_after_ms >= 0)),
    upstream_first_body_chunk_after_ms INTEGER CHECK (upstream_first_body_chunk_after_ms IS NULL OR (typeof(upstream_first_body_chunk_after_ms) = 'integer' AND upstream_first_body_chunk_after_ms >= 0)),
    max_upstream_response_idle_ms INTEGER CHECK (max_upstream_response_idle_ms IS NULL OR (typeof(max_upstream_response_idle_ms) = 'integer' AND max_upstream_response_idle_ms >= 0)),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    CHECK ((error_summary IS NULL) = (error_summary_truncated IS NULL)),
    CHECK ((error_summary IS NULL) = (error_summary_original_bytes IS NULL)),
    CHECK (error_summary IS NULL OR error_summary_original_bytes >= length(CAST(error_summary AS BLOB)))
);

CREATE TRIGGER trg_request_detail_dispatch_shape
BEFORE INSERT ON request_record_detail
FOR EACH ROW
WHEN NOT EXISTS (
    SELECT 1 FROM request_record AS r
    WHERE r.record_id = NEW.request_record_id
      AND ((r.upstream_request_sent_after_ms IS NULL) = (NEW.upstream_request_sent_at IS NULL))
)
BEGIN
    SELECT RAISE(ABORT, 'request dispatch wall-clock/offset shape mismatch');
END;

CREATE TABLE request_diagnostic (
    request_record_id INTEGER PRIMARY KEY CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    payload_schema_version INTEGER NOT NULL CHECK (typeof(payload_schema_version) = 'integer' AND payload_schema_version = 2),
    timeline_payload TEXT NOT NULL CHECK (length(CAST(timeline_payload AS BLOB)) <= 262144),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE TABLE request_transform_segment_projection (
    request_record_id INTEGER NOT NULL CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    segment TEXT NOT NULL CHECK (segment IN ('REQUEST', 'RESPONSE', 'STREAM_RESPONSE')),
    highest_outcome TEXT NOT NULL CHECK (highest_outcome IN ('EXACT', 'LOSSY', 'FAILED')),
    PRIMARY KEY (request_record_id, segment),
    FOREIGN KEY (request_record_id) REFERENCES request_diagnostic(request_record_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE TABLE request_transform_issue_projection (
    request_record_id INTEGER NOT NULL CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    segment TEXT NOT NULL CHECK (segment IN ('REQUEST', 'RESPONSE', 'STREAM_RESPONSE')),
    issue_ordinal INTEGER NOT NULL CHECK (typeof(issue_ordinal) = 'integer' AND issue_ordinal BETWEEN 1 AND 32),
    outcome TEXT NOT NULL CHECK (outcome IN ('LOSSY', 'FAILED')),
    action TEXT NOT NULL CHECK (length(action) BETWEEN 1 AND 128),
    reason_code TEXT NOT NULL CHECK (length(reason_code) BETWEEN 1 AND 128),
    failure_origin TEXT CHECK (failure_origin IS NULL OR length(failure_origin) BETWEEN 1 AND 128),
    occurrence_count INTEGER NOT NULL CHECK (typeof(occurrence_count) = 'integer' AND occurrence_count > 0),
    PRIMARY KEY (request_record_id, segment, issue_ordinal),
    FOREIGN KEY (request_record_id, segment) REFERENCES request_transform_segment_projection(request_record_id, segment) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE INDEX idx_transform_segment_outcome ON request_transform_segment_projection(segment, highest_outcome, request_record_id);

CREATE INDEX idx_transform_issue_reason ON request_transform_issue_projection(segment, reason_code, action, request_record_id);

CREATE TABLE request_artifact (
    request_record_id INTEGER NOT NULL CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    artifact_kind TEXT NOT NULL CHECK (artifact_kind IN ('DOWNSTREAM_REQUEST', 'UPSTREAM_REQUEST', 'UPSTREAM_RESPONSE', 'DOWNSTREAM_RESPONSE')),
    capture_outcome TEXT NOT NULL CHECK (capture_outcome IN ('COMPLETE', 'PARTIAL', 'FAILED')),
    storage_backend TEXT CHECK (storage_backend IS NULL OR storage_backend IN ('LOCAL', 'S3')),
    object_state TEXT NOT NULL CHECK (object_state IN ('PRESENT', 'NOT_CREATED', 'MISSING', 'CORRUPT')),
    object_state_updated_at INTEGER NOT NULL CHECK (typeof(object_state_updated_at) = 'integer' AND object_state_updated_at >= 0),
    last_verified_at INTEGER CHECK (last_verified_at IS NULL OR (typeof(last_verified_at) = 'integer' AND last_verified_at >= 0)),
    manifest_schema_version INTEGER NOT NULL CHECK (typeof(manifest_schema_version) = 'integer' AND manifest_schema_version = 4),
    manifest_payload TEXT NOT NULL CHECK (length(CAST(manifest_payload AS BLOB)) BETWEEN 1 AND 16384),
    manifest_sha256 BLOB NOT NULL CHECK (typeof(manifest_sha256) = 'blob' AND length(manifest_sha256) = 32),
    CHECK ((capture_outcome IN ('COMPLETE', 'PARTIAL') AND storage_backend IS NOT NULL AND object_state IN ('PRESENT', 'MISSING', 'CORRUPT'))
        OR (capture_outcome = 'FAILED' AND storage_backend IS NULL AND object_state = 'NOT_CREATED' AND last_verified_at IS NULL)),
    PRIMARY KEY (request_record_id, artifact_kind),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE INDEX idx_request_artifact_reconcile ON request_artifact(object_state, request_record_id, artifact_kind);

CREATE INDEX idx_request_artifact_backend ON request_artifact(storage_backend, request_record_id);

CREATE TABLE usage_fact (
    request_record_id INTEGER PRIMARY KEY CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    schema_version INTEGER NOT NULL CHECK (typeof(schema_version) = 'integer' AND schema_version = 1),
    billability INTEGER NOT NULL CHECK (typeof(billability) = 'integer' AND billability IN (0, 1)),
    completeness INTEGER NOT NULL CHECK (typeof(completeness) = 'integer' AND completeness IN (0, 1, 2)),
    finality INTEGER NOT NULL CHECK (typeof(finality) = 'integer' AND finality IN (0, 1)),
    token_uncached_input_quantity INTEGER,
    token_uncached_input_source INTEGER,
    token_cache_write_quantity INTEGER,
    token_cache_write_source INTEGER,
    token_cache_read_quantity INTEGER,
    token_cache_read_source INTEGER,
    token_output_quantity INTEGER,
    token_output_source INTEGER,
    image_input_count_quantity INTEGER,
    image_input_count_source INTEGER,
    image_output_count_quantity INTEGER,
    image_output_count_source INTEGER,
    reasoning_output_tokens_quantity INTEGER,
    reasoning_output_tokens_source INTEGER,
    image_input_tokens_quantity INTEGER,
    image_input_tokens_source INTEGER,
    image_output_tokens_quantity INTEGER,
    image_output_tokens_source INTEGER,
    known_token_lower_bound INTEGER NOT NULL CHECK (typeof(known_token_lower_bound) = 'integer' AND known_token_lower_bound >= 0),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    CHECK ((token_uncached_input_quantity IS NULL AND token_uncached_input_source IS NULL) OR (token_uncached_input_quantity IS NULL AND token_uncached_input_source = 0) OR (typeof(token_uncached_input_quantity) = 'integer' AND token_uncached_input_quantity >= 0 AND token_uncached_input_source IN (1, 2))),
    CHECK ((token_cache_write_quantity IS NULL AND token_cache_write_source IS NULL) OR (token_cache_write_quantity IS NULL AND token_cache_write_source = 0) OR (typeof(token_cache_write_quantity) = 'integer' AND token_cache_write_quantity >= 0 AND token_cache_write_source IN (1, 2))),
    CHECK ((token_cache_read_quantity IS NULL AND token_cache_read_source IS NULL) OR (token_cache_read_quantity IS NULL AND token_cache_read_source = 0) OR (typeof(token_cache_read_quantity) = 'integer' AND token_cache_read_quantity >= 0 AND token_cache_read_source IN (1, 2))),
    CHECK ((token_output_quantity IS NULL AND token_output_source IS NULL) OR (token_output_quantity IS NULL AND token_output_source = 0) OR (typeof(token_output_quantity) = 'integer' AND token_output_quantity >= 0 AND token_output_source IN (1, 2))),
    CHECK ((image_input_count_quantity IS NULL AND image_input_count_source IS NULL) OR (image_input_count_quantity IS NULL AND image_input_count_source = 0) OR (typeof(image_input_count_quantity) = 'integer' AND image_input_count_quantity >= 0 AND image_input_count_source IN (1, 2))),
    CHECK ((image_output_count_quantity IS NULL AND image_output_count_source IS NULL) OR (image_output_count_quantity IS NULL AND image_output_count_source = 0) OR (typeof(image_output_count_quantity) = 'integer' AND image_output_count_quantity >= 0 AND image_output_count_source IN (1, 2))),
    CHECK ((reasoning_output_tokens_quantity IS NULL AND reasoning_output_tokens_source IS NULL) OR (reasoning_output_tokens_quantity IS NULL AND reasoning_output_tokens_source = 0) OR (typeof(reasoning_output_tokens_quantity) = 'integer' AND reasoning_output_tokens_quantity >= 0 AND reasoning_output_tokens_source IN (1, 2))),
    CHECK ((image_input_tokens_quantity IS NULL AND image_input_tokens_source IS NULL) OR (image_input_tokens_quantity IS NULL AND image_input_tokens_source = 0) OR (typeof(image_input_tokens_quantity) = 'integer' AND image_input_tokens_quantity >= 0 AND image_input_tokens_source IN (1, 2))),
    CHECK ((image_output_tokens_quantity IS NULL AND image_output_tokens_source IS NULL) OR (image_output_tokens_quantity IS NULL AND image_output_tokens_source = 0) OR (typeof(image_output_tokens_quantity) = 'integer' AND image_output_tokens_quantity >= 0 AND image_output_tokens_source IN (1, 2))),
    CHECK (known_token_lower_bound = COALESCE(token_uncached_input_quantity, 0) + COALESCE(token_cache_write_quantity, 0) + COALESCE(token_cache_read_quantity, 0) + COALESCE(token_output_quantity, 0))
);

CREATE INDEX idx_usage_fact_known_token_lower_bound
ON usage_fact(known_token_lower_bound, request_record_id);

CREATE TABLE cost_fact (
    request_record_id INTEGER PRIMARY KEY CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    fact_schema_version INTEGER NOT NULL CHECK (typeof(fact_schema_version) = 'integer' AND fact_schema_version = 3),
    detail_schema_version INTEGER NOT NULL CHECK (typeof(detail_schema_version) = 'integer' AND detail_schema_version = 2),
    pricing_schema_version INTEGER CHECK (pricing_schema_version IS NULL OR (typeof(pricing_schema_version) = 'integer' AND pricing_schema_version > 0)),
    pricing_engine_version INTEGER NOT NULL CHECK (typeof(pricing_engine_version) = 'integer' AND pricing_engine_version = 3),
    billing_mode TEXT NOT NULL CHECK (billing_mode IN ('FREE', 'METERED')),
    non_billable_reason TEXT CHECK (non_billable_reason IS NULL OR non_billable_reason IN ('MODEL_FREE', 'COUNT_TOKENS')),
    rating_status TEXT NOT NULL CHECK (rating_status IN ('RATED', 'PARTIALLY_RATED', 'UNRATED', 'NOT_BILLABLE', 'RATING_FAILED')),
    context_state TEXT CHECK (context_state IS NULL OR context_state IN ('RESOLVED', 'MISSING_BINDING', 'MISSING_EFFECTIVE_VERSION', 'RESOLUTION_FAILED')),
    pricing_at INTEGER CHECK (pricing_at IS NULL OR (typeof(pricing_at) = 'integer' AND pricing_at >= 0)),
    rate_card_id INTEGER CHECK (rate_card_id IS NULL OR (typeof(rate_card_id) = 'integer' AND rate_card_id > 0)),
    rate_card_version_id INTEGER CHECK (rate_card_version_id IS NULL OR (typeof(rate_card_version_id) = 'integer' AND rate_card_version_id > 0)),
    selected_price_profile TEXT CHECK (selected_price_profile IS NULL OR selected_price_profile IN ('STANDARD', 'PERIODIC_ALTERNATE')),
    pricing_adjustment_id INTEGER CHECK (pricing_adjustment_id IS NULL OR (typeof(pricing_adjustment_id) = 'integer' AND pricing_adjustment_id > 0)),
    currency_code TEXT CHECK (currency_code IS NULL OR currency_code IN ('CNY', 'USD', 'JPY', 'EUR', 'GBP')),
    calculated_amount_picos INTEGER CHECK (calculated_amount_picos IS NULL OR (typeof(calculated_amount_picos) = 'integer' AND calculated_amount_picos >= 0)),
    known_subtotal_amount_picos INTEGER CHECK (known_subtotal_amount_picos IS NULL OR (typeof(known_subtotal_amount_picos) = 'integer' AND known_subtotal_amount_picos >= 0)),
    input_fingerprint BLOB NOT NULL CHECK (typeof(input_fingerprint) = 'blob' AND length(input_fingerprint) = 32),
    detail_sha256 BLOB NOT NULL CHECK (typeof(detail_sha256) = 'blob' AND length(detail_sha256) = 32),
    detail_payload TEXT NOT NULL CHECK (length(CAST(detail_payload AS BLOB)) <= 65536),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (rate_card_id, rate_card_version_id) REFERENCES rate_card_version(rate_card_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (pricing_adjustment_id) REFERENCES pricing_adjustment(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK (
        (rating_status = 'RATED' AND calculated_amount_picos IS NOT NULL AND known_subtotal_amount_picos IS NULL) OR
        (rating_status = 'PARTIALLY_RATED' AND calculated_amount_picos IS NULL AND known_subtotal_amount_picos IS NOT NULL) OR
        (rating_status IN ('UNRATED', 'NOT_BILLABLE') AND calculated_amount_picos IS NULL AND known_subtotal_amount_picos IS NULL) OR
        (rating_status = 'RATING_FAILED' AND calculated_amount_picos IS NULL)
    ),
    CHECK (
        (rating_status = 'NOT_BILLABLE'
            AND ((billing_mode = 'FREE' AND non_billable_reason = 'MODEL_FREE')
                OR (billing_mode = 'METERED' AND non_billable_reason = 'COUNT_TOKENS'))
            AND pricing_at IS NULL AND context_state IS NULL
            AND pricing_schema_version IS NULL AND rate_card_id IS NULL AND rate_card_version_id IS NULL
            AND selected_price_profile IS NULL AND pricing_adjustment_id IS NULL AND currency_code IS NULL)
        OR
        (rating_status <> 'NOT_BILLABLE' AND billing_mode = 'METERED' AND non_billable_reason IS NULL
            AND pricing_at IS NOT NULL AND context_state IS NOT NULL)
    ),
    CHECK (
        context_state IS NULL OR
        (context_state = 'RESOLVED' AND rate_card_id IS NOT NULL AND rate_card_version_id IS NOT NULL
            AND pricing_schema_version IS NOT NULL AND selected_price_profile IS NOT NULL AND currency_code IS NOT NULL) OR
        (context_state = 'MISSING_BINDING' AND rate_card_id IS NULL AND rate_card_version_id IS NULL
            AND pricing_schema_version IS NULL AND selected_price_profile IS NULL AND pricing_adjustment_id IS NULL AND currency_code IS NULL) OR
        (context_state = 'MISSING_EFFECTIVE_VERSION' AND rate_card_id IS NOT NULL AND rate_card_version_id IS NULL
            AND pricing_schema_version IS NULL AND selected_price_profile IS NULL AND pricing_adjustment_id IS NULL AND currency_code IS NULL) OR
        (context_state = 'RESOLUTION_FAILED' AND rate_card_version_id IS NULL AND pricing_schema_version IS NULL
            AND selected_price_profile IS NULL AND pricing_adjustment_id IS NULL AND currency_code IS NULL)
    ),
    CHECK (rating_status NOT IN ('RATED', 'PARTIALLY_RATED') OR context_state = 'RESOLVED')
);

CREATE TRIGGER trg_cost_fact_pricing_at_matches_dispatch
BEFORE INSERT ON cost_fact
WHEN NEW.pricing_at IS NOT NULL AND NEW.pricing_at IS NOT (
    SELECT upstream_request_sent_at
    FROM request_record_detail
    WHERE request_record_id = NEW.request_record_id
)
BEGIN
    SELECT RAISE(ABORT, 'CostFact pricing_at must equal dispatch time');
END;

CREATE TABLE cost_analysis_request_projection (
    request_record_id INTEGER PRIMARY KEY CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    projection_epoch INTEGER NOT NULL CHECK (typeof(projection_epoch) = 'integer' AND projection_epoch > 0),
    source_presence_mask INTEGER NOT NULL CHECK (typeof(source_presence_mask) = 'integer' AND source_presence_mask BETWEEN 0 AND 3),
    source_fingerprint BLOB NOT NULL CHECK (typeof(source_fingerprint) = 'blob' AND length(source_fingerprint) = 32),
    source_changed_at INTEGER NOT NULL CHECK (typeof(source_changed_at) = 'integer' AND source_changed_at >= 0),
    projected_at INTEGER NOT NULL CHECK (typeof(projected_at) = 'integer' AND projected_at >= source_changed_at),
    cost_event_at INTEGER NOT NULL CHECK (typeof(cost_event_at) = 'integer' AND cost_event_at >= 0),
    api_key_id INTEGER NOT NULL CHECK (typeof(api_key_id) = 'integer' AND api_key_id > 0),
    provider_id INTEGER CHECK (provider_id IS NULL OR (typeof(provider_id) = 'integer' AND provider_id > 0)),
    model_id INTEGER CHECK (model_id IS NULL OR (typeof(model_id) = 'integer' AND model_id > 0)),
    logical_model_id INTEGER CHECK (logical_model_id IS NULL OR (typeof(logical_model_id) = 'integer' AND logical_model_id > 0)),
    requested_model_namespace TEXT NOT NULL CHECK (requested_model_namespace IN ('PHYSICAL', 'LOGICAL')),
    requested_model_variant TEXT NOT NULL CHECK (requested_model_variant IN ('BASE', 'SUFFIX')),
    downstream_protocol TEXT NOT NULL CHECK (downstream_protocol IN ('OPENAI', 'RESPONSES', 'ANTHROPIC', 'GEMINI')),
    upstream_protocol TEXT CHECK (upstream_protocol IS NULL OR upstream_protocol IN ('OPENAI', 'RESPONSES', 'ANTHROPIC', 'GEMINI')),
    model_kind TEXT CHECK (model_kind IS NULL OR model_kind IN ('CHAT', 'EMBEDDING', 'RERANK')),
    request_status TEXT NOT NULL CHECK (request_status IN ('SUCCESS', 'ERROR', 'CANCELLED')),
    upstream_dispatched BOOLEAN NOT NULL CHECK (typeof(upstream_dispatched) = 'integer' AND upstream_dispatched IN (0, 1)),
    usage_billability INTEGER CHECK (usage_billability IS NULL OR (typeof(usage_billability) = 'integer' AND usage_billability IN (0, 1))),
    usage_completeness INTEGER CHECK (usage_completeness IS NULL OR (typeof(usage_completeness) = 'integer' AND usage_completeness IN (0, 1, 2))),
    usage_finality INTEGER CHECK (usage_finality IS NULL OR (typeof(usage_finality) = 'integer' AND usage_finality IN (0, 1))),
    rating_status TEXT CHECK (rating_status IS NULL OR rating_status IN ('RATED', 'PARTIALLY_RATED', 'UNRATED', 'NOT_BILLABLE', 'RATING_FAILED')),
    local_currency_code TEXT CHECK (local_currency_code IS NULL OR local_currency_code IN ('CNY', 'USD', 'JPY', 'EUR', 'GBP')),
    channel_type TEXT CHECK (channel_type IS NULL OR channel_type IN ('OPENAI', 'ANTHROPIC', 'GEMINI', 'VERTEX_AI', 'OPENAI_COMPATIBLE', 'RESPONSES_COMPATIBLE', 'ANTHROPIC_COMPATIBLE', 'GEMINI_COMPATIBLE')),
    api_id TEXT CHECK (api_id IS NULL OR api_id IN ('responses', 'chat_completions', 'embeddings', 'messages', 'generate_content', 'count_tokens', 'openai_chat', 'openai_embeddings', 'rerank')),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    CHECK ((usage_billability IS NULL) = (usage_completeness IS NULL)),
    CHECK ((usage_billability IS NULL) = (usage_finality IS NULL)),
    CHECK (rating_status IS NOT NULL OR local_currency_code IS NULL),
    CHECK (rating_status NOT IN ('RATED', 'PARTIALLY_RATED') OR local_currency_code IS NOT NULL),
    CHECK (api_id IS NULL OR channel_type IS NOT NULL)
);

CREATE INDEX idx_cost_analysis_request_time ON cost_analysis_request_projection(projection_epoch, cost_event_at DESC, request_record_id DESC);

CREATE INDEX idx_cost_analysis_request_api_key ON cost_analysis_request_projection(projection_epoch, api_key_id, cost_event_at DESC, request_record_id DESC);

CREATE INDEX idx_cost_analysis_request_provider ON cost_analysis_request_projection(projection_epoch, provider_id, cost_event_at DESC, request_record_id DESC);

CREATE TABLE cost_analysis_measure_projection (
    request_record_id INTEGER PRIMARY KEY CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    token_uncached_input_quantity INTEGER,
    token_uncached_input_source INTEGER,
    token_cache_write_quantity INTEGER,
    token_cache_write_source INTEGER,
    token_cache_read_quantity INTEGER,
    token_cache_read_source INTEGER,
    token_output_quantity INTEGER,
    token_output_source INTEGER,
    image_input_count_quantity INTEGER,
    image_input_count_source INTEGER,
    image_output_count_quantity INTEGER,
    image_output_count_source INTEGER,
    reasoning_output_tokens_quantity INTEGER,
    reasoning_output_tokens_source INTEGER,
    image_input_tokens_quantity INTEGER,
    image_input_tokens_source INTEGER,
    image_output_tokens_quantity INTEGER,
    image_output_tokens_source INTEGER,
    calculated_amount_picos INTEGER CHECK (calculated_amount_picos IS NULL OR (typeof(calculated_amount_picos) = 'integer' AND calculated_amount_picos >= 0)),
    known_subtotal_amount_picos INTEGER CHECK (known_subtotal_amount_picos IS NULL OR (typeof(known_subtotal_amount_picos) = 'integer' AND known_subtotal_amount_picos >= 0)),
    detail_schema_version INTEGER NOT NULL CHECK (typeof(detail_schema_version) = 'integer' AND detail_schema_version > 0),
    detail_sha256 BLOB NOT NULL CHECK (typeof(detail_sha256) = 'blob' AND length(detail_sha256) = 32),
    detail_payload TEXT NOT NULL CHECK (length(CAST(detail_payload AS BLOB)) <= 32768),
    usd_coverage TEXT
        CHECK (usd_coverage IS NULL OR usd_coverage IN ('COMPLETE', 'PARTIAL')),
    usd_amount_picos INTEGER
        CHECK (usd_amount_picos IS NULL OR (typeof(usd_amount_picos) = 'integer' AND usd_amount_picos >= 0)),
    usd_capture_source TEXT
        CHECK (usd_capture_source IS NULL OR usd_capture_source IN ('REALTIME', 'HISTORICAL_BACKFILL')),
    FOREIGN KEY (request_record_id) REFERENCES cost_analysis_request_projection(request_record_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    CHECK ((token_uncached_input_quantity IS NULL AND token_uncached_input_source IS NULL) OR (token_uncached_input_quantity IS NULL AND token_uncached_input_source = 0) OR (typeof(token_uncached_input_quantity) = 'integer' AND token_uncached_input_quantity >= 0 AND token_uncached_input_source IN (1, 2))),
    CHECK ((token_cache_write_quantity IS NULL AND token_cache_write_source IS NULL) OR (token_cache_write_quantity IS NULL AND token_cache_write_source = 0) OR (typeof(token_cache_write_quantity) = 'integer' AND token_cache_write_quantity >= 0 AND token_cache_write_source IN (1, 2))),
    CHECK ((token_cache_read_quantity IS NULL AND token_cache_read_source IS NULL) OR (token_cache_read_quantity IS NULL AND token_cache_read_source = 0) OR (typeof(token_cache_read_quantity) = 'integer' AND token_cache_read_quantity >= 0 AND token_cache_read_source IN (1, 2))),
    CHECK ((token_output_quantity IS NULL AND token_output_source IS NULL) OR (token_output_quantity IS NULL AND token_output_source = 0) OR (typeof(token_output_quantity) = 'integer' AND token_output_quantity >= 0 AND token_output_source IN (1, 2))),
    CHECK ((image_input_count_quantity IS NULL AND image_input_count_source IS NULL) OR (image_input_count_quantity IS NULL AND image_input_count_source = 0) OR (typeof(image_input_count_quantity) = 'integer' AND image_input_count_quantity >= 0 AND image_input_count_source IN (1, 2))),
    CHECK ((image_output_count_quantity IS NULL AND image_output_count_source IS NULL) OR (image_output_count_quantity IS NULL AND image_output_count_source = 0) OR (typeof(image_output_count_quantity) = 'integer' AND image_output_count_quantity >= 0 AND image_output_count_source IN (1, 2))),
    CHECK ((reasoning_output_tokens_quantity IS NULL AND reasoning_output_tokens_source IS NULL) OR (reasoning_output_tokens_quantity IS NULL AND reasoning_output_tokens_source = 0) OR (typeof(reasoning_output_tokens_quantity) = 'integer' AND reasoning_output_tokens_quantity >= 0 AND reasoning_output_tokens_source IN (1, 2))),
    CHECK ((image_input_tokens_quantity IS NULL AND image_input_tokens_source IS NULL) OR (image_input_tokens_quantity IS NULL AND image_input_tokens_source = 0) OR (typeof(image_input_tokens_quantity) = 'integer' AND image_input_tokens_quantity >= 0 AND image_input_tokens_source IN (1, 2))),
    CHECK ((image_output_tokens_quantity IS NULL AND image_output_tokens_source IS NULL) OR (image_output_tokens_quantity IS NULL AND image_output_tokens_source = 0) OR (typeof(image_output_tokens_quantity) = 'integer' AND image_output_tokens_quantity >= 0 AND image_output_tokens_source IN (1, 2)))
);

CREATE TABLE cost_analysis_projection_state (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id = 1),
    active_epoch INTEGER NOT NULL CHECK (typeof(active_epoch) = 'integer' AND active_epoch > 0),
    mode TEXT NOT NULL CHECK (mode IN ('READY', 'REBUILDING', 'REBUILD_FAILED')),
    health TEXT NOT NULL CHECK (health IN ('HEALTHY', 'DEGRADED')),
    rolling_audit_cursor_request_record_id INTEGER CHECK (rolling_audit_cursor_request_record_id IS NULL OR (typeof(rolling_audit_cursor_request_record_id) = 'integer' AND rolling_audit_cursor_request_record_id > 0)),
    source_watermark_at INTEGER CHECK (source_watermark_at IS NULL OR (typeof(source_watermark_at) = 'integer' AND source_watermark_at >= 0)),
    projected_watermark_at INTEGER CHECK (projected_watermark_at IS NULL OR (typeof(projected_watermark_at) = 'integer' AND projected_watermark_at >= 0)),
    last_success_at INTEGER CHECK (last_success_at IS NULL OR (typeof(last_success_at) = 'integer' AND last_success_at >= 0)),
    last_reconciliation_at INTEGER CHECK (last_reconciliation_at IS NULL OR (typeof(last_reconciliation_at) = 'integer' AND last_reconciliation_at >= 0)),
    last_rebuild_started_at INTEGER CHECK (last_rebuild_started_at IS NULL OR (typeof(last_rebuild_started_at) = 'integer' AND last_rebuild_started_at >= 0)),
    last_rebuild_completed_at INTEGER CHECK (last_rebuild_completed_at IS NULL OR (typeof(last_rebuild_completed_at) = 'integer' AND last_rebuild_completed_at >= 0)),
    last_observed_pending INTEGER NOT NULL CHECK (typeof(last_observed_pending) = 'integer' AND last_observed_pending >= 0),
    last_observed_scanned INTEGER NOT NULL CHECK (typeof(last_observed_scanned) = 'integer' AND last_observed_scanned >= 0),
    last_observed_repaired INTEGER NOT NULL CHECK (typeof(last_observed_repaired) = 'integer' AND last_observed_repaired >= 0),
    last_observed_failed INTEGER NOT NULL CHECK (typeof(last_observed_failed) = 'integer' AND last_observed_failed >= 0),
    consecutive_failures INTEGER NOT NULL CHECK (typeof(consecutive_failures) = 'integer' AND consecutive_failures >= 0),
    last_safe_error_code TEXT CHECK (last_safe_error_code IS NULL OR length(last_safe_error_code) BETWEEN 1 AND 64),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= 0),
    CHECK (mode = 'READY' OR health = 'DEGRADED')
);

CREATE TABLE credit_account (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    api_key_id INTEGER NOT NULL UNIQUE CHECK (typeof(api_key_id) = 'integer' AND api_key_id > 0),
    currency_code TEXT NOT NULL CHECK (currency_code IN ('CNY', 'USD')),
    status TEXT NOT NULL CHECK (status IN ('OPEN', 'CLOSED')),
    revision INTEGER NOT NULL CHECK (typeof(revision) = 'integer' AND revision >= 0),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= created_at),
    closed_at INTEGER CHECK (closed_at IS NULL OR (typeof(closed_at) = 'integer' AND closed_at >= created_at)),
    UNIQUE (id, currency_code),
    UNIQUE (api_key_id, id),
    FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK ((status = 'OPEN' AND closed_at IS NULL) OR (status = 'CLOSED' AND closed_at IS NOT NULL))
);

CREATE TABLE credit_balance_projection (
    credit_account_id INTEGER PRIMARY KEY CHECK (typeof(credit_account_id) = 'integer' AND credit_account_id > 0),
    revision INTEGER NOT NULL CHECK (typeof(revision) = 'integer' AND revision >= 0),
    available_amount_picos INTEGER NOT NULL CHECK (typeof(available_amount_picos) = 'integer'),
    consumed_amount_picos INTEGER NOT NULL CHECK (typeof(consumed_amount_picos) = 'integer' AND consumed_amount_picos >= 0),
    unknown_exposure_count INTEGER NOT NULL CHECK (typeof(unknown_exposure_count) = 'integer' AND unknown_exposure_count >= 0),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= 0),
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE TABLE credit_transaction (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    credit_account_id INTEGER NOT NULL CHECK (typeof(credit_account_id) = 'integer' AND credit_account_id > 0),
    kind TEXT NOT NULL CHECK (kind IN ('OPENING_GRANT', 'PERIODIC_GRANT', 'MANUAL_ADD', 'MANUAL_DEDUCT', 'MANUAL_SET', 'COST_DEBIT')),
    amount_picos INTEGER NOT NULL CHECK (typeof(amount_picos) = 'integer' AND amount_picos <> 0),
    manager_operation_id TEXT,
    request_record_id INTEGER CHECK (request_record_id IS NULL OR (typeof(request_record_id) = 'integer' AND request_record_id > 0)),
    replenishment_cycle_id INTEGER CHECK (replenishment_cycle_id IS NULL OR (typeof(replenishment_cycle_id) = 'integer' AND replenishment_cycle_id > 0)),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (credit_account_id, manager_operation_id) REFERENCES credit_adjustment_receipt(credit_account_id, operation_id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (credit_account_id, request_record_id) REFERENCES credit_settlement(credit_account_id, request_record_id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (credit_account_id, replenishment_cycle_id) REFERENCES credit_replenishment_cycle(credit_account_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK (
        (kind = 'OPENING_GRANT' AND amount_picos > 0 AND manager_operation_id IS NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR
        (kind = 'PERIODIC_GRANT' AND amount_picos > 0 AND manager_operation_id IS NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NOT NULL) OR
        (kind IN ('MANUAL_ADD', 'MANUAL_DEDUCT', 'MANUAL_SET') AND manager_operation_id IS NOT NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL
            AND ((kind = 'MANUAL_ADD' AND amount_picos > 0) OR (kind = 'MANUAL_DEDUCT' AND amount_picos < 0) OR kind = 'MANUAL_SET')) OR
        (kind = 'COST_DEBIT' AND amount_picos < 0 AND manager_operation_id IS NULL AND request_record_id IS NOT NULL AND replenishment_cycle_id IS NULL)
    )
);

CREATE UNIQUE INDEX uq_credit_opening_grant ON credit_transaction(credit_account_id) WHERE kind = 'OPENING_GRANT';

CREATE UNIQUE INDEX uq_credit_manager_source ON credit_transaction(manager_operation_id) WHERE manager_operation_id IS NOT NULL;

CREATE UNIQUE INDEX uq_credit_request_source ON credit_transaction(request_record_id) WHERE request_record_id IS NOT NULL;

CREATE UNIQUE INDEX uq_credit_cycle_source ON credit_transaction(replenishment_cycle_id) WHERE replenishment_cycle_id IS NOT NULL;

CREATE INDEX idx_credit_transaction_account_time ON credit_transaction(credit_account_id, created_at, id);

CREATE TABLE credit_adjustment_receipt (
    operation_id TEXT PRIMARY KEY CHECK (
        length(operation_id) = 36
        AND operation_id = lower(operation_id)
        AND substr(operation_id, 9, 1) = '-'
        AND substr(operation_id, 14, 1) = '-'
        AND substr(operation_id, 19, 1) = '-'
        AND substr(operation_id, 24, 1) = '-'
        AND length(replace(operation_id, '-', '')) = 32
        AND operation_id NOT GLOB '*[^0-9a-f-]*'
    ),
    credit_account_id INTEGER NOT NULL CHECK (typeof(credit_account_id) = 'integer' AND credit_account_id > 0),
    operation TEXT NOT NULL CHECK (operation IN ('ADD', 'DEDUCT', 'SET_TO')),
    requested_amount_picos INTEGER NOT NULL CHECK (typeof(requested_amount_picos) = 'integer' AND requested_amount_picos >= 0 AND requested_amount_picos % 1000000 = 0),
    applied_delta_picos INTEGER NOT NULL CHECK (typeof(applied_delta_picos) = 'integer'),
    resulting_available_amount_picos INTEGER NOT NULL CHECK (typeof(resulting_available_amount_picos) = 'integer'),
    balance_revision INTEGER NOT NULL CHECK (typeof(balance_revision) = 'integer' AND balance_revision >= 0),
    reason TEXT NOT NULL CHECK (reason = trim(reason) AND length(reason) BETWEEN 1 AND 500),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    UNIQUE (credit_account_id, operation_id),
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK ((operation IN ('ADD', 'DEDUCT') AND requested_amount_picos > 0) OR operation = 'SET_TO'),
    CHECK (
        (operation = 'ADD' AND applied_delta_picos = requested_amount_picos) OR
        (operation = 'DEDUCT' AND applied_delta_picos = -requested_amount_picos) OR
        (operation = 'SET_TO' AND resulting_available_amount_picos = requested_amount_picos)
    )
);

CREATE TABLE credit_settlement (
    request_record_id INTEGER PRIMARY KEY CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    schema_version INTEGER NOT NULL CHECK (typeof(schema_version) = 'integer' AND schema_version = 1),
    api_key_id INTEGER NOT NULL CHECK (typeof(api_key_id) = 'integer' AND api_key_id > 0),
    credit_account_id INTEGER NOT NULL CHECK (typeof(credit_account_id) = 'integer' AND credit_account_id > 0),
    fx_rate_fact_id INTEGER NOT NULL CHECK (typeof(fx_rate_fact_id) = 'integer' AND fx_rate_fact_id > 0),
    status TEXT NOT NULL CHECK (status IN ('SETTLED', 'PARTIALLY_SETTLED', 'UNSETTLED')),
    account_currency_code TEXT NOT NULL CHECK (account_currency_code IN ('CNY', 'USD')),
    converted_amount_picos INTEGER CHECK (converted_amount_picos IS NULL OR (typeof(converted_amount_picos) = 'integer' AND converted_amount_picos >= 0)),
    failure_reason TEXT CHECK (failure_reason IS NULL OR failure_reason IN ('UNRATED', 'RATING_FAILED', 'FX_CONVERSION_OVERFLOW')),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    UNIQUE (credit_account_id, request_record_id),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (request_record_id) REFERENCES cost_fact(request_record_id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (api_key_id, request_record_id) REFERENCES request_record(api_key_id, record_id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (api_key_id, credit_account_id) REFERENCES credit_account(api_key_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (credit_account_id, account_currency_code) REFERENCES credit_account(id, currency_code) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (fx_rate_fact_id) REFERENCES fx_rate_fact(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK ((status IN ('SETTLED', 'PARTIALLY_SETTLED') AND converted_amount_picos IS NOT NULL AND failure_reason IS NULL)
        OR (status = 'UNSETTLED' AND converted_amount_picos IS NULL AND failure_reason IS NOT NULL))
);

CREATE TRIGGER trg_credit_settlement_matches_cost_fx
BEFORE INSERT ON credit_settlement
WHEN NOT EXISTS (
    SELECT 1
    FROM cost_fact AS cost
    JOIN fx_rate_fact AS fx ON fx.id = NEW.fx_rate_fact_id
    WHERE cost.request_record_id = NEW.request_record_id
      AND cost.billing_mode = 'METERED'
      AND cost.rating_status <> 'NOT_BILLABLE'
      AND cost.pricing_at IS NOT NULL
      AND fx.effective_at <= cost.pricing_at
      AND NEW.created_at >= cost.created_at
      AND (
          cost.currency_code IS NULL
          OR cost.currency_code = NEW.account_currency_code
          OR (fx.base_currency = cost.currency_code AND fx.quote_currency = NEW.account_currency_code)
      )
      AND (
          (cost.rating_status = 'RATED' AND (
              (NEW.status = 'SETTLED'
                  AND (cost.currency_code <> NEW.account_currency_code
                      OR NEW.converted_amount_picos = cost.calculated_amount_picos))
              OR (NEW.status = 'UNSETTLED'
                  AND NEW.failure_reason = 'FX_CONVERSION_OVERFLOW'
                  AND cost.currency_code <> NEW.account_currency_code)
          ))
          OR (cost.rating_status = 'PARTIALLY_RATED' AND (
              (NEW.status = 'PARTIALLY_SETTLED'
                  AND (cost.currency_code <> NEW.account_currency_code
                      OR NEW.converted_amount_picos = cost.known_subtotal_amount_picos))
              OR (NEW.status = 'UNSETTLED'
                  AND NEW.failure_reason = 'FX_CONVERSION_OVERFLOW'
                  AND cost.currency_code <> NEW.account_currency_code)
          ))
          OR (cost.rating_status = 'UNRATED'
              AND NEW.status = 'UNSETTLED' AND NEW.failure_reason = 'UNRATED')
          OR (cost.rating_status = 'RATING_FAILED'
              AND NEW.status = 'UNSETTLED' AND NEW.failure_reason = 'RATING_FAILED')
      )
)
BEGIN
    SELECT RAISE(ABORT, 'CreditSettlement must match its CostFact and frozen FxRateFact');
END;

CREATE TRIGGER trg_credit_cost_debit_matches_settlement
BEFORE INSERT ON credit_transaction
WHEN NEW.kind = 'COST_DEBIT' AND NOT EXISTS (
    SELECT 1
    FROM credit_settlement AS settlement
    WHERE settlement.request_record_id = NEW.request_record_id
      AND settlement.credit_account_id = NEW.credit_account_id
      AND settlement.converted_amount_picos > 0
      AND NEW.amount_picos = -settlement.converted_amount_picos
)
BEGIN
    SELECT RAISE(ABORT, 'COST_DEBIT must equal its positive CreditSettlement amount');
END;

CREATE TABLE credit_replenishment_plan (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    credit_account_id INTEGER NOT NULL UNIQUE CHECK (typeof(credit_account_id) = 'integer' AND credit_account_id > 0),
    revision INTEGER NOT NULL CHECK (typeof(revision) = 'integer' AND revision >= 0),
    enabled BOOLEAN NOT NULL CHECK (typeof(enabled) = 'integer' AND enabled IN (0, 1)),
    next_scheduled_at INTEGER CHECK (next_scheduled_at IS NULL OR (typeof(next_scheduled_at) = 'integer' AND next_scheduled_at >= 0)),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= created_at),
    UNIQUE (credit_account_id, id),
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK ((enabled = 1) = (next_scheduled_at IS NOT NULL))
);

CREATE INDEX idx_replenishment_plan_schedule ON credit_replenishment_plan(enabled, next_scheduled_at, id);

CREATE TABLE credit_replenishment_plan_version (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    plan_id INTEGER NOT NULL CHECK (typeof(plan_id) = 'integer' AND plan_id > 0),
    version_no INTEGER NOT NULL CHECK (typeof(version_no) = 'integer' AND version_no > 0),
    schema_version INTEGER NOT NULL CHECK (typeof(schema_version) = 'integer' AND schema_version = 1),
    mode TEXT NOT NULL CHECK (mode IN ('FIXED_GRANT', 'TOP_UP_TO')),
    amount_picos INTEGER NOT NULL CHECK (typeof(amount_picos) = 'integer' AND amount_picos > 0 AND amount_picos % 1000000 = 0),
    cap_amount_picos INTEGER CHECK (cap_amount_picos IS NULL OR (typeof(cap_amount_picos) = 'integer' AND cap_amount_picos > 0 AND cap_amount_picos % 1000000 = 0)),
    interval_kind TEXT NOT NULL CHECK (interval_kind IN ('DAILY', 'WEEKLY', 'MONTHLY')),
    timezone TEXT NOT NULL CHECK (length(timezone) BETWEEN 1 AND 255),
    effective_from INTEGER NOT NULL CHECK (typeof(effective_from) = 'integer' AND effective_from >= 0),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    UNIQUE (plan_id, version_no),
    UNIQUE (plan_id, id),
    FOREIGN KEY (plan_id) REFERENCES credit_replenishment_plan(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK ((mode = 'FIXED_GRANT' AND cap_amount_picos IS NOT NULL AND cap_amount_picos >= amount_picos)
        OR (mode = 'TOP_UP_TO' AND cap_amount_picos IS NULL))
);

CREATE INDEX idx_replenishment_plan_version_effective
    ON credit_replenishment_plan_version(plan_id, effective_from DESC, version_no DESC);

CREATE TABLE credit_replenishment_cycle (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    credit_account_id INTEGER NOT NULL CHECK (typeof(credit_account_id) = 'integer' AND credit_account_id > 0),
    plan_id INTEGER NOT NULL CHECK (typeof(plan_id) = 'integer' AND plan_id > 0),
    plan_version_id INTEGER NOT NULL CHECK (typeof(plan_version_id) = 'integer' AND plan_version_id > 0),
    local_cycle_key TEXT NOT NULL CHECK (
        local_cycle_key GLOB 'DAILY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'
        OR local_cycle_key GLOB 'WEEKLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'
        OR local_cycle_key GLOB 'MONTHLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'
    ),
    scheduled_at INTEGER NOT NULL CHECK (typeof(scheduled_at) = 'integer' AND scheduled_at >= 0),
    balance_before_picos INTEGER NOT NULL CHECK (typeof(balance_before_picos) = 'integer'),
    granted_amount_picos INTEGER NOT NULL CHECK (typeof(granted_amount_picos) = 'integer' AND granted_amount_picos >= 0),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= scheduled_at),
    UNIQUE (plan_id, local_cycle_key),
    UNIQUE (credit_account_id, id),
    FOREIGN KEY (credit_account_id, plan_id) REFERENCES credit_replenishment_plan(credit_account_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (plan_id, plan_version_id) REFERENCES credit_replenishment_plan_version(plan_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE TRIGGER trg_credit_replenishment_cycle_contract
BEFORE INSERT ON credit_replenishment_cycle
WHEN
    NEW.plan_version_id IS NOT (
        SELECT version.id
        FROM credit_replenishment_plan_version AS version
        WHERE version.plan_id = NEW.plan_id
          AND version.effective_from <= NEW.scheduled_at
        ORDER BY version.effective_from DESC, version.version_no DESC
        LIMIT 1
    )
    OR substr(NEW.local_cycle_key, 1, instr(NEW.local_cycle_key, ':') - 1) IS NOT (
        SELECT interval_kind FROM credit_replenishment_plan_version
        WHERE id = NEW.plan_version_id
    )
    OR NOT EXISTS (
        SELECT 1
        FROM credit_replenishment_plan AS plan
        JOIN credit_account AS account ON account.id = plan.credit_account_id
        WHERE plan.id = NEW.plan_id
          AND plan.credit_account_id = NEW.credit_account_id
          AND plan.enabled = 1
          AND plan.next_scheduled_at = NEW.scheduled_at
          AND account.status = 'OPEN'
    )
    OR NEW.granted_amount_picos <> (
        SELECT CASE
            WHEN version.mode = 'FIXED_GRANT' THEN CASE
                WHEN NEW.balance_before_picos >= version.cap_amount_picos THEN 0
                WHEN NEW.balance_before_picos <= version.cap_amount_picos - version.amount_picos
                    THEN version.amount_picos
                ELSE version.cap_amount_picos - NEW.balance_before_picos
            END
            ELSE CASE
                WHEN NEW.balance_before_picos >= version.amount_picos THEN 0
                ELSE version.amount_picos - NEW.balance_before_picos
            END
        END
        FROM credit_replenishment_plan_version AS version
        WHERE version.id = NEW.plan_version_id
    )
BEGIN
    SELECT RAISE(ABORT, 'Cycle must match the open due Plan and greatest applicable Version');
END;

CREATE TRIGGER trg_credit_periodic_grant_matches_cycle
BEFORE INSERT ON credit_transaction
WHEN NEW.kind = 'PERIODIC_GRANT' AND NOT EXISTS (
    SELECT 1
    FROM credit_replenishment_cycle AS cycle
    WHERE cycle.id = NEW.replenishment_cycle_id
      AND cycle.credit_account_id = NEW.credit_account_id
      AND cycle.granted_amount_picos > 0
      AND NEW.amount_picos = cycle.granted_amount_picos
)
BEGIN
    SELECT RAISE(ABORT, 'PERIODIC_GRANT must equal its positive Cycle grant');
END;

CREATE TABLE manager_credential (
    singleton_id INTEGER PRIMARY KEY CHECK (typeof(singleton_id) = 'integer' AND singleton_id = 1),
    password_verifier TEXT NOT NULL CHECK (length(password_verifier) BETWEEN 20 AND 1024),
    credential_epoch TEXT NOT NULL CHECK (length(credential_epoch) = 36 AND credential_epoch = lower(credential_epoch)),
    totp_secret_ciphertext BLOB,
    totp_secret_nonce BLOB,
    totp_secret_format_version INTEGER,
    totp_secret_key_fingerprint TEXT,
    totp_last_accepted_step INTEGER,
    totp_enabled_at INTEGER,
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= created_at),
    CHECK (
        (totp_secret_ciphertext IS NULL AND totp_secret_nonce IS NULL AND totp_secret_format_version IS NULL
            AND totp_secret_key_fingerprint IS NULL AND totp_last_accepted_step IS NULL AND totp_enabled_at IS NULL)
        OR
        (totp_secret_ciphertext IS NOT NULL AND typeof(totp_secret_ciphertext) = 'blob' AND length(totp_secret_ciphertext) BETWEEN 1 AND 4096
            AND totp_secret_nonce IS NOT NULL AND typeof(totp_secret_nonce) = 'blob' AND length(totp_secret_nonce) = 24
            AND totp_secret_format_version IS NOT NULL AND typeof(totp_secret_format_version) = 'integer' AND totp_secret_format_version = 1
            AND totp_secret_key_fingerprint IS NOT NULL AND length(totp_secret_key_fingerprint) = 64
            AND totp_secret_key_fingerprint = lower(totp_secret_key_fingerprint)
            AND totp_secret_key_fingerprint NOT GLOB '*[^0-9a-f]*'
            AND totp_last_accepted_step IS NOT NULL AND typeof(totp_last_accepted_step) = 'integer' AND totp_last_accepted_step >= 0
            AND totp_enabled_at IS NOT NULL AND typeof(totp_enabled_at) = 'integer' AND totp_enabled_at >= created_at)
    )
);

CREATE TABLE manager_auth_instance (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    current_refresh_jti TEXT NOT NULL UNIQUE CHECK (length(current_refresh_jti) BETWEEN 1 AND 128),
    refresh_generation INTEGER NOT NULL CHECK (typeof(refresh_generation) = 'integer' AND refresh_generation >= 0),
    session_version INTEGER NOT NULL CHECK (typeof(session_version) = 'integer' AND session_version > 0),
    signing_key_id TEXT NOT NULL CHECK (length(signing_key_id) BETWEEN 1 AND 128),
    credential_epoch TEXT NOT NULL CHECK (length(credential_epoch) = 36 AND credential_epoch = lower(credential_epoch)),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    last_rotated_at INTEGER NOT NULL CHECK (typeof(last_rotated_at) = 'integer' AND last_rotated_at >= created_at),
    idle_expires_at INTEGER NOT NULL CHECK (typeof(idle_expires_at) = 'integer' AND idle_expires_at >= last_rotated_at),
    absolute_expires_at INTEGER NOT NULL CHECK (typeof(absolute_expires_at) = 'integer' AND absolute_expires_at >= idle_expires_at),
    revoked_at INTEGER CHECK (revoked_at IS NULL OR (typeof(revoked_at) = 'integer' AND revoked_at >= created_at)),
    revoked_reason TEXT CHECK (revoked_reason IS NULL OR length(revoked_reason) BETWEEN 1 AND 128),
    CHECK ((revoked_at IS NULL) = (revoked_reason IS NULL))
);

CREATE INDEX idx_manager_auth_idle ON manager_auth_instance(idle_expires_at, id);

CREATE TABLE manager_totp_recovery_code (
    code_id TEXT PRIMARY KEY CHECK (
        length(code_id) = 4 AND code_id = upper(code_id)
        AND code_id NOT GLOB '*[^0123456789ABCDEFGHJKMNPQRSTVWXYZ]*'
    ),
    code_verifier TEXT NOT NULL CHECK (length(code_verifier) BETWEEN 20 AND 1024),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0)
);

CREATE TABLE fx_rate_source_state (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id = 1),
    automatic_enabled BOOLEAN NOT NULL CHECK (typeof(automatic_enabled) = 'integer' AND automatic_enabled IN (0, 1)),
    revision INTEGER NOT NULL CHECK (typeof(revision) = 'integer' AND revision >= 0),
    last_attempt_at INTEGER CHECK (last_attempt_at IS NULL OR (typeof(last_attempt_at) = 'integer' AND last_attempt_at >= 0)),
    last_success_at INTEGER CHECK (last_success_at IS NULL OR (typeof(last_success_at) = 'integer' AND last_success_at >= 0)),
    last_error_code TEXT CHECK (last_error_code IS NULL OR length(last_error_code) BETWEEN 1 AND 64),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= 0),
    CHECK (last_attempt_at IS NULL OR updated_at >= last_attempt_at),
    CHECK (last_success_at IS NULL OR updated_at >= last_success_at)
);

CREATE TABLE fx_rate_observation (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    kind TEXT NOT NULL CHECK (kind IN ('AUTOMATIC', 'MANUAL')),
    provider TEXT CHECK (provider IS NULL OR provider = 'ECB'),
    provider_date TEXT CHECK (provider_date IS NULL OR length(provider_date) = 10),
    published_at INTEGER CHECK (published_at IS NULL OR (typeof(published_at) = 'integer' AND published_at >= 0)),
    observed_at INTEGER NOT NULL CHECK (typeof(observed_at) = 'integer' AND observed_at >= 0),
    server_local_date TEXT NOT NULL CHECK (length(server_local_date) = 10),
    idempotency_sha256 BLOB NOT NULL UNIQUE CHECK (typeof(idempotency_sha256) = 'blob' AND length(idempotency_sha256) = 32),
    raw_sha256 BLOB CHECK (raw_sha256 IS NULL OR (typeof(raw_sha256) = 'blob' AND length(raw_sha256) = 32)),
    manual_reason TEXT CHECK (manual_reason IS NULL OR length(manual_reason) BETWEEN 1 AND 500),
    CHECK ((kind = 'AUTOMATIC' AND provider = 'ECB' AND provider_date IS NOT NULL AND published_at IS NOT NULL AND raw_sha256 IS NOT NULL AND manual_reason IS NULL)
        OR (kind = 'MANUAL' AND provider IS NULL AND provider_date IS NULL AND published_at IS NULL AND raw_sha256 IS NULL AND manual_reason IS NOT NULL))
);

CREATE INDEX idx_fx_observation_observed ON fx_rate_observation(observed_at, id);

CREATE TABLE fx_rate_fact (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    observation_id INTEGER NOT NULL CHECK (typeof(observation_id) = 'integer' AND observation_id > 0),
    ordinal INTEGER NOT NULL CHECK (typeof(ordinal) = 'integer' AND ordinal BETWEEN 0 AND 9),
    base_currency TEXT NOT NULL CHECK (base_currency IN ('CNY', 'USD', 'JPY', 'EUR', 'GBP')),
    quote_currency TEXT NOT NULL CHECK (quote_currency IN ('CNY', 'USD', 'JPY', 'EUR', 'GBP')),
    rate_numerator INTEGER NOT NULL CHECK (typeof(rate_numerator) = 'integer' AND rate_numerator > 0),
    rate_denominator INTEGER NOT NULL CHECK (typeof(rate_denominator) = 'integer' AND rate_denominator > 0),
    derivation TEXT NOT NULL CHECK (derivation IN ('DIRECT', 'INVERSE', 'CROSS')),
    parent_fact_id_a INTEGER CHECK (parent_fact_id_a IS NULL OR (typeof(parent_fact_id_a) = 'integer' AND parent_fact_id_a > 0)),
    parent_fact_id_b INTEGER CHECK (parent_fact_id_b IS NULL OR (typeof(parent_fact_id_b) = 'integer' AND parent_fact_id_b > 0)),
    effective_at INTEGER NOT NULL CHECK (typeof(effective_at) = 'integer' AND effective_at >= 0),
    UNIQUE (observation_id, ordinal),
    UNIQUE (id, base_currency, quote_currency),
    FOREIGN KEY (observation_id) REFERENCES fx_rate_observation(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (parent_fact_id_a) REFERENCES fx_rate_fact(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (parent_fact_id_b) REFERENCES fx_rate_fact(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK (base_currency <> quote_currency),
    CHECK ((derivation = 'DIRECT' AND parent_fact_id_a IS NULL AND parent_fact_id_b IS NULL)
        OR (derivation = 'INVERSE' AND parent_fact_id_a IS NOT NULL AND parent_fact_id_b IS NULL)
        OR (derivation = 'CROSS' AND parent_fact_id_a IS NOT NULL AND parent_fact_id_b IS NOT NULL))
);

CREATE INDEX idx_fx_fact_pair_time ON fx_rate_fact(base_currency, quote_currency, effective_at DESC, id DESC);

CREATE TABLE metric_ingested_request_record (
    request_record_id INTEGER PRIMARY KEY CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    ingested_at INTEGER NOT NULL CHECK (typeof(ingested_at) = 'integer' AND ingested_at >= 0),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE TABLE metric_request_rollup_minute (
    bucket_start_ms INTEGER NOT NULL CHECK (typeof(bucket_start_ms) = 'integer' AND bucket_start_ms >= 0 AND bucket_start_ms % 60000 = 0),
    scope_type TEXT NOT NULL CHECK (scope_type IN ('GLOBAL', 'API_KEY', 'PROVIDER', 'MODEL', 'PROVIDER_API', 'PROVIDER_CREDENTIAL', 'PROVIDER_MODEL')),
    scope_id TEXT NOT NULL CHECK (length(scope_id) BETWEEN 1 AND 96),
    scope_label TEXT CHECK (scope_label IS NULL OR length(scope_label) BETWEEN 1 AND 255),
    label_received_at INTEGER CHECK (label_received_at IS NULL OR (typeof(label_received_at) = 'integer' AND label_received_at >= 0)),
    label_request_record_id INTEGER CHECK (label_request_record_id IS NULL OR (typeof(label_request_record_id) = 'integer' AND label_request_record_id > 0)),
    request_count INTEGER NOT NULL CHECK (typeof(request_count) = 'integer' AND request_count >= 0),
    success_count INTEGER NOT NULL CHECK (typeof(success_count) = 'integer' AND success_count >= 0),
    error_count INTEGER NOT NULL CHECK (typeof(error_count) = 'integer' AND error_count >= 0),
    cancelled_count INTEGER NOT NULL CHECK (typeof(cancelled_count) = 'integer' AND cancelled_count >= 0),
    time_to_first_response_body_sum_ms INTEGER NOT NULL CHECK (typeof(time_to_first_response_body_sum_ms) = 'integer' AND time_to_first_response_body_sum_ms >= 0),
    time_to_first_response_body_count INTEGER NOT NULL CHECK (typeof(time_to_first_response_body_count) = 'integer' AND time_to_first_response_body_count >= 0),
    ttft_sum_ms INTEGER NOT NULL CHECK (typeof(ttft_sum_ms) = 'integer' AND ttft_sum_ms >= 0),
    ttft_count INTEGER NOT NULL CHECK (typeof(ttft_count) = 'integer' AND ttft_count >= 0),
    total_latency_sum_ms INTEGER NOT NULL CHECK (typeof(total_latency_sum_ms) = 'integer' AND total_latency_sum_ms >= 0),
    total_latency_count INTEGER NOT NULL CHECK (typeof(total_latency_count) = 'integer' AND total_latency_count >= 0),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= created_at),
    PRIMARY KEY (bucket_start_ms, scope_type, scope_id),
    CHECK (
        (scope_type = 'GLOBAL' AND scope_id = 'global' AND scope_label IS NULL AND label_received_at IS NULL AND label_request_record_id IS NULL)
        OR
        (scope_type <> 'GLOBAL' AND scope_id <> 'global' AND scope_label IS NOT NULL AND label_received_at IS NOT NULL AND label_request_record_id IS NOT NULL)
    ),
    CHECK (success_count + error_count + cancelled_count = request_count),
    CHECK (time_to_first_response_body_count <= request_count AND ttft_count <= request_count AND total_latency_count <= request_count),
    CHECK (time_to_first_response_body_count <> 0 OR time_to_first_response_body_sum_ms = 0),
    CHECK (ttft_count <> 0 OR ttft_sum_ms = 0),
    CHECK (total_latency_count <> 0 OR total_latency_sum_ms = 0)
);

CREATE INDEX idx_metric_request_scope_time
    ON metric_request_rollup_minute(scope_type, bucket_start_ms, scope_id);

CREATE TABLE metric_usage_rollup_minute (
    bucket_start_ms INTEGER NOT NULL CHECK (typeof(bucket_start_ms) = 'integer' AND bucket_start_ms >= 0),
    scope_type TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    token_uncached_input_sum INTEGER NOT NULL CHECK (typeof(token_uncached_input_sum) = 'integer' AND token_uncached_input_sum >= 0),
    token_uncached_input_known_count INTEGER NOT NULL CHECK (typeof(token_uncached_input_known_count) = 'integer' AND token_uncached_input_known_count >= 0),
    token_cache_write_sum INTEGER NOT NULL CHECK (typeof(token_cache_write_sum) = 'integer' AND token_cache_write_sum >= 0),
    token_cache_write_known_count INTEGER NOT NULL CHECK (typeof(token_cache_write_known_count) = 'integer' AND token_cache_write_known_count >= 0),
    token_cache_read_sum INTEGER NOT NULL CHECK (typeof(token_cache_read_sum) = 'integer' AND token_cache_read_sum >= 0),
    token_cache_read_known_count INTEGER NOT NULL CHECK (typeof(token_cache_read_known_count) = 'integer' AND token_cache_read_known_count >= 0),
    token_output_sum INTEGER NOT NULL CHECK (typeof(token_output_sum) = 'integer' AND token_output_sum >= 0),
    token_output_known_count INTEGER NOT NULL CHECK (typeof(token_output_known_count) = 'integer' AND token_output_known_count >= 0),
    image_input_count_sum INTEGER NOT NULL CHECK (typeof(image_input_count_sum) = 'integer' AND image_input_count_sum >= 0),
    image_input_count_known_count INTEGER NOT NULL CHECK (typeof(image_input_count_known_count) = 'integer' AND image_input_count_known_count >= 0),
    image_output_count_sum INTEGER NOT NULL CHECK (typeof(image_output_count_sum) = 'integer' AND image_output_count_sum >= 0),
    image_output_count_known_count INTEGER NOT NULL CHECK (typeof(image_output_count_known_count) = 'integer' AND image_output_count_known_count >= 0),
    reasoning_output_tokens_sum INTEGER NOT NULL CHECK (typeof(reasoning_output_tokens_sum) = 'integer' AND reasoning_output_tokens_sum >= 0),
    reasoning_output_tokens_known_count INTEGER NOT NULL CHECK (typeof(reasoning_output_tokens_known_count) = 'integer' AND reasoning_output_tokens_known_count >= 0),
    image_input_tokens_sum INTEGER NOT NULL CHECK (typeof(image_input_tokens_sum) = 'integer' AND image_input_tokens_sum >= 0),
    image_input_tokens_known_count INTEGER NOT NULL CHECK (typeof(image_input_tokens_known_count) = 'integer' AND image_input_tokens_known_count >= 0),
    image_output_tokens_sum INTEGER NOT NULL CHECK (typeof(image_output_tokens_sum) = 'integer' AND image_output_tokens_sum >= 0),
    image_output_tokens_known_count INTEGER NOT NULL CHECK (typeof(image_output_tokens_known_count) = 'integer' AND image_output_tokens_known_count >= 0),
    usage_fact_count INTEGER NOT NULL CHECK (typeof(usage_fact_count) = 'integer' AND usage_fact_count >= 0),
    usage_partial_count INTEGER NOT NULL CHECK (typeof(usage_partial_count) = 'integer' AND usage_partial_count >= 0),
    usage_non_final_count INTEGER NOT NULL CHECK (typeof(usage_non_final_count) = 'integer' AND usage_non_final_count >= 0),
    token_usage_gap_count INTEGER NOT NULL CHECK (typeof(token_usage_gap_count) = 'integer' AND token_usage_gap_count >= 0),
    PRIMARY KEY (bucket_start_ms, scope_type, scope_id),
    FOREIGN KEY (bucket_start_ms, scope_type, scope_id) REFERENCES metric_request_rollup_minute(bucket_start_ms, scope_type, scope_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    CHECK (usage_partial_count <= usage_fact_count AND usage_non_final_count <= usage_fact_count AND token_usage_gap_count <= usage_fact_count),
    CHECK (token_uncached_input_known_count <= usage_fact_count AND token_cache_write_known_count <= usage_fact_count AND token_cache_read_known_count <= usage_fact_count),
    CHECK (token_output_known_count <= usage_fact_count AND image_input_count_known_count <= usage_fact_count AND image_output_count_known_count <= usage_fact_count),
    CHECK (reasoning_output_tokens_known_count <= usage_fact_count AND image_input_tokens_known_count <= usage_fact_count AND image_output_tokens_known_count <= usage_fact_count),
    CHECK (token_uncached_input_known_count <> 0 OR token_uncached_input_sum = 0),
    CHECK (token_cache_write_known_count <> 0 OR token_cache_write_sum = 0),
    CHECK (token_cache_read_known_count <> 0 OR token_cache_read_sum = 0),
    CHECK (token_output_known_count <> 0 OR token_output_sum = 0),
    CHECK (image_input_count_known_count <> 0 OR image_input_count_sum = 0),
    CHECK (image_output_count_known_count <> 0 OR image_output_count_sum = 0),
    CHECK (reasoning_output_tokens_known_count <> 0 OR reasoning_output_tokens_sum = 0),
    CHECK (image_input_tokens_known_count <> 0 OR image_input_tokens_sum = 0),
    CHECK (image_output_tokens_known_count <> 0 OR image_output_tokens_sum = 0)
);

CREATE TABLE metric_http_status_rollup_minute (
    bucket_start_ms INTEGER NOT NULL CHECK (typeof(bucket_start_ms) = 'integer' AND bucket_start_ms >= 0),
    scope_type TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    http_status INTEGER NOT NULL CHECK (typeof(http_status) = 'integer' AND http_status BETWEEN 100 AND 599),
    count INTEGER NOT NULL CHECK (typeof(count) = 'integer' AND count > 0),
    PRIMARY KEY (bucket_start_ms, scope_type, scope_id, http_status),
    FOREIGN KEY (bucket_start_ms, scope_type, scope_id) REFERENCES metric_request_rollup_minute(bucket_start_ms, scope_type, scope_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE INDEX idx_metric_http_scope_time
    ON metric_http_status_rollup_minute(scope_type, bucket_start_ms, scope_id, http_status);

CREATE TRIGGER trg_pricing_adjustment_no_overlap_insert
BEFORE INSERT ON pricing_adjustment
WHEN EXISTS (
    SELECT 1 FROM pricing_adjustment AS current
    WHERE current.model_id = NEW.model_id
      AND NEW.starts_at < COALESCE(current.stopped_at, current.ends_at)
      AND current.starts_at < COALESCE(NEW.stopped_at, NEW.ends_at)
)
BEGIN
    SELECT RAISE(ABORT, 'pricing Adjustment intervals overlap');
END;

CREATE TRIGGER trg_pricing_adjustment_no_overlap_update
BEFORE UPDATE OF stopped_at ON pricing_adjustment
WHEN EXISTS (
    SELECT 1 FROM pricing_adjustment AS current
    WHERE current.model_id = NEW.model_id AND current.id <> NEW.id
      AND NEW.starts_at < COALESCE(current.stopped_at, current.ends_at)
      AND current.starts_at < COALESCE(NEW.stopped_at, NEW.ends_at)
)
BEGIN
    SELECT RAISE(ABORT, 'pricing Adjustment intervals overlap');
END;

CREATE TRIGGER trg_rate_card_version_lifecycle
BEFORE UPDATE ON rate_card_version
WHEN NOT (
    OLD.cancelled_at IS NULL AND NEW.cancelled_at IS NOT NULL AND NEW.cancellation_reason IS NOT NULL
    AND NEW.cancelled_at >= OLD.created_at AND NEW.cancelled_at < OLD.effective_from
    AND NEW.id = OLD.id AND NEW.rate_card_id = OLD.rate_card_id AND NEW.version_no = OLD.version_no
    AND NEW.effective_from = OLD.effective_from AND NEW.pricing_schema_version = OLD.pricing_schema_version
    AND NEW.pricing_payload = OLD.pricing_payload AND NEW.payload_hash = OLD.payload_hash
    AND NEW.created_at = OLD.created_at
)
BEGIN
    SELECT RAISE(ABORT, 'rate Card Version is immutable outside first cancellation');
END;

CREATE TRIGGER trg_rate_card_version_no_delete
BEFORE DELETE ON rate_card_version
WHEN OLD.cancelled_at IS NULL
BEGIN
    SELECT RAISE(ABORT, 'effective or scheduled rate Card Version cannot be deleted');
END;

CREATE TRIGGER trg_pricing_adjustment_lifecycle
BEFORE UPDATE ON pricing_adjustment
WHEN NOT (
    OLD.stopped_at IS NULL AND NEW.stopped_at IS NOT NULL
    AND NEW.id = OLD.id AND NEW.model_id = OLD.model_id AND NEW.name = OLD.name
    AND NEW.description IS OLD.description AND NEW.factor_ppm = OLD.factor_ppm
    AND NEW.starts_at = OLD.starts_at AND NEW.ends_at = OLD.ends_at AND NEW.created_at = OLD.created_at
)
BEGIN
    SELECT RAISE(ABORT, 'pricing Adjustment is immutable outside first stop');
END;

CREATE TRIGGER trg_pricing_adjustment_no_delete
BEFORE DELETE ON pricing_adjustment
WHEN CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) >= OLD.starts_at
BEGIN
    SELECT RAISE(ABORT, 'started pricing Adjustment cannot be deleted');
END;

CREATE TRIGGER trg_api_key_credential_revoke_only
BEFORE UPDATE ON api_key_credential
WHEN NOT (
    NEW.id = OLD.id AND NEW.api_key_id = OLD.api_key_id
    AND NEW.key_prefix = OLD.key_prefix AND NEW.key_last4 = OLD.key_last4
    AND NEW.created_at = OLD.created_at
    AND (
        (
            OLD.revoked_at IS NULL AND NEW.revoked_at IS NULL
            AND NEW.api_key_hash = OLD.api_key_hash
            AND OLD.secret_ciphertext IS NOT NULL AND OLD.secret_nonce IS NOT NULL
            AND OLD.secret_format_version IS NOT NULL AND OLD.secret_key_fingerprint IS NOT NULL
            AND NEW.secret_ciphertext IS NOT NULL AND NEW.secret_nonce IS NOT NULL
            AND NEW.secret_format_version IS NOT NULL AND NEW.secret_key_fingerprint IS NOT NULL
        )
        OR (
            OLD.revoked_at IS NULL AND NEW.revoked_at IS NOT NULL
            AND NEW.api_key_hash IS NULL AND NEW.secret_ciphertext IS NULL
            AND NEW.secret_nonce IS NULL AND NEW.secret_format_version IS NULL
            AND NEW.secret_key_fingerprint IS NULL
        )
    )
)
BEGIN
    SELECT RAISE(ABORT, 'API Key Credential only supports Secret rewrap or one revoke transition');
END;

CREATE TRIGGER trg_api_key_credential_no_delete
BEFORE DELETE ON api_key_credential
BEGIN
    SELECT RAISE(ABORT, 'API Key Credential cannot be deleted');
END;

CREATE TRIGGER trg_provider_credential_lifecycle
BEFORE UPDATE ON provider_credential
WHEN NOT (
    NEW.id = OLD.id AND NEW.provider_id = OLD.provider_id AND NEW.credential_form = OLD.credential_form AND NEW.key_prefix = OLD.key_prefix
    AND NEW.key_last4 = OLD.key_last4 AND NEW.created_at = OLD.created_at AND NEW.updated_at >= OLD.updated_at
    AND (
        (
            OLD.deleted_at IS NULL AND NEW.deleted_at IS NULL
            AND (
                NEW.secret_hmac = OLD.secret_hmac
                OR (
                    NEW.description IS OLD.description
                    AND NEW.is_enabled = OLD.is_enabled
                    AND OLD.secret_ciphertext IS NOT NULL AND OLD.secret_nonce IS NOT NULL
                    AND OLD.secret_format_version IS NOT NULL AND OLD.secret_key_fingerprint IS NOT NULL
                    AND OLD.secret_hmac IS NOT NULL
                    AND NEW.secret_ciphertext IS NOT NULL AND NEW.secret_nonce IS NOT NULL
                    AND NEW.secret_format_version IS NOT NULL AND NEW.secret_key_fingerprint IS NOT NULL
                    AND NEW.secret_hmac IS NOT NULL
                    AND (
                        NEW.secret_ciphertext <> OLD.secret_ciphertext
                        OR NEW.secret_nonce <> OLD.secret_nonce
                        OR NEW.secret_format_version <> OLD.secret_format_version
                        OR NEW.secret_key_fingerprint <> OLD.secret_key_fingerprint
                    )
                )
            )
        ) OR
        (OLD.deleted_at IS NULL AND NEW.deleted_at IS NOT NULL AND NEW.is_enabled = 0
            AND NEW.secret_ciphertext IS NULL AND NEW.secret_nonce IS NULL AND NEW.secret_format_version IS NULL
            AND NEW.secret_key_fingerprint IS NULL AND NEW.secret_hmac IS NULL)
    )
)
BEGIN
    SELECT RAISE(ABORT, 'Provider Credential identity or Secret cannot be replaced');
END;

CREATE TRIGGER trg_provider_credential_no_delete
BEFORE DELETE ON provider_credential
BEGIN
    SELECT RAISE(ABORT, 'Provider Credential cannot be deleted');
END;

CREATE TRIGGER trg_provider_identity
BEFORE UPDATE ON provider
WHEN NEW.id <> OLD.id OR NEW.provider_key <> OLD.provider_key OR NEW.created_at <> OLD.created_at
    OR NEW.revision < OLD.revision
BEGIN
    SELECT RAISE(ABORT, 'Provider identity is immutable');
END;

CREATE TRIGGER trg_model_identity
BEFORE UPDATE ON model
WHEN NEW.id <> OLD.id OR NEW.provider_id <> OLD.provider_id OR NEW.model_kind <> OLD.model_kind
    OR NEW.created_at <> OLD.created_at OR NEW.revision < OLD.revision
BEGIN
    SELECT RAISE(ABORT, 'Model identity is immutable');
END;

CREATE TRIGGER trg_api_key_identity
BEFORE UPDATE ON api_key
WHEN NEW.id <> OLD.id OR NEW.created_at <> OLD.created_at OR NEW.revision < OLD.revision
BEGIN
    SELECT RAISE(ABORT, 'API Key identity is immutable');
END;

CREATE TRIGGER trg_logical_model_identity
BEFORE UPDATE ON logical_model
WHEN NEW.id <> OLD.id OR NEW.model_kind <> OLD.model_kind OR NEW.created_at <> OLD.created_at
    OR NEW.revision < OLD.revision
BEGIN
    SELECT RAISE(ABORT, 'Logical Model identity is immutable');
END;

CREATE TRIGGER trg_request_patch_identity
BEFORE UPDATE ON request_patch_variant
WHEN NEW.id <> OLD.id OR NEW.provider_id <> OLD.provider_id OR NEW.request_contract <> OLD.request_contract OR NEW.model_id IS NOT OLD.model_id
    OR NEW.created_at <> OLD.created_at OR NEW.revision < OLD.revision
BEGIN
    SELECT RAISE(ABORT, 'request Patch identity is immutable');
END;

CREATE TRIGGER trg_manager_credential_reset
AFTER DELETE ON manager_credential
BEGIN
    DELETE FROM manager_auth_instance;
    DELETE FROM manager_totp_recovery_code;
END;

CREATE TRIGGER trg_fx_fact_parent_chain
BEFORE INSERT ON fx_rate_fact
WHEN (NEW.parent_fact_id_a IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM fx_rate_fact parent
        WHERE parent.id = NEW.parent_fact_id_a
          AND parent.observation_id = NEW.observation_id
          AND parent.ordinal < NEW.ordinal
    ))
    OR (NEW.parent_fact_id_b IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM fx_rate_fact parent
        WHERE parent.id = NEW.parent_fact_id_b
          AND parent.observation_id = NEW.observation_id
          AND parent.ordinal < NEW.ordinal
    ))
BEGIN
    SELECT RAISE(ABORT, 'FX parent must belong to the same observation and have an earlier ordinal');
END;

CREATE TRIGGER trg_request_artifact_mutable_projection
BEFORE UPDATE ON request_artifact
WHEN NEW.request_record_id <> OLD.request_record_id OR NEW.artifact_kind <> OLD.artifact_kind
    OR NEW.capture_outcome <> OLD.capture_outcome OR NEW.storage_backend IS NOT OLD.storage_backend
    OR NEW.manifest_schema_version <> OLD.manifest_schema_version
    OR NEW.manifest_payload <> OLD.manifest_payload OR NEW.manifest_sha256 <> OLD.manifest_sha256
BEGIN
    SELECT RAISE(ABORT, 'Artifact authority fields are immutable');
END;

CREATE TRIGGER trg_request_artifact_initial_lifecycle
BEFORE INSERT ON request_artifact
WHEN NEW.last_verified_at IS NOT NULL OR NOT (
    (NEW.capture_outcome IN ('COMPLETE', 'PARTIAL') AND NEW.object_state = 'PRESENT')
    OR (NEW.capture_outcome = 'FAILED' AND NEW.object_state = 'NOT_CREATED')
)
BEGIN
    SELECT RAISE(ABORT, 'Artifact initial lifecycle projection is invalid');
END;

CREATE TRIGGER trg_request_artifact_lifecycle
BEFORE UPDATE ON request_artifact
WHEN NEW.object_state_updated_at < OLD.object_state_updated_at
    OR (OLD.last_verified_at IS NOT NULL AND (NEW.last_verified_at IS NULL OR NEW.last_verified_at < OLD.last_verified_at))
    OR (NEW.last_verified_at IS NOT OLD.last_verified_at AND NEW.object_state <> 'PRESENT')
    OR (NEW.object_state = OLD.object_state AND NEW.object_state_updated_at <> OLD.object_state_updated_at)
    OR (NEW.object_state <> OLD.object_state AND NOT (
        (OLD.object_state = 'PRESENT' AND NEW.object_state IN ('MISSING', 'CORRUPT'))
        OR (OLD.object_state = 'MISSING' AND NEW.object_state IN ('PRESENT', 'CORRUPT'))
    ))
BEGIN
    SELECT RAISE(ABORT, 'Artifact lifecycle transition is invalid');
END;

CREATE TRIGGER trg_credit_replenishment_plan_identity
BEFORE UPDATE ON credit_replenishment_plan
WHEN NEW.id <> OLD.id
    OR NEW.credit_account_id <> OLD.credit_account_id
    OR NEW.created_at <> OLD.created_at
BEGIN
    SELECT RAISE(ABORT, 'CreditReplenishmentPlan identity fields are immutable');
END;

CREATE TRIGGER trg_request_artifact_no_delete
BEFORE DELETE ON request_artifact
BEGIN
    SELECT RAISE(ABORT, 'Artifact cannot be deleted');
END;

CREATE TRIGGER trg_immutable_provider_version_update BEFORE UPDATE ON provider_version
BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;

CREATE TRIGGER trg_immutable_provider_version_delete BEFORE DELETE ON provider_version
BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;

CREATE TRIGGER trg_immutable_model_version_update BEFORE UPDATE ON model_version
BEGIN SELECT RAISE(ABORT, 'model_version is immutable'); END;

CREATE TRIGGER trg_immutable_model_version_delete BEFORE DELETE ON model_version
BEGIN SELECT RAISE(ABORT, 'model_version is immutable'); END;

CREATE TRIGGER trg_immutable_api_key_version_update BEFORE UPDATE ON api_key_version
BEGIN SELECT RAISE(ABORT, 'api_key_version is immutable'); END;

CREATE TRIGGER trg_immutable_api_key_version_delete BEFORE DELETE ON api_key_version
BEGIN SELECT RAISE(ABORT, 'api_key_version is immutable'); END;

CREATE TRIGGER trg_immutable_acl_update BEFORE UPDATE ON api_key_version_acl_rule
BEGIN SELECT RAISE(ABORT, 'api_key_version_acl_rule is immutable'); END;

CREATE TRIGGER trg_immutable_acl_delete BEFORE DELETE ON api_key_version_acl_rule
BEGIN SELECT RAISE(ABORT, 'api_key_version_acl_rule is immutable'); END;

CREATE TRIGGER trg_immutable_logical_version_update BEFORE UPDATE ON logical_model_version
BEGIN SELECT RAISE(ABORT, 'logical_model_version is immutable'); END;

CREATE TRIGGER trg_immutable_logical_version_delete BEFORE DELETE ON logical_model_version
BEGIN SELECT RAISE(ABORT, 'logical_model_version is immutable'); END;

CREATE TRIGGER trg_immutable_patch_version_update BEFORE UPDATE ON request_patch_variant_version
BEGIN SELECT RAISE(ABORT, 'request_patch_variant_version is immutable'); END;

CREATE TRIGGER trg_immutable_patch_version_delete BEFORE DELETE ON request_patch_variant_version
BEGIN SELECT RAISE(ABORT, 'request_patch_variant_version is immutable'); END;

CREATE TRIGGER trg_immutable_request_update BEFORE UPDATE ON request_record
BEGIN SELECT RAISE(ABORT, 'request_record is immutable'); END;

CREATE TRIGGER trg_immutable_request_delete BEFORE DELETE ON request_record
BEGIN SELECT RAISE(ABORT, 'request_record is immutable'); END;

CREATE TRIGGER trg_immutable_request_detail_update BEFORE UPDATE ON request_record_detail
BEGIN SELECT RAISE(ABORT, 'request_record_detail is immutable'); END;

CREATE TRIGGER trg_immutable_request_detail_delete BEFORE DELETE ON request_record_detail
BEGIN SELECT RAISE(ABORT, 'request_record_detail is immutable'); END;

CREATE TRIGGER trg_immutable_diagnostic_update BEFORE UPDATE ON request_diagnostic
BEGIN SELECT RAISE(ABORT, 'request_diagnostic is immutable'); END;

CREATE TRIGGER trg_immutable_diagnostic_delete BEFORE DELETE ON request_diagnostic
BEGIN SELECT RAISE(ABORT, 'request_diagnostic is immutable'); END;

CREATE TRIGGER trg_immutable_transform_segment_update BEFORE UPDATE ON request_transform_segment_projection
BEGIN SELECT RAISE(ABORT, 'request_transform_segment_projection is immutable'); END;

CREATE TRIGGER trg_immutable_transform_segment_delete BEFORE DELETE ON request_transform_segment_projection
BEGIN SELECT RAISE(ABORT, 'request_transform_segment_projection is immutable'); END;

CREATE TRIGGER trg_immutable_transform_issue_update BEFORE UPDATE ON request_transform_issue_projection
BEGIN SELECT RAISE(ABORT, 'request_transform_issue_projection is immutable'); END;

CREATE TRIGGER trg_immutable_transform_issue_delete BEFORE DELETE ON request_transform_issue_projection
BEGIN SELECT RAISE(ABORT, 'request_transform_issue_projection is immutable'); END;

CREATE TRIGGER trg_immutable_usage_update BEFORE UPDATE ON usage_fact
BEGIN SELECT RAISE(ABORT, 'usage_fact is immutable'); END;

CREATE TRIGGER trg_immutable_usage_delete BEFORE DELETE ON usage_fact
BEGIN SELECT RAISE(ABORT, 'usage_fact is immutable'); END;

CREATE TRIGGER trg_immutable_cost_fact_update BEFORE UPDATE ON cost_fact
BEGIN SELECT RAISE(ABORT, 'cost_fact is immutable'); END;

CREATE TRIGGER trg_immutable_cost_fact_delete BEFORE DELETE ON cost_fact
BEGIN SELECT RAISE(ABORT, 'cost_fact is immutable'); END;

CREATE TRIGGER trg_immutable_credit_transaction_update BEFORE UPDATE ON credit_transaction
BEGIN SELECT RAISE(ABORT, 'credit_transaction is immutable'); END;

CREATE TRIGGER trg_immutable_credit_transaction_delete BEFORE DELETE ON credit_transaction
BEGIN SELECT RAISE(ABORT, 'credit_transaction is immutable'); END;

CREATE TRIGGER trg_immutable_credit_receipt_update BEFORE UPDATE ON credit_adjustment_receipt
BEGIN SELECT RAISE(ABORT, 'credit_adjustment_receipt is immutable'); END;

CREATE TRIGGER trg_immutable_credit_receipt_delete BEFORE DELETE ON credit_adjustment_receipt
BEGIN SELECT RAISE(ABORT, 'credit_adjustment_receipt is immutable'); END;

CREATE TRIGGER trg_immutable_credit_settlement_update BEFORE UPDATE ON credit_settlement
BEGIN SELECT RAISE(ABORT, 'credit_settlement is immutable'); END;

CREATE TRIGGER trg_immutable_credit_settlement_delete BEFORE DELETE ON credit_settlement
BEGIN SELECT RAISE(ABORT, 'credit_settlement is immutable'); END;

CREATE TRIGGER trg_immutable_plan_version_update BEFORE UPDATE ON credit_replenishment_plan_version
BEGIN SELECT RAISE(ABORT, 'credit_replenishment_plan_version is immutable'); END;

CREATE TRIGGER trg_immutable_plan_version_delete BEFORE DELETE ON credit_replenishment_plan_version
BEGIN SELECT RAISE(ABORT, 'credit_replenishment_plan_version is immutable'); END;

CREATE TRIGGER trg_immutable_cycle_update BEFORE UPDATE ON credit_replenishment_cycle
BEGIN SELECT RAISE(ABORT, 'credit_replenishment_cycle is immutable'); END;

CREATE TRIGGER trg_immutable_cycle_delete BEFORE DELETE ON credit_replenishment_cycle
BEGIN SELECT RAISE(ABORT, 'credit_replenishment_cycle is immutable'); END;

CREATE TRIGGER trg_immutable_fx_observation_update BEFORE UPDATE ON fx_rate_observation
BEGIN SELECT RAISE(ABORT, 'fx_rate_observation is immutable'); END;

CREATE TRIGGER trg_immutable_fx_observation_delete BEFORE DELETE ON fx_rate_observation
BEGIN SELECT RAISE(ABORT, 'fx_rate_observation is immutable'); END;

CREATE TRIGGER trg_immutable_fx_fact_update BEFORE UPDATE ON fx_rate_fact
BEGIN SELECT RAISE(ABORT, 'fx_rate_fact is immutable'); END;

CREATE TRIGGER trg_immutable_fx_fact_delete BEFORE DELETE ON fx_rate_fact
BEGIN SELECT RAISE(ABORT, 'fx_rate_fact is immutable'); END;

CREATE TRIGGER trg_immutable_metric_marker_update BEFORE UPDATE ON metric_ingested_request_record
BEGIN SELECT RAISE(ABORT, 'metric_ingested_request_record is immutable'); END;

CREATE TABLE request_record_usd_initial (
    request_record_id INTEGER PRIMARY KEY CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    payload_schema_version INTEGER NOT NULL CHECK (typeof(payload_schema_version) = 'integer' AND payload_schema_version > 0),
    payload TEXT NOT NULL CHECK (length(CAST(payload AS BLOB)) BETWEEN 1 AND 16384),
    payload_sha256 BLOB NOT NULL CHECK (typeof(payload_sha256) = 'blob' AND length(payload_sha256) = 32),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE TABLE cost_usd_backfill_run (
    run_id TEXT PRIMARY KEY CHECK (length(run_id) = 36),
    status TEXT NOT NULL CHECK (status IN ('RUNNING', 'COMPLETED', 'INTERRUPTED', 'FAILED')),
    scan_upper_created_at INTEGER NOT NULL CHECK (typeof(scan_upper_created_at) = 'integer' AND scan_upper_created_at >= 0),
    scan_upper_request_record_id INTEGER NOT NULL CHECK (typeof(scan_upper_request_record_id) = 'integer' AND scan_upper_request_record_id > 0),
    cursor_created_at INTEGER CHECK (cursor_created_at IS NULL OR (typeof(cursor_created_at) = 'integer' AND cursor_created_at >= 0)),
    cursor_request_record_id INTEGER CHECK (cursor_request_record_id IS NULL OR (typeof(cursor_request_record_id) = 'integer' AND cursor_request_record_id > 0)),
    scanned_count INTEGER NOT NULL CHECK (typeof(scanned_count) = 'integer' AND scanned_count >= 0),
    succeeded_count INTEGER NOT NULL CHECK (typeof(succeeded_count) = 'integer' AND succeeded_count >= 0),
    skipped_count INTEGER NOT NULL CHECK (typeof(skipped_count) = 'integer' AND skipped_count >= 0),
    failed_count INTEGER NOT NULL CHECK (typeof(failed_count) = 'integer' AND failed_count >= 0),
    started_at INTEGER NOT NULL CHECK (typeof(started_at) = 'integer' AND started_at >= 0),
    finished_at INTEGER CHECK (finished_at IS NULL OR (typeof(finished_at) = 'integer' AND finished_at >= started_at)),
    error_code TEXT CHECK (error_code IS NULL OR length(error_code) BETWEEN 1 AND 128),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= started_at),
    CHECK ((cursor_created_at IS NULL) = (cursor_request_record_id IS NULL)),
    CHECK ((status = 'RUNNING' AND finished_at IS NULL) OR (status <> 'RUNNING' AND finished_at IS NOT NULL)),
    CHECK (status = 'FAILED' OR error_code IS NULL)
);

CREATE UNIQUE INDEX idx_cost_usd_backfill_one_running
    ON cost_usd_backfill_run(status) WHERE status = 'RUNNING';

CREATE INDEX idx_cost_usd_backfill_status_updated
    ON cost_usd_backfill_run(status, updated_at, run_id);

CREATE TABLE cost_usd_fact (
    request_record_id INTEGER PRIMARY KEY CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    schema_version INTEGER NOT NULL CHECK (typeof(schema_version) = 'integer' AND schema_version = 1),
    source_coverage TEXT NOT NULL CHECK (source_coverage IN ('COMPLETE', 'PARTIAL')),
    source_currency_code TEXT NOT NULL CHECK (source_currency_code IN ('CNY', 'USD', 'JPY', 'EUR', 'GBP')),
    source_amount_picos INTEGER NOT NULL CHECK (typeof(source_amount_picos) = 'integer' AND source_amount_picos >= 0),
    pricing_at INTEGER NOT NULL CHECK (typeof(pricing_at) = 'integer' AND pricing_at >= 0),
    source_input_fingerprint BLOB NOT NULL CHECK (typeof(source_input_fingerprint) = 'blob' AND length(source_input_fingerprint) = 32),
    source_detail_sha256 BLOB NOT NULL CHECK (typeof(source_detail_sha256) = 'blob' AND length(source_detail_sha256) = 32),
    fx_rate_fact_id INTEGER CHECK (fx_rate_fact_id IS NULL OR (typeof(fx_rate_fact_id) = 'integer' AND fx_rate_fact_id > 0)),
    fx_rate_observation_id INTEGER CHECK (fx_rate_observation_id IS NULL OR (typeof(fx_rate_observation_id) = 'integer' AND fx_rate_observation_id > 0)),
    fx_rate_derivation TEXT CHECK (fx_rate_derivation IS NULL OR fx_rate_derivation IN ('DIRECT', 'INVERSE', 'CROSS')),
    fx_rate_provider TEXT CHECK (fx_rate_provider IS NULL OR fx_rate_provider = 'ECB'),
    fx_rate_numerator INTEGER NOT NULL CHECK (typeof(fx_rate_numerator) = 'integer' AND fx_rate_numerator > 0),
    fx_rate_denominator INTEGER NOT NULL CHECK (typeof(fx_rate_denominator) = 'integer' AND fx_rate_denominator > 0),
    fx_published_at INTEGER CHECK (fx_published_at IS NULL OR (typeof(fx_published_at) = 'integer' AND fx_published_at >= 0)),
    fx_observed_at INTEGER CHECK (fx_observed_at IS NULL OR (typeof(fx_observed_at) = 'integer' AND fx_observed_at >= 0)),
    fx_effective_at INTEGER CHECK (fx_effective_at IS NULL OR (typeof(fx_effective_at) = 'integer' AND fx_effective_at >= 0)),
    usd_amount_picos INTEGER NOT NULL CHECK (typeof(usd_amount_picos) = 'integer' AND usd_amount_picos >= 0),
    capture_source TEXT NOT NULL CHECK (capture_source IN ('REALTIME', 'HISTORICAL_BACKFILL')),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    FOREIGN KEY (request_record_id) REFERENCES cost_fact(request_record_id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (fx_rate_fact_id) REFERENCES fx_rate_fact(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (fx_rate_observation_id) REFERENCES fx_rate_observation(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK ((source_currency_code = 'USD'
        AND fx_rate_fact_id IS NULL AND fx_rate_observation_id IS NULL
        AND fx_rate_derivation IS NULL AND fx_rate_provider IS NULL
        AND fx_published_at IS NULL AND fx_observed_at IS NULL AND fx_effective_at IS NULL
        AND fx_rate_numerator = 1 AND fx_rate_denominator = 1)
        OR
        (source_currency_code <> 'USD'
        AND fx_rate_fact_id IS NOT NULL AND fx_rate_observation_id IS NOT NULL
        AND fx_rate_derivation IS NOT NULL
        AND fx_observed_at IS NOT NULL AND fx_effective_at IS NOT NULL
        AND fx_effective_at <= pricing_at AND fx_observed_at <= pricing_at
        AND (fx_published_at IS NULL OR fx_published_at <= fx_observed_at))),
    CHECK ((fx_rate_fact_id IS NULL) = (fx_rate_observation_id IS NULL)),
    CHECK ((fx_rate_derivation IS NULL) = (fx_rate_fact_id IS NULL)),
    CHECK ((fx_rate_provider IS NULL OR fx_rate_observation_id IS NOT NULL))
);

CREATE INDEX idx_cost_usd_fact_source_time
    ON cost_usd_fact(source_currency_code, pricing_at, request_record_id);

CREATE INDEX idx_cost_usd_fact_created
    ON cost_usd_fact(created_at, request_record_id);

CREATE INDEX idx_cost_fact_created_request
    ON cost_fact(created_at, request_record_id);

CREATE TRIGGER trg_cost_usd_fact_source_matches
BEFORE INSERT ON cost_usd_fact
FOR EACH ROW
WHEN NOT EXISTS (
    SELECT 1
    FROM cost_fact AS cost
    WHERE cost.request_record_id = NEW.request_record_id
      AND cost.input_fingerprint = NEW.source_input_fingerprint
      AND cost.detail_sha256 = NEW.source_detail_sha256
      AND cost.pricing_at = NEW.pricing_at
      AND cost.currency_code = NEW.source_currency_code
      AND ((NEW.source_coverage = 'COMPLETE'
            AND cost.rating_status = 'RATED'
            AND cost.calculated_amount_picos = NEW.source_amount_picos
            AND cost.known_subtotal_amount_picos IS NULL)
        OR (NEW.source_coverage = 'PARTIAL'
            AND cost.rating_status = 'PARTIALLY_RATED'
            AND cost.calculated_amount_picos IS NULL
            AND cost.known_subtotal_amount_picos = NEW.source_amount_picos))
)
BEGIN
    SELECT RAISE(ABORT, 'USD fact source does not match CostFact');
END;

CREATE TRIGGER trg_cost_usd_fact_fx_matches
BEFORE INSERT ON cost_usd_fact
FOR EACH ROW
WHEN NEW.source_currency_code <> 'USD'
 AND NOT EXISTS (
    SELECT 1
    FROM fx_rate_fact AS fact
    JOIN fx_rate_observation AS observation ON observation.id = fact.observation_id
    WHERE fact.id = NEW.fx_rate_fact_id
      AND fact.observation_id = NEW.fx_rate_observation_id
      AND fact.base_currency = NEW.source_currency_code
      AND fact.quote_currency = 'USD'
      AND fact.rate_numerator = NEW.fx_rate_numerator
      AND fact.rate_denominator = NEW.fx_rate_denominator
      AND fact.derivation = NEW.fx_rate_derivation
      AND fact.effective_at = NEW.fx_effective_at
      AND observation.observed_at = NEW.fx_observed_at
      AND ((NEW.fx_rate_provider IS NULL AND observation.provider IS NULL)
        OR NEW.fx_rate_provider = observation.provider)
      AND ((NEW.fx_published_at IS NULL AND observation.published_at IS NULL)
        OR NEW.fx_published_at = observation.published_at)
)
BEGIN
    SELECT RAISE(ABORT, 'USD fact FX snapshot does not match FX fact');
END;

CREATE TRIGGER trg_immutable_request_usd_initial_update
BEFORE UPDATE ON request_record_usd_initial
BEGIN SELECT RAISE(ABORT, 'request_record_usd_initial is immutable'); END;

CREATE TRIGGER trg_immutable_request_usd_initial_delete
BEFORE DELETE ON request_record_usd_initial
BEGIN SELECT RAISE(ABORT, 'request_record_usd_initial is immutable'); END;

CREATE TRIGGER trg_immutable_cost_usd_fact_update
BEFORE UPDATE ON cost_usd_fact
BEGIN SELECT RAISE(ABORT, 'cost_usd_fact is immutable'); END;

CREATE TRIGGER trg_immutable_cost_usd_fact_delete
BEFORE DELETE ON cost_usd_fact
BEGIN SELECT RAISE(ABORT, 'cost_usd_fact is immutable'); END;

INSERT INTO cost_analysis_projection_state (
    id, active_epoch, mode, health, rolling_audit_cursor_request_record_id,
    source_watermark_at, projected_watermark_at, last_success_at, last_reconciliation_at,
    last_rebuild_started_at, last_rebuild_completed_at, last_observed_pending,
    last_observed_scanned, last_observed_repaired, last_observed_failed,
    consecutive_failures, last_safe_error_code, updated_at
) VALUES (1, 1, 'READY', 'HEALTHY', NULL, NULL, NULL, NULL, NULL, NULL, NULL, 0, 0, 0, 0, 0, NULL, 0);

INSERT INTO fx_rate_source_state (
    id, automatic_enabled, revision, last_attempt_at, last_success_at, last_error_code, updated_at
) VALUES (1, 1, 0, NULL, NULL, NULL, 0);

CREATE TRIGGER trg_request_channel_snapshot_matches_record BEFORE INSERT ON request_channel_api_snapshot
WHEN NOT EXISTS (SELECT 1 FROM request_record AS r
        WHERE r.record_id = NEW.request_record_id AND r.channel_snapshot_record_id = NEW.request_record_id
          AND r.provider_credential_id IS NEW.provider_credential_id
          AND r.operation = CASE NEW.request_contract WHEN 'OPENAI_EMBEDDINGS' THEN 'EMBEDDING' WHEN 'COMPATIBLE_RERANK' THEN 'RERANK' WHEN 'GEMINI_COUNT_TOKENS' THEN 'COUNT_TOKENS' ELSE 'GENERATION' END
          AND EXISTS (SELECT 1 FROM model AS m WHERE m.id = r.model_id AND (
              (m.model_kind = 'CHAT' AND r.operation IN ('GENERATION', 'COUNT_TOKENS')) OR
              (m.model_kind = 'EMBEDDING' AND r.operation = 'EMBEDDING') OR
              (m.model_kind = 'RERANK' AND r.operation = 'RERANK')))
          AND (NEW.patch_snapshot_payload IS NULL OR (
              json_type(NEW.patch_snapshot_payload, '$.provider_id') = 'integer' AND
              json_type(NEW.patch_snapshot_payload, '$.model_id') = 'integer' AND
              json_extract(NEW.patch_snapshot_payload, '$.provider_id') = NEW.provider_id AND
              json_extract(NEW.patch_snapshot_payload, '$.model_id') = NEW.model_id AND
              json_extract(NEW.patch_snapshot_payload, '$.request_contract') = NEW.request_contract AND
              json_type(NEW.patch_snapshot_payload, '$.executable') IN ('true', 'false') AND
              json_type(NEW.patch_snapshot_payload, '$.has_conflicts') IN ('true', 'false') AND
              (json_extract(NEW.patch_snapshot_payload, '$.executable') = 0 OR
               json_extract(NEW.patch_snapshot_payload, '$.has_conflicts') = 0)))
          AND (NEW.selection_reason <> 'PROTOCOL_MATCH' OR r.downstream_protocol = CASE NEW.request_contract WHEN 'RESPONSES' THEN 'RESPONSES' WHEN 'ANTHROPIC_MESSAGES' THEN 'ANTHROPIC' WHEN 'GEMINI_GENERATE_CONTENT' THEN 'GEMINI' WHEN 'GEMINI_COUNT_TOKENS' THEN 'GEMINI' ELSE 'OPENAI' END)
          AND (r.upstream_request_sent_after_ms IS NULL OR (
              r.upstream_protocol = CASE NEW.request_contract WHEN 'RESPONSES' THEN 'RESPONSES' WHEN 'ANTHROPIC_MESSAGES' THEN 'ANTHROPIC' WHEN 'GEMINI_GENERATE_CONTENT' THEN 'GEMINI' WHEN 'GEMINI_COUNT_TOKENS' THEN 'GEMINI' ELSE 'OPENAI' END AND NEW.provider_credential_id IS NOT NULL
              AND NEW.actual_upstream_method IS NOT NULL AND NEW.actual_upstream_url IS NOT NULL
              AND (r.operation <> 'GENERATION' OR (NEW.patch_snapshot_payload IS NOT NULL AND json_extract(NEW.patch_snapshot_payload, '$.executable') = 1))
          )))
BEGIN SELECT RAISE(ABORT, 'channel API snapshot does not match immutable request record'); END;
CREATE TRIGGER trg_immutable_channel_snapshot_update BEFORE UPDATE ON request_channel_api_snapshot
BEGIN SELECT RAISE(ABORT, 'request_channel_api_snapshot is immutable'); END;
CREATE TRIGGER trg_immutable_channel_snapshot_delete BEFORE DELETE ON request_channel_api_snapshot
BEGIN SELECT RAISE(ABORT, 'request_channel_api_snapshot is immutable'); END;
