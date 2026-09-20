-- R10.1 channel baseline. Bootstrap wraps it for the admitted in-place legacy transition.
-- Channel API declarations remain code-owned; this table stores request facts only.

CREATE TABLE provider (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    current_version_id BIGINT NOT NULL CHECK (current_version_id > 0),
    provider_key TEXT NOT NULL CHECK (length(provider_key) BETWEEN 1 AND 120),
    current_name TEXT NOT NULL CHECK (length(current_name) BETWEEN 1 AND 120),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    deleted_at BIGINT CHECK (deleted_at IS NULL OR deleted_at >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at),
    UNIQUE (id, current_version_id)
);

CREATE UNIQUE INDEX uq_provider_live_key ON provider(provider_key) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_provider_live_name ON provider(current_name) WHERE deleted_at IS NULL;

CREATE TABLE provider_version (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    provider_id BIGINT NOT NULL CHECK (provider_id > 0),
    version_no BIGINT NOT NULL CHECK (version_no > 0),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    is_enabled BOOLEAN NOT NULL,
    credential_selection_mode TEXT NOT NULL CHECK (credential_selection_mode IN ('QUEUE', 'RANDOM')),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    channel_type TEXT NOT NULL CHECK (channel_type IN ('OPENAI', 'ANTHROPIC', 'GEMINI', 'VERTEX_AI', 'OPENAI_COMPATIBLE', 'RESPONSES_COMPATIBLE', 'ANTHROPIC_COMPATIBLE', 'GEMINI_COMPATIBLE')),
    config_structure_version INTEGER NOT NULL CHECK (config_structure_version = 1),
    config_json TEXT NOT NULL CHECK (octet_length(config_json) <= 8192 AND jsonb_typeof(config_json::jsonb) = 'object'),
    UNIQUE (provider_id, version_no),
    UNIQUE (provider_id, id),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    UNIQUE (provider_id, id, channel_type)
);

ALTER TABLE provider ADD CONSTRAINT fk_provider_current_version
    FOREIGN KEY (id, current_version_id) REFERENCES provider_version(provider_id, id)
    ON DELETE NO ACTION ON UPDATE RESTRICT DEFERRABLE INITIALLY DEFERRED;

CREATE TABLE provider_credential (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    provider_id BIGINT NOT NULL CHECK (provider_id > 0),
    description TEXT CHECK (description IS NULL OR length(description) <= 500),
    key_prefix TEXT NOT NULL CHECK (length(key_prefix) BETWEEN 1 AND 64),
    key_last4 TEXT NOT NULL CHECK (length(key_last4) BETWEEN 1 AND 4),
    secret_ciphertext BYTEA,
    secret_nonce BYTEA,
    secret_format_version INTEGER,
    secret_key_fingerprint TEXT,
    secret_hmac TEXT,
    is_enabled BOOLEAN NOT NULL,
    deleted_at BIGINT CHECK (deleted_at IS NULL OR deleted_at >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at),
    credential_form TEXT NOT NULL CHECK (credential_form IN ('API_KEY', 'VERTEX_SERVICE_ACCOUNT')),
    UNIQUE (provider_id, id),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK (
        (deleted_at IS NULL AND secret_ciphertext IS NOT NULL AND secret_nonce IS NOT NULL
            AND secret_format_version IS NOT NULL AND secret_format_version > 0
            AND secret_key_fingerprint IS NOT NULL AND secret_hmac IS NOT NULL)
        OR
        (deleted_at IS NOT NULL AND is_enabled = FALSE AND secret_ciphertext IS NULL AND secret_nonce IS NULL
            AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL AND secret_hmac IS NULL)
    ),
    UNIQUE (provider_id, id, credential_form)
);

CREATE TABLE rate_card (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    name_key TEXT NOT NULL UNIQUE CHECK (length(name_key) BETWEEN 1 AND 120),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    description TEXT CHECK (description IS NULL OR length(description) <= 1000),
    model_kind TEXT NOT NULL CHECK (model_kind IN ('CHAT', 'EMBEDDING', 'RERANK')),
    currency_code TEXT NOT NULL CHECK (currency_code IN ('CNY', 'USD', 'JPY', 'EUR', 'GBP')),
    archived_at BIGINT CHECK (archived_at IS NULL OR archived_at >= 0),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at),
    UNIQUE (id, model_kind)
);

CREATE TABLE model (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    provider_id BIGINT NOT NULL CHECK (provider_id > 0),
    current_version_id BIGINT NOT NULL CHECK (current_version_id > 0),
    current_public_name TEXT NOT NULL CHECK (length(current_public_name) BETWEEN 1 AND 255),
    model_kind TEXT NOT NULL CHECK (model_kind IN ('CHAT', 'EMBEDDING', 'RERANK')),
    billing_mode TEXT NOT NULL CHECK (billing_mode IN ('FREE', 'METERED')),
    current_rate_card_id BIGINT CHECK (current_rate_card_id IS NULL OR current_rate_card_id > 0),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    deleted_at BIGINT CHECK (deleted_at IS NULL OR deleted_at >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at),
    UNIQUE (provider_id, id),
    UNIQUE (id, current_version_id),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (current_rate_card_id, model_kind) REFERENCES rate_card(id, model_kind) ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE UNIQUE INDEX uq_model_live_public_name ON model(provider_id, current_public_name) WHERE deleted_at IS NULL;

CREATE TABLE model_version (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    model_id BIGINT NOT NULL CHECK (model_id > 0),
    provider_id BIGINT NOT NULL CHECK (provider_id > 0),
    version_no BIGINT NOT NULL CHECK (version_no > 0),
    public_name TEXT NOT NULL CHECK (length(public_name) BETWEEN 1 AND 255),
    upstream_model_name TEXT NOT NULL CHECK (length(upstream_model_name) BETWEEN 1 AND 1024),
    is_enabled BOOLEAN NOT NULL,
    direct_access_enabled BOOLEAN NOT NULL,
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    UNIQUE (model_id, version_no),
    UNIQUE (model_id, id),
    UNIQUE (id, provider_id),
    FOREIGN KEY (provider_id, model_id) REFERENCES model(provider_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

ALTER TABLE model ADD CONSTRAINT fk_model_current_version
    FOREIGN KEY (id, current_version_id) REFERENCES model_version(model_id, id)
    ON DELETE NO ACTION ON UPDATE RESTRICT DEFERRABLE INITIALLY DEFERRED;

CREATE TABLE api_key (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    current_version_id BIGINT NOT NULL CHECK (current_version_id > 0),
    current_name TEXT NOT NULL CHECK (length(current_name) BETWEEN 1 AND 120),
    description TEXT CHECK (description IS NULL OR length(description) <= 500),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    deleted_at BIGINT CHECK (deleted_at IS NULL OR deleted_at >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at),
    UNIQUE (id, current_version_id)
);

CREATE UNIQUE INDEX uq_api_key_live_name ON api_key(current_name) WHERE deleted_at IS NULL;

CREATE TABLE api_key_version (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    api_key_id BIGINT NOT NULL CHECK (api_key_id > 0),
    version_no BIGINT NOT NULL CHECK (version_no > 0),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    is_enabled BOOLEAN NOT NULL,
    expires_at BIGINT CHECK (expires_at IS NULL OR expires_at >= 0),
    default_action TEXT NOT NULL CHECK (default_action IN ('ALLOW', 'DENY')),
    rate_limit_rpm INTEGER CHECK (rate_limit_rpm IS NULL OR rate_limit_rpm > 0),
    max_concurrent_requests INTEGER CHECK (max_concurrent_requests IS NULL OR max_concurrent_requests > 0),
    quota_daily_requests BIGINT CHECK (quota_daily_requests IS NULL OR quota_daily_requests >= 0),
    quota_daily_tokens BIGINT CHECK (quota_daily_tokens IS NULL OR quota_daily_tokens >= 0),
    quota_monthly_tokens BIGINT CHECK (quota_monthly_tokens IS NULL OR quota_monthly_tokens >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    UNIQUE (api_key_id, version_no),
    UNIQUE (api_key_id, id),
    FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

ALTER TABLE api_key ADD CONSTRAINT fk_api_key_current_version
    FOREIGN KEY (id, current_version_id) REFERENCES api_key_version(api_key_id, id)
    ON DELETE NO ACTION ON UPDATE RESTRICT DEFERRABLE INITIALLY DEFERRED;

CREATE TABLE api_key_credential (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    api_key_id BIGINT NOT NULL CHECK (api_key_id > 0),
    api_key_hash TEXT,
    key_prefix TEXT NOT NULL CHECK (length(key_prefix) BETWEEN 1 AND 64),
    key_last4 TEXT NOT NULL CHECK (length(key_last4) BETWEEN 1 AND 4),
    secret_ciphertext BYTEA,
    secret_nonce BYTEA,
    secret_format_version INTEGER,
    secret_key_fingerprint TEXT,
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    revoked_at BIGINT CHECK (revoked_at IS NULL OR revoked_at >= created_at),
    UNIQUE (api_key_id, id),
    FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK (
        (revoked_at IS NULL AND api_key_hash IS NOT NULL AND (
            (secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL) OR
            (secret_ciphertext IS NOT NULL AND secret_nonce IS NOT NULL AND secret_format_version IS NOT NULL
                AND secret_format_version > 0 AND secret_key_fingerprint IS NOT NULL)))
        OR
        (revoked_at IS NOT NULL AND api_key_hash IS NULL AND secret_ciphertext IS NULL AND secret_nonce IS NULL
            AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL)
    )
);

CREATE UNIQUE INDEX uq_api_key_active_credential ON api_key_credential(api_key_id) WHERE revoked_at IS NULL;

CREATE UNIQUE INDEX uq_api_key_active_hash ON api_key_credential(api_key_hash) WHERE api_key_hash IS NOT NULL;

CREATE TABLE api_key_quota_rollup (
    api_key_id BIGINT NOT NULL CHECK (api_key_id > 0),
    window_kind TEXT NOT NULL CHECK (window_kind IN ('DAY', 'MONTH')),
    window_start BIGINT NOT NULL CHECK (window_start >= 0),
    request_count BIGINT NOT NULL CHECK (request_count >= 0),
    known_token_lower_bound BIGINT NOT NULL CHECK (known_token_lower_bound >= 0),
    token_usage_gap_count BIGINT NOT NULL CHECK (token_usage_gap_count >= 0),
    CHECK (token_usage_gap_count <= request_count),
    PRIMARY KEY (api_key_id, window_kind, window_start),
    FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE INDEX idx_api_key_quota_current_window
ON api_key_quota_rollup(window_kind, window_start, api_key_id);

CREATE TABLE logical_model (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    current_version_id BIGINT NOT NULL CHECK (current_version_id > 0),
    current_public_name TEXT NOT NULL CHECK (length(current_public_name) BETWEEN 1 AND 255),
    model_kind TEXT NOT NULL CHECK (model_kind IN ('CHAT', 'EMBEDDING', 'RERANK')),
    description TEXT CHECK (description IS NULL OR length(description) <= 500),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    deleted_at BIGINT CHECK (deleted_at IS NULL OR deleted_at >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at),
    UNIQUE (id, current_version_id)
);

CREATE UNIQUE INDEX uq_logical_model_live_public_name ON logical_model(current_public_name) WHERE deleted_at IS NULL;

CREATE TABLE logical_model_version (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    logical_model_id BIGINT NOT NULL CHECK (logical_model_id > 0),
    version_no BIGINT NOT NULL CHECK (version_no > 0),
    public_name TEXT NOT NULL CHECK (length(public_name) BETWEEN 1 AND 255),
    target_model_id BIGINT NOT NULL CHECK (target_model_id > 0),
    is_enabled BOOLEAN NOT NULL,
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    UNIQUE (logical_model_id, version_no),
    UNIQUE (logical_model_id, id),
    FOREIGN KEY (logical_model_id) REFERENCES logical_model(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (target_model_id) REFERENCES model(id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

ALTER TABLE logical_model ADD CONSTRAINT fk_logical_model_current_version
    FOREIGN KEY (id, current_version_id) REFERENCES logical_model_version(logical_model_id, id)
    ON DELETE NO ACTION ON UPDATE RESTRICT DEFERRABLE INITIALLY DEFERRED;

CREATE TABLE api_key_version_acl_rule (
    api_key_version_id BIGINT NOT NULL CHECK (api_key_version_id > 0),
    rule_order INTEGER NOT NULL CHECK (rule_order > 0),
    is_enabled BOOLEAN NOT NULL,
    effect TEXT NOT NULL CHECK (effect IN ('ALLOW', 'DENY')),
    target_kind TEXT NOT NULL CHECK (target_kind IN ('PROVIDER', 'MODEL', 'LOGICAL_MODEL')),
    provider_id BIGINT CHECK (provider_id IS NULL OR provider_id > 0),
    model_id BIGINT CHECK (model_id IS NULL OR model_id > 0),
    logical_model_id BIGINT CHECK (logical_model_id IS NULL OR logical_model_id > 0),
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

CREATE TABLE request_patch_variant (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    model_id BIGINT CHECK (model_id IS NULL OR model_id > 0),
    current_version_id BIGINT NOT NULL CHECK (current_version_id > 0),
    current_suffix TEXT CHECK (current_suffix IS NULL OR length(current_suffix) BETWEEN 1 AND 64),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    deleted_at BIGINT CHECK (deleted_at IS NULL OR deleted_at >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at),
    provider_id BIGINT NOT NULL CHECK (provider_id > 0),
    request_contract TEXT NOT NULL CHECK (request_contract IN ('CHAT_COMPLETIONS', 'RESPONSES', 'ANTHROPIC_MESSAGES', 'GEMINI_GENERATE_CONTENT')),
    UNIQUE (id, current_version_id),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (provider_id, model_id) REFERENCES model(provider_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE UNIQUE INDEX uq_patch_provider_base ON request_patch_variant(provider_id, request_contract) WHERE model_id IS NULL AND current_suffix IS NULL AND deleted_at IS NULL;

CREATE UNIQUE INDEX uq_patch_provider_suffix ON request_patch_variant(provider_id, request_contract, current_suffix) WHERE model_id IS NULL AND current_suffix IS NOT NULL AND deleted_at IS NULL;

CREATE UNIQUE INDEX uq_patch_model_base ON request_patch_variant(provider_id, request_contract, model_id) WHERE model_id IS NOT NULL AND current_suffix IS NULL AND deleted_at IS NULL;

CREATE UNIQUE INDEX uq_patch_model_suffix ON request_patch_variant(provider_id, request_contract, model_id, current_suffix) WHERE model_id IS NOT NULL AND current_suffix IS NOT NULL AND deleted_at IS NULL;

CREATE TABLE request_patch_variant_version (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    variant_id BIGINT NOT NULL CHECK (variant_id > 0),
    version_no BIGINT NOT NULL CHECK (version_no > 0),
    suffix TEXT CHECK (suffix IS NULL OR length(suffix) BETWEEN 1 AND 64),
    is_enabled BOOLEAN NOT NULL,
    expose_in_models BOOLEAN NOT NULL,
    rules_schema_version SMALLINT NOT NULL CHECK (rules_schema_version > 0),
    rules_payload TEXT NOT NULL CHECK (octet_length(rules_payload) <= 9592320),
    payload_hash BYTEA NOT NULL CHECK (octet_length(payload_hash) = 32),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    UNIQUE (variant_id, version_no),
    UNIQUE (variant_id, id),
    FOREIGN KEY (variant_id) REFERENCES request_patch_variant(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK (expose_in_models = FALSE OR (is_enabled = TRUE AND suffix IS NOT NULL))
);

ALTER TABLE request_patch_variant ADD CONSTRAINT fk_patch_current_version
    FOREIGN KEY (id, current_version_id) REFERENCES request_patch_variant_version(variant_id, id)
    ON DELETE NO ACTION ON UPDATE RESTRICT DEFERRABLE INITIALLY DEFERRED;

CREATE TABLE rate_card_version (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    rate_card_id BIGINT NOT NULL CHECK (rate_card_id > 0),
    version_no BIGINT NOT NULL CHECK (version_no > 0),
    effective_from BIGINT NOT NULL CHECK (effective_from >= 0),
    pricing_schema_version SMALLINT NOT NULL CHECK (pricing_schema_version > 0),
    pricing_payload TEXT NOT NULL CHECK (octet_length(pricing_payload) <= 154368),
    payload_hash BYTEA NOT NULL CHECK (octet_length(payload_hash) = 32),
    cancelled_at BIGINT CHECK (cancelled_at IS NULL OR cancelled_at >= 0),
    cancellation_reason TEXT CHECK (cancellation_reason IS NULL OR length(cancellation_reason) BETWEEN 1 AND 500),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    UNIQUE (rate_card_id, version_no),
    UNIQUE (rate_card_id, id),
    FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK ((cancelled_at IS NULL) = (cancellation_reason IS NULL)),
    CHECK (cancelled_at IS NULL OR (cancelled_at >= created_at AND cancelled_at < effective_from))
);

CREATE UNIQUE INDEX uq_rate_card_effective_live ON rate_card_version(rate_card_id, effective_from) WHERE cancelled_at IS NULL;

CREATE INDEX idx_rate_card_effective ON rate_card_version(rate_card_id, effective_from DESC);

CREATE TABLE pricing_adjustment (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    model_id BIGINT NOT NULL CHECK (model_id > 0),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    description TEXT CHECK (description IS NULL OR length(description) <= 1000),
    factor_ppm BIGINT NOT NULL CHECK (factor_ppm BETWEEN 0 AND 10000000),
    starts_at BIGINT NOT NULL CHECK (starts_at >= 0),
    ends_at BIGINT NOT NULL CHECK (ends_at > starts_at),
    stopped_at BIGINT CHECK (stopped_at IS NULL OR (stopped_at >= starts_at AND stopped_at < ends_at)),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE INDEX idx_pricing_adjustment_model_window ON pricing_adjustment(model_id, starts_at, ends_at);

CREATE TABLE request_record (
    record_id BIGINT PRIMARY KEY CHECK (record_id > 0),
    request_id TEXT NOT NULL UNIQUE CHECK (length(request_id) BETWEEN 1 AND 64),
    client_request_id TEXT CHECK (client_request_id IS NULL OR length(client_request_id) BETWEEN 1 AND 255),
    api_key_id BIGINT NOT NULL CHECK (api_key_id > 0),
    api_key_version_id BIGINT NOT NULL CHECK (api_key_version_id > 0),
    api_key_credential_id BIGINT NOT NULL CHECK (api_key_credential_id > 0),
    logical_model_id BIGINT CHECK (logical_model_id IS NULL OR logical_model_id > 0),
    logical_model_version_id BIGINT CHECK (logical_model_version_id IS NULL OR logical_model_version_id > 0),
    provider_id BIGINT CHECK (provider_id IS NULL OR provider_id > 0),
    provider_version_id BIGINT CHECK (provider_version_id IS NULL OR provider_version_id > 0),
    model_id BIGINT CHECK (model_id IS NULL OR model_id > 0),
    model_version_id BIGINT CHECK (model_version_id IS NULL OR model_version_id > 0),
    provider_credential_id BIGINT CHECK (provider_credential_id IS NULL OR provider_credential_id > 0),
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
    received_at BIGINT NOT NULL CHECK (received_at >= 0),
    persisted_at BIGINT NOT NULL CHECK (persisted_at >= received_at),
    total_duration_ms BIGINT NOT NULL CHECK (total_duration_ms >= 0),
    upstream_request_sent_after_ms BIGINT CHECK (upstream_request_sent_after_ms IS NULL OR upstream_request_sent_after_ms BETWEEN 0 AND total_duration_ms),
    first_response_body_after_ms BIGINT CHECK (first_response_body_after_ms IS NULL OR first_response_body_after_ms BETWEEN 0 AND total_duration_ms),
    first_token_after_ms BIGINT CHECK (first_token_after_ms IS NULL OR first_token_after_ms BETWEEN 0 AND total_duration_ms),
    channel_snapshot_record_id BIGINT CHECK (channel_snapshot_record_id IS NULL OR (channel_snapshot_record_id > 0)),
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
    CHECK (requested_model_variant <> 'SUFFIX' OR operation = 'GENERATION')
);

CREATE TABLE request_channel_api_snapshot (
    request_record_id BIGINT NOT NULL CHECK (request_record_id > 0) PRIMARY KEY,
    provider_id BIGINT NOT NULL CHECK (provider_id > 0),
    provider_version_id BIGINT NOT NULL CHECK (provider_version_id > 0),
    model_id BIGINT NOT NULL CHECK (model_id > 0),
    model_version_id BIGINT NOT NULL CHECK (model_version_id > 0),
    channel_type TEXT NOT NULL CHECK (channel_type IN ('OPENAI', 'ANTHROPIC', 'GEMINI', 'VERTEX_AI', 'OPENAI_COMPATIBLE', 'RESPONSES_COMPATIBLE', 'ANTHROPIC_COMPATIBLE', 'GEMINI_COMPATIBLE')),
    api_id TEXT NOT NULL,
    request_contract TEXT NOT NULL,
    rules_version INTEGER NOT NULL CHECK (rules_version = 1),
    selection_reason TEXT NOT NULL CHECK (selection_reason IN ('ONLY_LEGAL_API', 'LOWEST_LOSS', 'PROTOCOL_MATCH', 'CHANNEL_DEFAULT')),
    provider_credential_id BIGINT CHECK (provider_credential_id IS NULL OR (provider_credential_id > 0)),
    credential_form TEXT CHECK (credential_form IS NULL OR credential_form IN ('API_KEY', 'VERTEX_SERVICE_ACCOUNT')),
    credential_key_prefix TEXT CHECK (credential_key_prefix IS NULL OR length(credential_key_prefix) BETWEEN 1 AND 16),
    credential_key_last4 TEXT CHECK (credential_key_last4 IS NULL OR length(credential_key_last4) BETWEEN 1 AND 4),
    patch_snapshot_schema_version INTEGER CHECK (patch_snapshot_schema_version IS NULL OR (patch_snapshot_schema_version = 1)),
    patch_snapshot_payload TEXT CHECK (patch_snapshot_payload IS NULL OR (octet_length(patch_snapshot_payload) <= 4096 AND jsonb_typeof(patch_snapshot_payload::jsonb) = 'object')),
    patch_snapshot_sha256 BYTEA CHECK (patch_snapshot_sha256 IS NULL OR (octet_length(patch_snapshot_sha256) = 32)),
    actual_upstream_method TEXT CHECK (actual_upstream_method IS NULL OR length(actual_upstream_method) > 0),
    actual_upstream_url TEXT CHECK (actual_upstream_url IS NULL OR octet_length(actual_upstream_url) <= 4096),
    actual_upstream_url_truncated BOOLEAN,
    actual_upstream_url_original_bytes BIGINT CHECK (actual_upstream_url_original_bytes IS NULL OR (actual_upstream_url_original_bytes >= 0)),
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
    CHECK (actual_upstream_url IS NULL OR actual_upstream_url_original_bytes >= octet_length(actual_upstream_url))
);
ALTER TABLE request_record ADD CONSTRAINT fk_request_channel_api_snapshot
    FOREIGN KEY (channel_snapshot_record_id) REFERENCES request_channel_api_snapshot(request_record_id)
    ON DELETE NO ACTION ON UPDATE RESTRICT DEFERRABLE INITIALLY DEFERRED;

CREATE INDEX idx_request_record_received_keyset ON request_record(received_at DESC, record_id DESC);

CREATE INDEX idx_request_record_api_key_time ON request_record(api_key_id, received_at DESC, record_id DESC);

CREATE TABLE request_record_detail (
    request_record_id BIGINT PRIMARY KEY CHECK (request_record_id > 0),
    evidence_schema_version INTEGER NOT NULL CHECK (evidence_schema_version = 15),
    evidence_content_sha256 BYTEA NOT NULL CHECK (octet_length(evidence_content_sha256) = 32),
    client_ip TEXT CHECK (client_ip IS NULL OR length(client_ip) BETWEEN 1 AND 45),
    downstream_route_id TEXT NOT NULL CHECK (downstream_route_id IN ('OPENAI_CHAT_COMPLETIONS', 'OPENAI_EMBEDDINGS', 'OPENAI_RERANK', 'OPENAI_MODELS', 'RESPONSES_CREATE', 'RESPONSES_MODELS', 'ANTHROPIC_MESSAGES', 'ANTHROPIC_COUNT_TOKENS', 'ANTHROPIC_MODELS', 'GEMINI_GENERATE_CONTENT', 'GEMINI_STREAM_GENERATE_CONTENT', 'GEMINI_EMBED_CONTENT', 'GEMINI_BATCH_EMBED_CONTENT', 'GEMINI_COUNT_TOKENS', 'GEMINI_MODELS')),
    base_requested_model_name TEXT CHECK (base_requested_model_name IS NULL OR length(base_requested_model_name) BETWEEN 1 AND 1024),
    resolved_patch_suffix TEXT CHECK (resolved_patch_suffix IS NULL OR length(resolved_patch_suffix) BETWEEN 1 AND 64),
    upstream_outcome TEXT NOT NULL CHECK (upstream_outcome IN ('NOT_DISPATCHED', 'SUCCEEDED', 'FAILED', 'INDETERMINATE')),
    actual_response_mode TEXT NOT NULL CHECK (actual_response_mode IN ('NOT_FORMED', 'NON_STREAMING', 'STREAMING')),
    upstream_http_status INTEGER CHECK (upstream_http_status IS NULL OR upstream_http_status BETWEEN 100 AND 599),
    downstream_http_status INTEGER CHECK (downstream_http_status IS NULL OR downstream_http_status BETWEEN 100 AND 599),
    error_http_status INTEGER CHECK (error_http_status IS NULL OR error_http_status BETWEEN 100 AND 599),
    timeout_phase TEXT CHECK (timeout_phase IS NULL OR timeout_phase IN ('connect', 'request_send', 'first_byte', 'response_idle', 'total')),
    retry_after_seconds BIGINT CHECK (retry_after_seconds IS NULL OR retry_after_seconds >= 0),
    error_summary TEXT CHECK (error_summary IS NULL OR octet_length(error_summary) <= 1024),
    error_summary_truncated BOOLEAN,
    error_summary_original_bytes BIGINT CHECK (error_summary_original_bytes IS NULL OR error_summary_original_bytes >= 0),
    upstream_request_sent_at BIGINT CHECK (upstream_request_sent_at IS NULL OR upstream_request_sent_at >= 0),
    upstream_response_headers_after_ms BIGINT CHECK (upstream_response_headers_after_ms IS NULL OR upstream_response_headers_after_ms >= 0),
    upstream_first_body_chunk_after_ms BIGINT CHECK (upstream_first_body_chunk_after_ms IS NULL OR upstream_first_body_chunk_after_ms >= 0),
    max_upstream_response_idle_ms BIGINT CHECK (max_upstream_response_idle_ms IS NULL OR max_upstream_response_idle_ms >= 0),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    CHECK ((error_summary IS NULL) = (error_summary_truncated IS NULL)),
    CHECK ((error_summary IS NULL) = (error_summary_original_bytes IS NULL)),
    CHECK (error_summary IS NULL OR error_summary_original_bytes >= octet_length(error_summary))
);

CREATE FUNCTION validate_request_detail_dispatch_shape() RETURNS trigger AS $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM request_record AS r
        WHERE r.record_id = NEW.request_record_id
          AND ((r.upstream_request_sent_after_ms IS NULL) = (NEW.upstream_request_sent_at IS NULL))
    ) THEN
        RAISE EXCEPTION 'request dispatch wall-clock/offset shape mismatch';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_request_detail_dispatch_shape
BEFORE INSERT ON request_record_detail
FOR EACH ROW EXECUTE FUNCTION validate_request_detail_dispatch_shape();

CREATE TABLE request_diagnostic (
    request_record_id BIGINT PRIMARY KEY CHECK (request_record_id > 0),
    payload_schema_version INTEGER NOT NULL CHECK (payload_schema_version = 2),
    timeline_payload TEXT NOT NULL CHECK (octet_length(timeline_payload) <= 262144),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE TABLE request_transform_segment_projection (
    request_record_id BIGINT NOT NULL CHECK (request_record_id > 0),
    segment TEXT NOT NULL CHECK (segment IN ('REQUEST', 'RESPONSE', 'STREAM_RESPONSE')),
    highest_outcome TEXT NOT NULL CHECK (highest_outcome IN ('EXACT', 'LOSSY', 'FAILED')),
    PRIMARY KEY (request_record_id, segment),
    FOREIGN KEY (request_record_id) REFERENCES request_diagnostic(request_record_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE TABLE request_transform_issue_projection (
    request_record_id BIGINT NOT NULL CHECK (request_record_id > 0),
    segment TEXT NOT NULL CHECK (segment IN ('REQUEST', 'RESPONSE', 'STREAM_RESPONSE')),
    issue_ordinal INTEGER NOT NULL CHECK (issue_ordinal BETWEEN 1 AND 32),
    outcome TEXT NOT NULL CHECK (outcome IN ('LOSSY', 'FAILED')),
    action TEXT NOT NULL CHECK (length(action) BETWEEN 1 AND 128),
    reason_code TEXT NOT NULL CHECK (length(reason_code) BETWEEN 1 AND 128),
    failure_origin TEXT CHECK (failure_origin IS NULL OR length(failure_origin) BETWEEN 1 AND 128),
    occurrence_count BIGINT NOT NULL CHECK (occurrence_count > 0),
    PRIMARY KEY (request_record_id, segment, issue_ordinal),
    FOREIGN KEY (request_record_id, segment) REFERENCES request_transform_segment_projection(request_record_id, segment) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE INDEX idx_transform_segment_outcome ON request_transform_segment_projection(segment, highest_outcome, request_record_id);

CREATE INDEX idx_transform_issue_reason ON request_transform_issue_projection(segment, reason_code, action, request_record_id);

CREATE TABLE request_artifact (
    request_record_id BIGINT NOT NULL CHECK (request_record_id > 0),
    artifact_kind TEXT NOT NULL CHECK (artifact_kind IN ('DOWNSTREAM_REQUEST', 'UPSTREAM_REQUEST', 'UPSTREAM_RESPONSE', 'DOWNSTREAM_RESPONSE')),
    capture_outcome TEXT NOT NULL CHECK (capture_outcome IN ('COMPLETE', 'PARTIAL', 'FAILED')),
    storage_backend TEXT CHECK (storage_backend IS NULL OR storage_backend IN ('LOCAL', 'S3')),
    object_state TEXT NOT NULL CHECK (object_state IN ('PRESENT', 'NOT_CREATED', 'MISSING', 'CORRUPT')),
    object_state_updated_at BIGINT NOT NULL CHECK (object_state_updated_at >= 0),
    last_verified_at BIGINT CHECK (last_verified_at IS NULL OR last_verified_at >= 0),
    manifest_schema_version SMALLINT NOT NULL CHECK (manifest_schema_version = 4),
    manifest_payload TEXT NOT NULL CHECK (octet_length(manifest_payload) BETWEEN 1 AND 16384),
    manifest_sha256 BYTEA NOT NULL CHECK (octet_length(manifest_sha256) = 32),
    CHECK ((capture_outcome IN ('COMPLETE', 'PARTIAL') AND storage_backend IS NOT NULL AND object_state IN ('PRESENT', 'MISSING', 'CORRUPT'))
        OR (capture_outcome = 'FAILED' AND storage_backend IS NULL AND object_state = 'NOT_CREATED' AND last_verified_at IS NULL)),
    PRIMARY KEY (request_record_id, artifact_kind),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE INDEX idx_request_artifact_reconcile ON request_artifact(object_state, request_record_id, artifact_kind);

CREATE INDEX idx_request_artifact_backend ON request_artifact(storage_backend, request_record_id);

CREATE TABLE usage_fact (
    request_record_id BIGINT PRIMARY KEY CHECK (request_record_id > 0),
    schema_version SMALLINT NOT NULL CHECK (schema_version = 1),
    billability SMALLINT NOT NULL CHECK (billability IN (0, 1)),
    completeness SMALLINT NOT NULL CHECK (completeness IN (0, 1, 2)),
    finality SMALLINT NOT NULL CHECK (finality IN (0, 1)),
    token_uncached_input_quantity BIGINT,
    token_uncached_input_source SMALLINT,
    token_cache_write_quantity BIGINT,
    token_cache_write_source SMALLINT,
    token_cache_read_quantity BIGINT,
    token_cache_read_source SMALLINT,
    token_output_quantity BIGINT,
    token_output_source SMALLINT,
    image_input_count_quantity BIGINT,
    image_input_count_source SMALLINT,
    image_output_count_quantity BIGINT,
    image_output_count_source SMALLINT,
    reasoning_output_tokens_quantity BIGINT,
    reasoning_output_tokens_source SMALLINT,
    image_input_tokens_quantity BIGINT,
    image_input_tokens_source SMALLINT,
    image_output_tokens_quantity BIGINT,
    image_output_tokens_source SMALLINT,
    known_token_lower_bound BIGINT NOT NULL CHECK (known_token_lower_bound >= 0),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    CHECK ((token_uncached_input_quantity IS NULL AND token_uncached_input_source IS NULL) OR (token_uncached_input_quantity IS NULL AND token_uncached_input_source = 0) OR (token_uncached_input_quantity >= 0 AND token_uncached_input_source IN (1, 2))),
    CHECK ((token_cache_write_quantity IS NULL AND token_cache_write_source IS NULL) OR (token_cache_write_quantity IS NULL AND token_cache_write_source = 0) OR (token_cache_write_quantity >= 0 AND token_cache_write_source IN (1, 2))),
    CHECK ((token_cache_read_quantity IS NULL AND token_cache_read_source IS NULL) OR (token_cache_read_quantity IS NULL AND token_cache_read_source = 0) OR (token_cache_read_quantity >= 0 AND token_cache_read_source IN (1, 2))),
    CHECK ((token_output_quantity IS NULL AND token_output_source IS NULL) OR (token_output_quantity IS NULL AND token_output_source = 0) OR (token_output_quantity >= 0 AND token_output_source IN (1, 2))),
    CHECK ((image_input_count_quantity IS NULL AND image_input_count_source IS NULL) OR (image_input_count_quantity IS NULL AND image_input_count_source = 0) OR (image_input_count_quantity >= 0 AND image_input_count_source IN (1, 2))),
    CHECK ((image_output_count_quantity IS NULL AND image_output_count_source IS NULL) OR (image_output_count_quantity IS NULL AND image_output_count_source = 0) OR (image_output_count_quantity >= 0 AND image_output_count_source IN (1, 2))),
    CHECK ((reasoning_output_tokens_quantity IS NULL AND reasoning_output_tokens_source IS NULL) OR (reasoning_output_tokens_quantity IS NULL AND reasoning_output_tokens_source = 0) OR (reasoning_output_tokens_quantity >= 0 AND reasoning_output_tokens_source IN (1, 2))),
    CHECK ((image_input_tokens_quantity IS NULL AND image_input_tokens_source IS NULL) OR (image_input_tokens_quantity IS NULL AND image_input_tokens_source = 0) OR (image_input_tokens_quantity >= 0 AND image_input_tokens_source IN (1, 2))),
    CHECK ((image_output_tokens_quantity IS NULL AND image_output_tokens_source IS NULL) OR (image_output_tokens_quantity IS NULL AND image_output_tokens_source = 0) OR (image_output_tokens_quantity >= 0 AND image_output_tokens_source IN (1, 2))),
    CHECK (known_token_lower_bound = COALESCE(token_uncached_input_quantity, 0) + COALESCE(token_cache_write_quantity, 0) + COALESCE(token_cache_read_quantity, 0) + COALESCE(token_output_quantity, 0))
);

CREATE INDEX idx_usage_fact_known_token_lower_bound
ON usage_fact(known_token_lower_bound, request_record_id);

CREATE TABLE cost_fact (
    request_record_id BIGINT PRIMARY KEY CHECK (request_record_id > 0),
    fact_schema_version INTEGER NOT NULL CHECK (fact_schema_version = 3),
    detail_schema_version INTEGER NOT NULL CHECK (detail_schema_version = 2),
    pricing_schema_version SMALLINT CHECK (pricing_schema_version IS NULL OR pricing_schema_version > 0),
    pricing_engine_version INTEGER NOT NULL CHECK (pricing_engine_version = 3),
    billing_mode TEXT NOT NULL CHECK (billing_mode IN ('FREE', 'METERED')),
    non_billable_reason TEXT CHECK (non_billable_reason IS NULL OR non_billable_reason IN ('MODEL_FREE', 'COUNT_TOKENS')),
    rating_status TEXT NOT NULL CHECK (rating_status IN ('RATED', 'PARTIALLY_RATED', 'UNRATED', 'NOT_BILLABLE', 'RATING_FAILED')),
    context_state TEXT CHECK (context_state IS NULL OR context_state IN ('RESOLVED', 'MISSING_BINDING', 'MISSING_EFFECTIVE_VERSION', 'RESOLUTION_FAILED')),
    pricing_at BIGINT CHECK (pricing_at IS NULL OR pricing_at >= 0),
    rate_card_id BIGINT CHECK (rate_card_id IS NULL OR rate_card_id > 0),
    rate_card_version_id BIGINT CHECK (rate_card_version_id IS NULL OR rate_card_version_id > 0),
    selected_price_profile TEXT CHECK (selected_price_profile IS NULL OR selected_price_profile IN ('STANDARD', 'PERIODIC_ALTERNATE')),
    pricing_adjustment_id BIGINT CHECK (pricing_adjustment_id IS NULL OR pricing_adjustment_id > 0),
    currency_code TEXT CHECK (currency_code IS NULL OR currency_code IN ('CNY', 'USD', 'JPY', 'EUR', 'GBP')),
    calculated_amount_picos BIGINT CHECK (calculated_amount_picos IS NULL OR calculated_amount_picos >= 0),
    known_subtotal_amount_picos BIGINT CHECK (known_subtotal_amount_picos IS NULL OR known_subtotal_amount_picos >= 0),
    input_fingerprint BYTEA NOT NULL CHECK (octet_length(input_fingerprint) = 32),
    detail_sha256 BYTEA NOT NULL CHECK (octet_length(detail_sha256) = 32),
    detail_payload TEXT NOT NULL CHECK (octet_length(detail_payload) <= 65536),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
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

CREATE FUNCTION enforce_cost_fact_pricing_at_matches_dispatch() RETURNS trigger AS $$
BEGIN
    IF NEW.pricing_at IS NOT NULL AND NEW.pricing_at IS DISTINCT FROM (
        SELECT upstream_request_sent_at
        FROM request_record_detail
        WHERE request_record_id = NEW.request_record_id
    ) THEN
        RAISE EXCEPTION 'CostFact pricing_at must equal dispatch time';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_cost_fact_pricing_at_matches_dispatch
BEFORE INSERT ON cost_fact
FOR EACH ROW EXECUTE FUNCTION enforce_cost_fact_pricing_at_matches_dispatch();

CREATE TABLE cost_analysis_request_projection (
    request_record_id BIGINT PRIMARY KEY CHECK (request_record_id > 0),
    projection_epoch BIGINT NOT NULL CHECK (projection_epoch > 0),
    source_presence_mask SMALLINT NOT NULL CHECK (source_presence_mask BETWEEN 0 AND 3),
    source_fingerprint BYTEA NOT NULL CHECK (octet_length(source_fingerprint) = 32),
    source_changed_at BIGINT NOT NULL CHECK (source_changed_at >= 0),
    projected_at BIGINT NOT NULL CHECK (projected_at >= source_changed_at),
    cost_event_at BIGINT NOT NULL CHECK (cost_event_at >= 0),
    api_key_id BIGINT NOT NULL CHECK (api_key_id > 0),
    provider_id BIGINT CHECK (provider_id IS NULL OR provider_id > 0),
    model_id BIGINT CHECK (model_id IS NULL OR model_id > 0),
    logical_model_id BIGINT CHECK (logical_model_id IS NULL OR logical_model_id > 0),
    requested_model_namespace TEXT NOT NULL CHECK (requested_model_namespace IN ('PHYSICAL', 'LOGICAL')),
    requested_model_variant TEXT NOT NULL CHECK (requested_model_variant IN ('BASE', 'SUFFIX')),
    downstream_protocol TEXT NOT NULL CHECK (downstream_protocol IN ('OPENAI', 'RESPONSES', 'ANTHROPIC', 'GEMINI')),
    upstream_protocol TEXT CHECK (upstream_protocol IS NULL OR upstream_protocol IN ('OPENAI', 'RESPONSES', 'ANTHROPIC', 'GEMINI')),
    model_kind TEXT CHECK (model_kind IS NULL OR model_kind IN ('CHAT', 'EMBEDDING', 'RERANK')),
    request_status TEXT NOT NULL CHECK (request_status IN ('SUCCESS', 'ERROR', 'CANCELLED')),
    upstream_dispatched BOOLEAN NOT NULL,
    usage_billability SMALLINT CHECK (usage_billability IS NULL OR usage_billability IN (0, 1)),
    usage_completeness SMALLINT CHECK (usage_completeness IS NULL OR usage_completeness IN (0, 1, 2)),
    usage_finality SMALLINT CHECK (usage_finality IS NULL OR usage_finality IN (0, 1)),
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
    request_record_id BIGINT PRIMARY KEY CHECK (request_record_id > 0),
    token_uncached_input_quantity BIGINT,
    token_uncached_input_source SMALLINT,
    token_cache_write_quantity BIGINT,
    token_cache_write_source SMALLINT,
    token_cache_read_quantity BIGINT,
    token_cache_read_source SMALLINT,
    token_output_quantity BIGINT,
    token_output_source SMALLINT,
    image_input_count_quantity BIGINT,
    image_input_count_source SMALLINT,
    image_output_count_quantity BIGINT,
    image_output_count_source SMALLINT,
    reasoning_output_tokens_quantity BIGINT,
    reasoning_output_tokens_source SMALLINT,
    image_input_tokens_quantity BIGINT,
    image_input_tokens_source SMALLINT,
    image_output_tokens_quantity BIGINT,
    image_output_tokens_source SMALLINT,
    calculated_amount_picos BIGINT CHECK (calculated_amount_picos IS NULL OR calculated_amount_picos >= 0),
    known_subtotal_amount_picos BIGINT CHECK (known_subtotal_amount_picos IS NULL OR known_subtotal_amount_picos >= 0),
    detail_schema_version SMALLINT NOT NULL CHECK (detail_schema_version > 0),
    detail_sha256 BYTEA NOT NULL CHECK (octet_length(detail_sha256) = 32),
    detail_payload TEXT NOT NULL CHECK (octet_length(detail_payload) <= 32768),
    FOREIGN KEY (request_record_id) REFERENCES cost_analysis_request_projection(request_record_id) ON DELETE CASCADE ON UPDATE RESTRICT,
    CHECK ((token_uncached_input_quantity IS NULL AND token_uncached_input_source IS NULL) OR (token_uncached_input_quantity IS NULL AND token_uncached_input_source = 0) OR (token_uncached_input_quantity >= 0 AND token_uncached_input_source IN (1, 2))),
    CHECK ((token_cache_write_quantity IS NULL AND token_cache_write_source IS NULL) OR (token_cache_write_quantity IS NULL AND token_cache_write_source = 0) OR (token_cache_write_quantity >= 0 AND token_cache_write_source IN (1, 2))),
    CHECK ((token_cache_read_quantity IS NULL AND token_cache_read_source IS NULL) OR (token_cache_read_quantity IS NULL AND token_cache_read_source = 0) OR (token_cache_read_quantity >= 0 AND token_cache_read_source IN (1, 2))),
    CHECK ((token_output_quantity IS NULL AND token_output_source IS NULL) OR (token_output_quantity IS NULL AND token_output_source = 0) OR (token_output_quantity >= 0 AND token_output_source IN (1, 2))),
    CHECK ((image_input_count_quantity IS NULL AND image_input_count_source IS NULL) OR (image_input_count_quantity IS NULL AND image_input_count_source = 0) OR (image_input_count_quantity >= 0 AND image_input_count_source IN (1, 2))),
    CHECK ((image_output_count_quantity IS NULL AND image_output_count_source IS NULL) OR (image_output_count_quantity IS NULL AND image_output_count_source = 0) OR (image_output_count_quantity >= 0 AND image_output_count_source IN (1, 2))),
    CHECK ((reasoning_output_tokens_quantity IS NULL AND reasoning_output_tokens_source IS NULL) OR (reasoning_output_tokens_quantity IS NULL AND reasoning_output_tokens_source = 0) OR (reasoning_output_tokens_quantity >= 0 AND reasoning_output_tokens_source IN (1, 2))),
    CHECK ((image_input_tokens_quantity IS NULL AND image_input_tokens_source IS NULL) OR (image_input_tokens_quantity IS NULL AND image_input_tokens_source = 0) OR (image_input_tokens_quantity >= 0 AND image_input_tokens_source IN (1, 2))),
    CHECK ((image_output_tokens_quantity IS NULL AND image_output_tokens_source IS NULL) OR (image_output_tokens_quantity IS NULL AND image_output_tokens_source = 0) OR (image_output_tokens_quantity >= 0 AND image_output_tokens_source IN (1, 2)))
);

CREATE TABLE cost_analysis_projection_state (
    id SMALLINT PRIMARY KEY CHECK (id = 1),
    active_epoch BIGINT NOT NULL CHECK (active_epoch > 0),
    mode TEXT NOT NULL CHECK (mode IN ('READY', 'REBUILDING', 'REBUILD_FAILED')),
    health TEXT NOT NULL CHECK (health IN ('HEALTHY', 'DEGRADED')),
    rolling_audit_cursor_request_record_id BIGINT CHECK (rolling_audit_cursor_request_record_id IS NULL OR rolling_audit_cursor_request_record_id > 0),
    source_watermark_at BIGINT CHECK (source_watermark_at IS NULL OR source_watermark_at >= 0),
    projected_watermark_at BIGINT CHECK (projected_watermark_at IS NULL OR projected_watermark_at >= 0),
    last_success_at BIGINT CHECK (last_success_at IS NULL OR last_success_at >= 0),
    last_reconciliation_at BIGINT CHECK (last_reconciliation_at IS NULL OR last_reconciliation_at >= 0),
    last_rebuild_started_at BIGINT CHECK (last_rebuild_started_at IS NULL OR last_rebuild_started_at >= 0),
    last_rebuild_completed_at BIGINT CHECK (last_rebuild_completed_at IS NULL OR last_rebuild_completed_at >= 0),
    last_observed_pending BIGINT NOT NULL CHECK (last_observed_pending >= 0),
    last_observed_scanned BIGINT NOT NULL CHECK (last_observed_scanned >= 0),
    last_observed_repaired BIGINT NOT NULL CHECK (last_observed_repaired >= 0),
    last_observed_failed BIGINT NOT NULL CHECK (last_observed_failed >= 0),
    consecutive_failures BIGINT NOT NULL CHECK (consecutive_failures >= 0),
    last_safe_error_code TEXT CHECK (last_safe_error_code IS NULL OR length(last_safe_error_code) BETWEEN 1 AND 64),
    updated_at BIGINT NOT NULL CHECK (updated_at >= 0),
    CHECK (mode = 'READY' OR health = 'DEGRADED')
);

INSERT INTO cost_analysis_projection_state (
    id, active_epoch, mode, health, rolling_audit_cursor_request_record_id,
    source_watermark_at, projected_watermark_at, last_success_at, last_reconciliation_at,
    last_rebuild_started_at, last_rebuild_completed_at, last_observed_pending,
    last_observed_scanned, last_observed_repaired, last_observed_failed,
    consecutive_failures, last_safe_error_code, updated_at
) VALUES (1, 1, 'READY', 'HEALTHY', NULL, NULL, NULL, NULL, NULL, NULL, NULL, 0, 0, 0, 0, 0, NULL, 0);

CREATE TABLE fx_rate_source_state (
    id SMALLINT PRIMARY KEY CHECK (id = 1),
    automatic_enabled BOOLEAN NOT NULL,
    revision BIGINT NOT NULL CHECK (revision >= 0),
    last_attempt_at BIGINT CHECK (last_attempt_at IS NULL OR last_attempt_at >= 0),
    last_success_at BIGINT CHECK (last_success_at IS NULL OR last_success_at >= 0),
    last_error_code TEXT CHECK (last_error_code IS NULL OR length(last_error_code) BETWEEN 1 AND 64),
    updated_at BIGINT NOT NULL CHECK (updated_at >= 0),
    CHECK (last_attempt_at IS NULL OR updated_at >= last_attempt_at),
    CHECK (last_success_at IS NULL OR updated_at >= last_success_at)
);

INSERT INTO fx_rate_source_state (
    id, automatic_enabled, revision, last_attempt_at, last_success_at, last_error_code, updated_at
) VALUES (1, TRUE, 0, NULL, NULL, NULL, 0);

CREATE TABLE fx_rate_observation (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    kind TEXT NOT NULL CHECK (kind IN ('AUTOMATIC', 'MANUAL')),
    provider TEXT CHECK (provider IS NULL OR provider = 'ECB'),
    provider_date TEXT CHECK (provider_date IS NULL OR length(provider_date) = 10),
    published_at BIGINT CHECK (published_at IS NULL OR published_at >= 0),
    observed_at BIGINT NOT NULL CHECK (observed_at >= 0),
    server_local_date TEXT NOT NULL CHECK (length(server_local_date) = 10),
    idempotency_sha256 BYTEA NOT NULL UNIQUE CHECK (octet_length(idempotency_sha256) = 32),
    raw_sha256 BYTEA CHECK (raw_sha256 IS NULL OR octet_length(raw_sha256) = 32),
    manual_reason TEXT CHECK (manual_reason IS NULL OR length(manual_reason) BETWEEN 1 AND 500),
    CHECK ((kind = 'AUTOMATIC' AND provider = 'ECB' AND provider_date IS NOT NULL AND published_at IS NOT NULL AND raw_sha256 IS NOT NULL AND manual_reason IS NULL)
        OR (kind = 'MANUAL' AND provider IS NULL AND provider_date IS NULL AND published_at IS NULL AND raw_sha256 IS NULL AND manual_reason IS NOT NULL))
);

CREATE INDEX idx_fx_observation_observed ON fx_rate_observation(observed_at, id);

CREATE TABLE fx_rate_fact (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    observation_id BIGINT NOT NULL CHECK (observation_id > 0),
    ordinal SMALLINT NOT NULL CHECK (ordinal BETWEEN 0 AND 9),
    base_currency TEXT NOT NULL CHECK (base_currency IN ('CNY', 'USD', 'JPY', 'EUR', 'GBP')),
    quote_currency TEXT NOT NULL CHECK (quote_currency IN ('CNY', 'USD', 'JPY', 'EUR', 'GBP')),
    rate_numerator BIGINT NOT NULL CHECK (rate_numerator > 0),
    rate_denominator BIGINT NOT NULL CHECK (rate_denominator > 0),
    derivation TEXT NOT NULL CHECK (derivation IN ('DIRECT', 'INVERSE', 'CROSS')),
    parent_fact_id_a BIGINT CHECK (parent_fact_id_a IS NULL OR parent_fact_id_a > 0),
    parent_fact_id_b BIGINT CHECK (parent_fact_id_b IS NULL OR parent_fact_id_b > 0),
    effective_at BIGINT NOT NULL CHECK (effective_at >= 0),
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

CREATE TABLE credit_account (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    api_key_id BIGINT NOT NULL UNIQUE CHECK (api_key_id > 0),
    currency_code TEXT NOT NULL CHECK (currency_code IN ('CNY', 'USD')),
    status TEXT NOT NULL CHECK (status IN ('OPEN', 'CLOSED')),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at),
    closed_at BIGINT CHECK (closed_at IS NULL OR closed_at >= created_at),
    UNIQUE (id, currency_code),
    UNIQUE (api_key_id, id),
    FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK ((status = 'OPEN' AND closed_at IS NULL) OR (status = 'CLOSED' AND closed_at IS NOT NULL))
);

CREATE TABLE credit_balance_projection (
    credit_account_id BIGINT PRIMARY KEY CHECK (credit_account_id > 0),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    available_amount_picos BIGINT NOT NULL,
    consumed_amount_picos BIGINT NOT NULL CHECK (consumed_amount_picos >= 0),
    unknown_exposure_count BIGINT NOT NULL CHECK (unknown_exposure_count >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= 0),
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE TABLE credit_adjustment_receipt (
    operation_id TEXT PRIMARY KEY CHECK (operation_id ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'),
    credit_account_id BIGINT NOT NULL CHECK (credit_account_id > 0),
    operation TEXT NOT NULL CHECK (operation IN ('ADD', 'DEDUCT', 'SET_TO')),
    requested_amount_picos BIGINT NOT NULL CHECK (requested_amount_picos >= 0 AND requested_amount_picos % 1000000 = 0),
    applied_delta_picos BIGINT NOT NULL,
    resulting_available_amount_picos BIGINT NOT NULL,
    balance_revision BIGINT NOT NULL CHECK (balance_revision >= 0),
    reason TEXT NOT NULL CHECK (reason = btrim(reason) AND length(reason) BETWEEN 1 AND 500),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    UNIQUE (credit_account_id, operation_id),
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK ((operation IN ('ADD', 'DEDUCT') AND requested_amount_picos > 0) OR operation = 'SET_TO'),
    CHECK (
        (operation = 'ADD' AND applied_delta_picos = requested_amount_picos) OR
        (operation = 'DEDUCT' AND applied_delta_picos = -requested_amount_picos) OR
        (operation = 'SET_TO' AND resulting_available_amount_picos = requested_amount_picos)
    )
);

CREATE TABLE credit_replenishment_plan (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    credit_account_id BIGINT NOT NULL UNIQUE CHECK (credit_account_id > 0),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    enabled BOOLEAN NOT NULL,
    next_scheduled_at BIGINT CHECK (next_scheduled_at IS NULL OR next_scheduled_at >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at),
    UNIQUE (credit_account_id, id),
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK (enabled = (next_scheduled_at IS NOT NULL))
);

CREATE INDEX idx_replenishment_plan_schedule ON credit_replenishment_plan(enabled, next_scheduled_at, id);

CREATE TABLE credit_replenishment_plan_version (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    plan_id BIGINT NOT NULL CHECK (plan_id > 0),
    version_no BIGINT NOT NULL CHECK (version_no > 0),
    schema_version SMALLINT NOT NULL CHECK (schema_version = 1),
    mode TEXT NOT NULL CHECK (mode IN ('FIXED_GRANT', 'TOP_UP_TO')),
    amount_picos BIGINT NOT NULL CHECK (amount_picos > 0 AND amount_picos % 1000000 = 0),
    cap_amount_picos BIGINT CHECK (cap_amount_picos IS NULL OR (cap_amount_picos > 0 AND cap_amount_picos % 1000000 = 0)),
    interval_kind TEXT NOT NULL CHECK (interval_kind IN ('DAILY', 'WEEKLY', 'MONTHLY')),
    timezone TEXT NOT NULL CHECK (length(timezone) BETWEEN 1 AND 255),
    effective_from BIGINT NOT NULL CHECK (effective_from >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    UNIQUE (plan_id, version_no),
    UNIQUE (plan_id, id),
    FOREIGN KEY (plan_id) REFERENCES credit_replenishment_plan(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK ((mode = 'FIXED_GRANT' AND cap_amount_picos IS NOT NULL AND cap_amount_picos >= amount_picos)
        OR (mode = 'TOP_UP_TO' AND cap_amount_picos IS NULL))
);

CREATE INDEX idx_replenishment_plan_version_effective
    ON credit_replenishment_plan_version(plan_id, effective_from DESC, version_no DESC);

CREATE TABLE credit_replenishment_cycle (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    credit_account_id BIGINT NOT NULL CHECK (credit_account_id > 0),
    plan_id BIGINT NOT NULL CHECK (plan_id > 0),
    plan_version_id BIGINT NOT NULL CHECK (plan_version_id > 0),
    local_cycle_key TEXT NOT NULL CHECK (
        local_cycle_key ~ '^(DAILY|WEEKLY|MONTHLY):[0-9]{4}-[0-9]{2}-[0-9]{2}$'
    ),
    scheduled_at BIGINT NOT NULL CHECK (scheduled_at >= 0),
    balance_before_picos BIGINT NOT NULL,
    granted_amount_picos BIGINT NOT NULL CHECK (granted_amount_picos >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= scheduled_at),
    UNIQUE (plan_id, local_cycle_key),
    UNIQUE (credit_account_id, id),
    FOREIGN KEY (credit_account_id, plan_id) REFERENCES credit_replenishment_plan(credit_account_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (plan_id, plan_version_id) REFERENCES credit_replenishment_plan_version(plan_id, id) ON DELETE RESTRICT ON UPDATE RESTRICT
);

CREATE FUNCTION enforce_credit_replenishment_cycle_contract() RETURNS trigger AS $$
DECLARE
    selected_version_id BIGINT;
    selected_interval TEXT;
    selected_mode TEXT;
    selected_amount NUMERIC;
    selected_cap NUMERIC;
    expected_grant NUMERIC;
BEGIN
    SELECT version.id, version.interval_kind, version.mode,
           version.amount_picos::NUMERIC, version.cap_amount_picos::NUMERIC
      INTO selected_version_id, selected_interval, selected_mode,
           selected_amount, selected_cap
    FROM credit_replenishment_plan_version AS version
    WHERE version.plan_id = NEW.plan_id
      AND version.effective_from <= NEW.scheduled_at
    ORDER BY version.effective_from DESC, version.version_no DESC
    LIMIT 1;
    IF selected_version_id IS NULL OR selected_version_id <> NEW.plan_version_id THEN
        RAISE EXCEPTION 'Cycle must retain the greatest applicable Plan Version';
    END IF;
    IF split_part(NEW.local_cycle_key, ':', 1) <> selected_interval THEN
        RAISE EXCEPTION 'Cycle key interval must match its Plan Version';
    END IF;
    IF NOT EXISTS (
        SELECT 1
        FROM credit_replenishment_plan AS plan
        JOIN credit_account AS account ON account.id = plan.credit_account_id
        WHERE plan.id = NEW.plan_id
          AND plan.credit_account_id = NEW.credit_account_id
          AND plan.enabled
          AND plan.next_scheduled_at = NEW.scheduled_at
          AND account.status = 'OPEN'
    ) THEN
        RAISE EXCEPTION 'Cycle must execute the open enabled Plan due boundary';
    END IF;
    expected_grant := CASE
        WHEN selected_mode = 'FIXED_GRANT' THEN
            LEAST(selected_amount, GREATEST(selected_cap - NEW.balance_before_picos::NUMERIC, 0))
        ELSE
            GREATEST(selected_amount - NEW.balance_before_picos::NUMERIC, 0)
    END;
    IF NEW.granted_amount_picos::NUMERIC <> expected_grant THEN
        RAISE EXCEPTION 'Cycle grant must match its frozen Plan Version and balance';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_credit_replenishment_cycle_contract
BEFORE INSERT ON credit_replenishment_cycle
FOR EACH ROW EXECUTE FUNCTION enforce_credit_replenishment_cycle_contract();

CREATE TABLE credit_settlement (
    request_record_id BIGINT PRIMARY KEY CHECK (request_record_id > 0),
    schema_version SMALLINT NOT NULL CHECK (schema_version = 1),
    api_key_id BIGINT NOT NULL CHECK (api_key_id > 0),
    credit_account_id BIGINT NOT NULL CHECK (credit_account_id > 0),
    fx_rate_fact_id BIGINT NOT NULL CHECK (fx_rate_fact_id > 0),
    status TEXT NOT NULL CHECK (status IN ('SETTLED', 'PARTIALLY_SETTLED', 'UNSETTLED')),
    account_currency_code TEXT NOT NULL CHECK (account_currency_code IN ('CNY', 'USD')),
    converted_amount_picos BIGINT CHECK (converted_amount_picos IS NULL OR converted_amount_picos >= 0),
    failure_reason TEXT CHECK (failure_reason IS NULL OR failure_reason IN ('UNRATED', 'RATING_FAILED', 'FX_CONVERSION_OVERFLOW')),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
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

CREATE FUNCTION enforce_credit_settlement_matches_cost_fx() RETURNS trigger AS $$
BEGIN
    IF NOT EXISTS (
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
    ) THEN
        RAISE EXCEPTION 'CreditSettlement must match its CostFact and frozen FxRateFact';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_credit_settlement_matches_cost_fx
BEFORE INSERT ON credit_settlement
FOR EACH ROW EXECUTE FUNCTION enforce_credit_settlement_matches_cost_fx();

CREATE TABLE credit_transaction (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    credit_account_id BIGINT NOT NULL CHECK (credit_account_id > 0),
    kind TEXT NOT NULL CHECK (kind IN ('OPENING_GRANT', 'PERIODIC_GRANT', 'MANUAL_ADD', 'MANUAL_DEDUCT', 'MANUAL_SET', 'COST_DEBIT')),
    amount_picos BIGINT NOT NULL CHECK (amount_picos <> 0),
    manager_operation_id TEXT,
    request_record_id BIGINT CHECK (request_record_id IS NULL OR request_record_id > 0),
    replenishment_cycle_id BIGINT CHECK (replenishment_cycle_id IS NULL OR replenishment_cycle_id > 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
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

CREATE FUNCTION enforce_credit_transaction_source_amount() RETURNS trigger AS $$
BEGIN
    IF NEW.kind = 'COST_DEBIT' AND NOT EXISTS (
        SELECT 1
        FROM credit_settlement AS settlement
        WHERE settlement.request_record_id = NEW.request_record_id
          AND settlement.credit_account_id = NEW.credit_account_id
          AND settlement.converted_amount_picos > 0
          AND NEW.amount_picos = -settlement.converted_amount_picos
    ) THEN
        RAISE EXCEPTION 'COST_DEBIT must equal its positive CreditSettlement amount';
    END IF;
    IF NEW.kind = 'PERIODIC_GRANT' AND NOT EXISTS (
        SELECT 1
        FROM credit_replenishment_cycle AS cycle
        WHERE cycle.id = NEW.replenishment_cycle_id
          AND cycle.credit_account_id = NEW.credit_account_id
          AND cycle.granted_amount_picos > 0
          AND NEW.amount_picos = cycle.granted_amount_picos
    ) THEN
        RAISE EXCEPTION 'PERIODIC_GRANT must equal its positive Cycle grant';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_credit_transaction_source_amount
BEFORE INSERT ON credit_transaction
FOR EACH ROW EXECUTE FUNCTION enforce_credit_transaction_source_amount();

CREATE UNIQUE INDEX uq_credit_opening_grant ON credit_transaction(credit_account_id) WHERE kind = 'OPENING_GRANT';

CREATE UNIQUE INDEX uq_credit_manager_source ON credit_transaction(manager_operation_id) WHERE manager_operation_id IS NOT NULL;

CREATE UNIQUE INDEX uq_credit_request_source ON credit_transaction(request_record_id) WHERE request_record_id IS NOT NULL;

CREATE UNIQUE INDEX uq_credit_cycle_source ON credit_transaction(replenishment_cycle_id) WHERE replenishment_cycle_id IS NOT NULL;

CREATE INDEX idx_credit_transaction_account_time ON credit_transaction(credit_account_id, created_at, id);

CREATE TABLE manager_credential (
    singleton_id SMALLINT PRIMARY KEY CHECK (singleton_id = 1),
    password_verifier TEXT NOT NULL CHECK (length(password_verifier) BETWEEN 20 AND 1024),
    credential_epoch TEXT NOT NULL CHECK (length(credential_epoch) = 36 AND credential_epoch = lower(credential_epoch)),
    totp_secret_ciphertext BYTEA,
    totp_secret_nonce BYTEA,
    totp_secret_format_version INTEGER,
    totp_secret_key_fingerprint TEXT,
    totp_last_accepted_step BIGINT,
    totp_enabled_at BIGINT,
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at),
    CHECK (
        (totp_secret_ciphertext IS NULL AND totp_secret_nonce IS NULL AND totp_secret_format_version IS NULL
            AND totp_secret_key_fingerprint IS NULL AND totp_last_accepted_step IS NULL AND totp_enabled_at IS NULL)
        OR
        (totp_secret_ciphertext IS NOT NULL AND octet_length(totp_secret_ciphertext) BETWEEN 1 AND 4096
            AND totp_secret_nonce IS NOT NULL AND octet_length(totp_secret_nonce) = 24
            AND totp_secret_format_version IS NOT NULL AND totp_secret_format_version = 1
            AND totp_secret_key_fingerprint IS NOT NULL AND totp_secret_key_fingerprint ~ '^[0-9a-f]{64}$'
            AND totp_last_accepted_step IS NOT NULL
            AND totp_last_accepted_step >= 0 AND totp_enabled_at IS NOT NULL AND totp_enabled_at >= created_at)
    )
);

CREATE TABLE manager_auth_instance (
    id BIGINT PRIMARY KEY CHECK (id > 0),
    current_refresh_jti TEXT NOT NULL UNIQUE CHECK (length(current_refresh_jti) BETWEEN 1 AND 128),
    refresh_generation BIGINT NOT NULL CHECK (refresh_generation >= 0),
    session_version BIGINT NOT NULL CHECK (session_version > 0),
    signing_key_id TEXT NOT NULL CHECK (length(signing_key_id) BETWEEN 1 AND 128),
    credential_epoch TEXT NOT NULL CHECK (length(credential_epoch) = 36 AND credential_epoch = lower(credential_epoch)),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    last_rotated_at BIGINT NOT NULL CHECK (last_rotated_at >= created_at),
    idle_expires_at BIGINT NOT NULL CHECK (idle_expires_at >= last_rotated_at),
    absolute_expires_at BIGINT NOT NULL CHECK (absolute_expires_at >= idle_expires_at),
    revoked_at BIGINT CHECK (revoked_at IS NULL OR revoked_at >= created_at),
    revoked_reason TEXT CHECK (revoked_reason IS NULL OR length(revoked_reason) BETWEEN 1 AND 128),
    CHECK ((revoked_at IS NULL) = (revoked_reason IS NULL))
);

CREATE INDEX idx_manager_auth_idle ON manager_auth_instance(idle_expires_at, id);

CREATE TABLE manager_totp_recovery_code (
    code_id TEXT PRIMARY KEY CHECK (code_id ~ '^[0-9A-HJKMNP-TV-Z]{4}$'),
    code_verifier TEXT NOT NULL CHECK (length(code_verifier) BETWEEN 20 AND 1024),
    created_at BIGINT NOT NULL CHECK (created_at >= 0)
);

CREATE TABLE metric_ingested_request_record (
    request_record_id BIGINT PRIMARY KEY CHECK (request_record_id > 0),
    ingested_at BIGINT NOT NULL CHECK (ingested_at >= 0),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE TABLE metric_request_rollup_minute (
    bucket_start_ms BIGINT NOT NULL CHECK (bucket_start_ms >= 0 AND bucket_start_ms % 60000 = 0),
    scope_type TEXT NOT NULL CHECK (scope_type IN ('GLOBAL', 'API_KEY', 'PROVIDER', 'MODEL', 'PROVIDER_API', 'PROVIDER_CREDENTIAL', 'PROVIDER_MODEL')),
    scope_id TEXT NOT NULL CHECK (length(scope_id) BETWEEN 1 AND 96),
    scope_label TEXT CHECK (scope_label IS NULL OR length(scope_label) BETWEEN 1 AND 255),
    label_received_at BIGINT CHECK (label_received_at IS NULL OR label_received_at >= 0),
    label_request_record_id BIGINT CHECK (label_request_record_id IS NULL OR label_request_record_id > 0),
    request_count BIGINT NOT NULL CHECK (request_count >= 0),
    success_count BIGINT NOT NULL CHECK (success_count >= 0),
    error_count BIGINT NOT NULL CHECK (error_count >= 0),
    cancelled_count BIGINT NOT NULL CHECK (cancelled_count >= 0),
    time_to_first_response_body_sum_ms BIGINT NOT NULL CHECK (time_to_first_response_body_sum_ms >= 0),
    time_to_first_response_body_count BIGINT NOT NULL CHECK (time_to_first_response_body_count >= 0),
    ttft_sum_ms BIGINT NOT NULL CHECK (ttft_sum_ms >= 0),
    ttft_count BIGINT NOT NULL CHECK (ttft_count >= 0),
    total_latency_sum_ms BIGINT NOT NULL CHECK (total_latency_sum_ms >= 0),
    total_latency_count BIGINT NOT NULL CHECK (total_latency_count >= 0),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at),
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
    bucket_start_ms BIGINT NOT NULL CHECK (bucket_start_ms >= 0),
    scope_type TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    token_uncached_input_sum BIGINT NOT NULL CHECK (token_uncached_input_sum >= 0),
    token_uncached_input_known_count BIGINT NOT NULL CHECK (token_uncached_input_known_count >= 0),
    token_cache_write_sum BIGINT NOT NULL CHECK (token_cache_write_sum >= 0),
    token_cache_write_known_count BIGINT NOT NULL CHECK (token_cache_write_known_count >= 0),
    token_cache_read_sum BIGINT NOT NULL CHECK (token_cache_read_sum >= 0),
    token_cache_read_known_count BIGINT NOT NULL CHECK (token_cache_read_known_count >= 0),
    token_output_sum BIGINT NOT NULL CHECK (token_output_sum >= 0),
    token_output_known_count BIGINT NOT NULL CHECK (token_output_known_count >= 0),
    image_input_count_sum BIGINT NOT NULL CHECK (image_input_count_sum >= 0),
    image_input_count_known_count BIGINT NOT NULL CHECK (image_input_count_known_count >= 0),
    image_output_count_sum BIGINT NOT NULL CHECK (image_output_count_sum >= 0),
    image_output_count_known_count BIGINT NOT NULL CHECK (image_output_count_known_count >= 0),
    reasoning_output_tokens_sum BIGINT NOT NULL CHECK (reasoning_output_tokens_sum >= 0),
    reasoning_output_tokens_known_count BIGINT NOT NULL CHECK (reasoning_output_tokens_known_count >= 0),
    image_input_tokens_sum BIGINT NOT NULL CHECK (image_input_tokens_sum >= 0),
    image_input_tokens_known_count BIGINT NOT NULL CHECK (image_input_tokens_known_count >= 0),
    image_output_tokens_sum BIGINT NOT NULL CHECK (image_output_tokens_sum >= 0),
    image_output_tokens_known_count BIGINT NOT NULL CHECK (image_output_tokens_known_count >= 0),
    usage_fact_count BIGINT NOT NULL CHECK (usage_fact_count >= 0),
    usage_partial_count BIGINT NOT NULL CHECK (usage_partial_count >= 0),
    usage_non_final_count BIGINT NOT NULL CHECK (usage_non_final_count >= 0),
    token_usage_gap_count BIGINT NOT NULL CHECK (token_usage_gap_count >= 0),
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
    bucket_start_ms BIGINT NOT NULL CHECK (bucket_start_ms >= 0),
    scope_type TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    http_status INTEGER NOT NULL CHECK (http_status BETWEEN 100 AND 599),
    count BIGINT NOT NULL CHECK (count > 0),
    PRIMARY KEY (bucket_start_ms, scope_type, scope_id, http_status),
    FOREIGN KEY (bucket_start_ms, scope_type, scope_id) REFERENCES metric_request_rollup_minute(bucket_start_ms, scope_type, scope_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE INDEX idx_metric_http_scope_time
    ON metric_http_status_rollup_minute(scope_type, bucket_start_ms, scope_id, http_status);

CREATE FUNCTION r101_reject_mutation() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION '% is immutable', TG_TABLE_NAME;
END;
$$ LANGUAGE plpgsql;

CREATE FUNCTION r101_allow_only_columns() RETURNS trigger AS $$
DECLARE
    allowed TEXT[] := TG_ARGV;
BEGIN
    IF (to_jsonb(NEW) - allowed) IS DISTINCT FROM (to_jsonb(OLD) - allowed) THEN
        RAISE EXCEPTION '% immutable columns changed', TG_TABLE_NAME;
    END IF;
    IF to_jsonb(NEW) ? 'revision' AND
       (to_jsonb(NEW) ->> 'revision')::bigint < (to_jsonb(OLD) ->> 'revision')::bigint THEN
        RAISE EXCEPTION '% revision cannot decrease', TG_TABLE_NAME;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE FUNCTION r101_pricing_adjustment_no_overlap() RETURNS trigger AS $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM pricing_adjustment AS current
        WHERE current.model_id = NEW.model_id AND current.id <> NEW.id
          AND NEW.starts_at < COALESCE(current.stopped_at, current.ends_at)
          AND current.starts_at < COALESCE(NEW.stopped_at, NEW.ends_at)
    ) THEN
        RAISE EXCEPTION 'pricing Adjustment intervals overlap';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_pricing_adjustment_no_overlap
    BEFORE INSERT OR UPDATE OF stopped_at ON pricing_adjustment
    FOR EACH ROW EXECUTE FUNCTION r101_pricing_adjustment_no_overlap();

CREATE FUNCTION r101_rate_card_version_lifecycle() RETURNS trigger AS $$
BEGIN
    IF NOT (
        OLD.cancelled_at IS NULL AND NEW.cancelled_at IS NOT NULL AND NEW.cancellation_reason IS NOT NULL
        AND NEW.cancelled_at >= OLD.created_at AND NEW.cancelled_at < OLD.effective_from
        AND NEW.id = OLD.id AND NEW.rate_card_id = OLD.rate_card_id AND NEW.version_no = OLD.version_no
        AND NEW.effective_from = OLD.effective_from AND NEW.pricing_schema_version = OLD.pricing_schema_version
        AND NEW.pricing_payload = OLD.pricing_payload AND NEW.payload_hash = OLD.payload_hash
        AND NEW.created_at = OLD.created_at
    ) THEN
        RAISE EXCEPTION 'rate Card Version is immutable outside first cancellation';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_rate_card_version_lifecycle BEFORE UPDATE ON rate_card_version
    FOR EACH ROW EXECUTE FUNCTION r101_rate_card_version_lifecycle();

CREATE FUNCTION r101_rate_card_version_no_delete() RETURNS trigger AS $$
BEGIN
    IF OLD.cancelled_at IS NULL THEN
        RAISE EXCEPTION 'effective or scheduled rate Card Version cannot be deleted';
    END IF;
    RETURN OLD;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_rate_card_version_no_delete BEFORE DELETE ON rate_card_version
    FOR EACH ROW EXECUTE FUNCTION r101_rate_card_version_no_delete();

CREATE FUNCTION r101_pricing_adjustment_lifecycle() RETURNS trigger AS $$
BEGIN
    IF NOT (
        OLD.stopped_at IS NULL AND NEW.stopped_at IS NOT NULL
        AND NEW.id = OLD.id AND NEW.model_id = OLD.model_id AND NEW.name = OLD.name
        AND NEW.description IS NOT DISTINCT FROM OLD.description AND NEW.factor_ppm = OLD.factor_ppm
        AND NEW.starts_at = OLD.starts_at AND NEW.ends_at = OLD.ends_at AND NEW.created_at = OLD.created_at
    ) THEN
        RAISE EXCEPTION 'pricing Adjustment is immutable outside first stop';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_pricing_adjustment_lifecycle BEFORE UPDATE ON pricing_adjustment
    FOR EACH ROW EXECUTE FUNCTION r101_pricing_adjustment_lifecycle();

CREATE FUNCTION r101_pricing_adjustment_no_delete() RETURNS trigger AS $$
BEGIN
    IF (EXTRACT(EPOCH FROM clock_timestamp()) * 1000)::BIGINT >= OLD.starts_at THEN
        RAISE EXCEPTION 'started pricing Adjustment cannot be deleted';
    END IF;
    RETURN OLD;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_pricing_adjustment_no_delete BEFORE DELETE ON pricing_adjustment
    FOR EACH ROW EXECUTE FUNCTION r101_pricing_adjustment_no_delete();

CREATE FUNCTION r101_api_key_credential_revoke_only() RETURNS trigger AS $$
BEGIN
    IF NOT (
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
    ) THEN
        RAISE EXCEPTION 'API Key Credential only supports Secret rewrap or one revoke transition';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_api_key_credential_revoke_only BEFORE UPDATE ON api_key_credential
    FOR EACH ROW EXECUTE FUNCTION r101_api_key_credential_revoke_only();

CREATE TRIGGER trg_api_key_credential_no_delete BEFORE DELETE ON api_key_credential
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE FUNCTION r101_provider_credential_lifecycle() RETURNS trigger AS $$
BEGIN
    IF NOT (
        NEW.id = OLD.id AND NEW.provider_id = OLD.provider_id AND NEW.credential_form = OLD.credential_form AND NEW.key_prefix = OLD.key_prefix
        AND NEW.key_last4 = OLD.key_last4 AND NEW.created_at = OLD.created_at AND NEW.updated_at >= OLD.updated_at
        AND (
            (
                OLD.deleted_at IS NULL AND NEW.deleted_at IS NULL
                AND (
                    NEW.secret_hmac = OLD.secret_hmac
                    OR (
                        NEW.description IS NOT DISTINCT FROM OLD.description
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
            (OLD.deleted_at IS NULL AND NEW.deleted_at IS NOT NULL AND NEW.is_enabled = FALSE
                AND NEW.secret_ciphertext IS NULL AND NEW.secret_nonce IS NULL AND NEW.secret_format_version IS NULL
                AND NEW.secret_key_fingerprint IS NULL AND NEW.secret_hmac IS NULL)
        )
    ) THEN
        RAISE EXCEPTION 'Provider Credential identity or Secret cannot be replaced';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_provider_credential_lifecycle BEFORE UPDATE ON provider_credential
    FOR EACH ROW EXECUTE FUNCTION r101_provider_credential_lifecycle();

CREATE TRIGGER trg_provider_credential_no_delete BEFORE DELETE ON provider_credential
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE FUNCTION r101_manager_credential_reset() RETURNS trigger AS $$
BEGIN
    DELETE FROM manager_auth_instance;
    DELETE FROM manager_totp_recovery_code;
    RETURN OLD;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_manager_credential_reset AFTER DELETE ON manager_credential
    FOR EACH ROW EXECUTE FUNCTION r101_manager_credential_reset();

CREATE FUNCTION r101_fx_fact_parent_chain() RETURNS trigger AS $$
BEGIN
    IF NEW.parent_fact_id_a IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM fx_rate_fact parent
        WHERE parent.id = NEW.parent_fact_id_a
          AND parent.observation_id = NEW.observation_id
          AND parent.ordinal < NEW.ordinal
    ) THEN
        RAISE EXCEPTION 'FX parent A must belong to the same observation and have an earlier ordinal';
    END IF;
    IF NEW.parent_fact_id_b IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM fx_rate_fact parent
        WHERE parent.id = NEW.parent_fact_id_b
          AND parent.observation_id = NEW.observation_id
          AND parent.ordinal < NEW.ordinal
    ) THEN
        RAISE EXCEPTION 'FX parent B must belong to the same observation and have an earlier ordinal';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_fx_fact_parent_chain BEFORE INSERT ON fx_rate_fact
    FOR EACH ROW EXECUTE FUNCTION r101_fx_fact_parent_chain();

CREATE TRIGGER trg_model_identity BEFORE UPDATE ON model FOR EACH ROW
    EXECUTE FUNCTION r101_allow_only_columns('current_version_id', 'current_public_name', 'billing_mode', 'current_rate_card_id', 'revision', 'deleted_at', 'updated_at');

CREATE TRIGGER trg_api_key_identity BEFORE UPDATE ON api_key FOR EACH ROW
    EXECUTE FUNCTION r101_allow_only_columns('current_version_id', 'current_name', 'description', 'revision', 'deleted_at', 'updated_at');

CREATE TRIGGER trg_logical_model_identity BEFORE UPDATE ON logical_model FOR EACH ROW
    EXECUTE FUNCTION r101_allow_only_columns('current_version_id', 'current_public_name', 'description', 'revision', 'deleted_at', 'updated_at');

CREATE TRIGGER trg_request_patch_identity BEFORE UPDATE ON request_patch_variant FOR EACH ROW
    EXECUTE FUNCTION r101_allow_only_columns('current_version_id', 'current_suffix', 'revision', 'deleted_at', 'updated_at');

CREATE TRIGGER trg_rate_card_identity BEFORE UPDATE ON rate_card FOR EACH ROW
    EXECUTE FUNCTION r101_allow_only_columns('name', 'description', 'archived_at', 'revision', 'updated_at');

CREATE TRIGGER trg_credit_account_identity BEFORE UPDATE ON credit_account FOR EACH ROW
    EXECUTE FUNCTION r101_allow_only_columns('status', 'revision', 'updated_at', 'closed_at');

CREATE TRIGGER trg_credit_replenishment_plan_identity BEFORE UPDATE ON credit_replenishment_plan FOR EACH ROW
    EXECUTE FUNCTION r101_allow_only_columns('revision', 'enabled', 'next_scheduled_at', 'updated_at');

CREATE TRIGGER trg_request_artifact_mutable_projection BEFORE UPDATE ON request_artifact FOR EACH ROW
    EXECUTE FUNCTION r101_allow_only_columns('object_state', 'object_state_updated_at', 'last_verified_at');

CREATE FUNCTION r101_request_artifact_initial_lifecycle() RETURNS trigger AS $$
BEGIN
    IF NEW.last_verified_at IS NOT NULL OR NOT (
        (NEW.capture_outcome IN ('COMPLETE', 'PARTIAL') AND NEW.object_state = 'PRESENT')
        OR (NEW.capture_outcome = 'FAILED' AND NEW.object_state = 'NOT_CREATED')
    ) THEN
        RAISE EXCEPTION 'Artifact initial lifecycle projection is invalid';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_request_artifact_initial_lifecycle BEFORE INSERT ON request_artifact FOR EACH ROW
    EXECUTE FUNCTION r101_request_artifact_initial_lifecycle();

CREATE FUNCTION r101_request_artifact_lifecycle() RETURNS trigger AS $$
BEGIN
    IF NEW.object_state_updated_at < OLD.object_state_updated_at
       OR (OLD.last_verified_at IS NOT NULL AND (NEW.last_verified_at IS NULL OR NEW.last_verified_at < OLD.last_verified_at))
       OR (NEW.last_verified_at IS DISTINCT FROM OLD.last_verified_at AND NEW.object_state <> 'PRESENT')
       OR (NEW.object_state = OLD.object_state AND NEW.object_state_updated_at <> OLD.object_state_updated_at)
       OR (NEW.object_state <> OLD.object_state AND NOT (
            (OLD.object_state = 'PRESENT' AND NEW.object_state IN ('MISSING', 'CORRUPT'))
            OR (OLD.object_state = 'MISSING' AND NEW.object_state IN ('PRESENT', 'CORRUPT'))
       )) THEN
        RAISE EXCEPTION 'Artifact lifecycle transition is invalid';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_request_artifact_lifecycle BEFORE UPDATE ON request_artifact FOR EACH ROW
    EXECUTE FUNCTION r101_request_artifact_lifecycle();

CREATE TRIGGER trg_request_artifact_no_delete BEFORE DELETE ON request_artifact
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_provider_version BEFORE UPDATE OR DELETE ON provider_version
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_model_version BEFORE UPDATE OR DELETE ON model_version
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_api_key_version BEFORE UPDATE OR DELETE ON api_key_version
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_acl BEFORE UPDATE OR DELETE ON api_key_version_acl_rule
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_logical_version BEFORE UPDATE OR DELETE ON logical_model_version
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_patch_version BEFORE UPDATE OR DELETE ON request_patch_variant_version
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_request BEFORE UPDATE OR DELETE ON request_record
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_request_detail BEFORE UPDATE OR DELETE ON request_record_detail
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_diagnostic BEFORE UPDATE OR DELETE ON request_diagnostic
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_transform_segment BEFORE UPDATE OR DELETE ON request_transform_segment_projection
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_transform_issue BEFORE UPDATE OR DELETE ON request_transform_issue_projection
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_usage BEFORE UPDATE OR DELETE ON usage_fact
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_cost_fact BEFORE UPDATE OR DELETE ON cost_fact
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_credit_transaction BEFORE UPDATE OR DELETE ON credit_transaction
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_credit_receipt BEFORE UPDATE OR DELETE ON credit_adjustment_receipt
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_credit_settlement BEFORE UPDATE OR DELETE ON credit_settlement
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_plan_version BEFORE UPDATE OR DELETE ON credit_replenishment_plan_version
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_cycle BEFORE UPDATE OR DELETE ON credit_replenishment_cycle
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_fx_observation BEFORE UPDATE OR DELETE ON fx_rate_observation
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_fx_fact BEFORE UPDATE OR DELETE ON fx_rate_fact
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TRIGGER trg_immutable_metric_marker BEFORE UPDATE ON metric_ingested_request_record
    FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();

CREATE TABLE request_record_usd_initial (
    request_record_id BIGINT PRIMARY KEY CHECK (request_record_id > 0),
    payload_schema_version INTEGER NOT NULL CHECK (payload_schema_version > 0),
    payload TEXT NOT NULL CHECK (octet_length(payload) BETWEEN 1 AND 16384),
    payload_sha256 BYTEA NOT NULL CHECK (octet_length(payload_sha256) = 32),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE TABLE cost_usd_backfill_run (
    run_id TEXT PRIMARY KEY CHECK (length(run_id) = 36),
    status TEXT NOT NULL CHECK (status IN ('RUNNING', 'COMPLETED', 'INTERRUPTED', 'FAILED')),
    scan_upper_created_at BIGINT NOT NULL CHECK (scan_upper_created_at >= 0),
    scan_upper_request_record_id BIGINT NOT NULL CHECK (scan_upper_request_record_id > 0),
    cursor_created_at BIGINT CHECK (cursor_created_at IS NULL OR cursor_created_at >= 0),
    cursor_request_record_id BIGINT CHECK (cursor_request_record_id IS NULL OR cursor_request_record_id > 0),
    scanned_count BIGINT NOT NULL CHECK (scanned_count >= 0),
    succeeded_count BIGINT NOT NULL CHECK (succeeded_count >= 0),
    skipped_count BIGINT NOT NULL CHECK (skipped_count >= 0),
    failed_count BIGINT NOT NULL CHECK (failed_count >= 0),
    started_at BIGINT NOT NULL CHECK (started_at >= 0),
    finished_at BIGINT CHECK (finished_at IS NULL OR finished_at >= started_at),
    error_code TEXT CHECK (error_code IS NULL OR length(error_code) BETWEEN 1 AND 128),
    updated_at BIGINT NOT NULL CHECK (updated_at >= started_at),
    CHECK ((cursor_created_at IS NULL) = (cursor_request_record_id IS NULL)),
    CHECK ((status = 'RUNNING' AND finished_at IS NULL) OR (status <> 'RUNNING' AND finished_at IS NOT NULL)),
    CHECK (status = 'FAILED' OR error_code IS NULL)
);

CREATE UNIQUE INDEX idx_cost_usd_backfill_one_running
    ON cost_usd_backfill_run(status) WHERE status = 'RUNNING';

CREATE INDEX idx_cost_usd_backfill_status_updated
    ON cost_usd_backfill_run(status, updated_at, run_id);

CREATE TABLE cost_usd_fact (
    request_record_id BIGINT PRIMARY KEY CHECK (request_record_id > 0),
    schema_version INTEGER NOT NULL CHECK (schema_version = 1),
    source_coverage TEXT NOT NULL CHECK (source_coverage IN ('COMPLETE', 'PARTIAL')),
    source_currency_code TEXT NOT NULL CHECK (source_currency_code IN ('CNY', 'USD', 'JPY', 'EUR', 'GBP')),
    source_amount_picos BIGINT NOT NULL CHECK (source_amount_picos >= 0),
    pricing_at BIGINT NOT NULL CHECK (pricing_at >= 0),
    source_input_fingerprint BYTEA NOT NULL CHECK (octet_length(source_input_fingerprint) = 32),
    source_detail_sha256 BYTEA NOT NULL CHECK (octet_length(source_detail_sha256) = 32),
    fx_rate_fact_id BIGINT CHECK (fx_rate_fact_id IS NULL OR fx_rate_fact_id > 0),
    fx_rate_observation_id BIGINT CHECK (fx_rate_observation_id IS NULL OR fx_rate_observation_id > 0),
    fx_rate_derivation TEXT CHECK (fx_rate_derivation IS NULL OR fx_rate_derivation IN ('DIRECT', 'INVERSE', 'CROSS')),
    fx_rate_provider TEXT CHECK (fx_rate_provider IS NULL OR fx_rate_provider = 'ECB'),
    fx_rate_numerator BIGINT NOT NULL CHECK (fx_rate_numerator > 0),
    fx_rate_denominator BIGINT NOT NULL CHECK (fx_rate_denominator > 0),
    fx_published_at BIGINT CHECK (fx_published_at IS NULL OR fx_published_at >= 0),
    fx_observed_at BIGINT CHECK (fx_observed_at IS NULL OR fx_observed_at >= 0),
    fx_effective_at BIGINT CHECK (fx_effective_at IS NULL OR fx_effective_at >= 0),
    usd_amount_picos BIGINT NOT NULL CHECK (usd_amount_picos >= 0),
    capture_source TEXT NOT NULL CHECK (capture_source IN ('REALTIME', 'HISTORICAL_BACKFILL')),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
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

CREATE FUNCTION enforce_cost_usd_fact_source_matches() RETURNS trigger AS $$
BEGIN
    IF NOT EXISTS (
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
    ) THEN
        RAISE EXCEPTION 'USD fact source does not match CostFact';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_cost_usd_fact_source_matches
BEFORE INSERT ON cost_usd_fact
FOR EACH ROW EXECUTE FUNCTION enforce_cost_usd_fact_source_matches();

CREATE FUNCTION enforce_cost_usd_fact_fx_matches() RETURNS trigger AS $$
BEGIN
    IF NEW.source_currency_code <> 'USD' AND NOT EXISTS (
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
          AND observation.provider IS NOT DISTINCT FROM NEW.fx_rate_provider
          AND observation.published_at IS NOT DISTINCT FROM NEW.fx_published_at
    ) THEN
        RAISE EXCEPTION 'USD fact FX snapshot does not match FX fact';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_cost_usd_fact_fx_matches
BEFORE INSERT ON cost_usd_fact
FOR EACH ROW EXECUTE FUNCTION enforce_cost_usd_fact_fx_matches();

CREATE FUNCTION enforce_cost_usd_fact_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'cost_usd_fact is immutable';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_immutable_cost_usd_fact
BEFORE UPDATE OR DELETE ON cost_usd_fact
FOR EACH ROW EXECUTE FUNCTION enforce_cost_usd_fact_immutable();

CREATE FUNCTION enforce_request_usd_initial_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'request_record_usd_initial is immutable';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_immutable_request_usd_initial
BEFORE UPDATE OR DELETE ON request_record_usd_initial
FOR EACH ROW EXECUTE FUNCTION enforce_request_usd_initial_immutable();

ALTER TABLE cost_analysis_measure_projection
    ADD COLUMN usd_coverage TEXT
        CHECK (usd_coverage IS NULL OR usd_coverage IN ('COMPLETE', 'PARTIAL'));

ALTER TABLE cost_analysis_measure_projection
    ADD COLUMN usd_amount_picos BIGINT
        CHECK (usd_amount_picos IS NULL OR usd_amount_picos >= 0);

ALTER TABLE cost_analysis_measure_projection
    ADD COLUMN usd_capture_source TEXT
        CHECK (usd_capture_source IS NULL OR usd_capture_source IN ('REALTIME', 'HISTORICAL_BACKFILL'));

ALTER TABLE provider
    ADD COLUMN balance_query_config_json TEXT;

CREATE TRIGGER trg_provider_identity BEFORE UPDATE ON provider FOR EACH ROW
    EXECUTE FUNCTION r101_allow_only_columns(
        'current_version_id',
        'current_name',
        'revision',
        'deleted_at',
        'updated_at',
        'balance_query_config_json'
    );

CREATE FUNCTION r101_channel_snapshot_matches_record() RETURNS trigger AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM request_record AS r
        WHERE r.record_id = NEW.request_record_id AND r.channel_snapshot_record_id = NEW.request_record_id
          AND r.provider_credential_id IS NOT DISTINCT FROM NEW.provider_credential_id
          AND r.operation = CASE NEW.request_contract WHEN 'OPENAI_EMBEDDINGS' THEN 'EMBEDDING' WHEN 'COMPATIBLE_RERANK' THEN 'RERANK' WHEN 'GEMINI_COUNT_TOKENS' THEN 'COUNT_TOKENS' ELSE 'GENERATION' END
          AND EXISTS (SELECT 1 FROM model AS m WHERE m.id = r.model_id AND (
              (m.model_kind = 'CHAT' AND r.operation IN ('GENERATION', 'COUNT_TOKENS')) OR
              (m.model_kind = 'EMBEDDING' AND r.operation = 'EMBEDDING') OR
              (m.model_kind = 'RERANK' AND r.operation = 'RERANK')))
          AND (NEW.patch_snapshot_payload IS NULL OR (
              jsonb_typeof(NEW.patch_snapshot_payload::jsonb -> 'provider_id') = 'number' AND
              jsonb_typeof(NEW.patch_snapshot_payload::jsonb -> 'model_id') = 'number' AND
              (NEW.patch_snapshot_payload::jsonb ->> 'provider_id')::bigint = NEW.provider_id AND
              (NEW.patch_snapshot_payload::jsonb ->> 'model_id')::bigint = NEW.model_id AND
              NEW.patch_snapshot_payload::jsonb ->> 'request_contract' = NEW.request_contract AND
              jsonb_typeof(NEW.patch_snapshot_payload::jsonb -> 'executable') = 'boolean' AND
              jsonb_typeof(NEW.patch_snapshot_payload::jsonb -> 'has_conflicts') = 'boolean' AND
              (NEW.patch_snapshot_payload::jsonb ->> 'executable' = 'false' OR
               NEW.patch_snapshot_payload::jsonb ->> 'has_conflicts' = 'false')))
          AND (NEW.selection_reason <> 'PROTOCOL_MATCH' OR r.downstream_protocol = CASE NEW.request_contract WHEN 'RESPONSES' THEN 'RESPONSES' WHEN 'ANTHROPIC_MESSAGES' THEN 'ANTHROPIC' WHEN 'GEMINI_GENERATE_CONTENT' THEN 'GEMINI' WHEN 'GEMINI_COUNT_TOKENS' THEN 'GEMINI' ELSE 'OPENAI' END)
          AND (r.upstream_request_sent_after_ms IS NULL OR (
              r.upstream_protocol = CASE NEW.request_contract WHEN 'RESPONSES' THEN 'RESPONSES' WHEN 'ANTHROPIC_MESSAGES' THEN 'ANTHROPIC' WHEN 'GEMINI_GENERATE_CONTENT' THEN 'GEMINI' WHEN 'GEMINI_COUNT_TOKENS' THEN 'GEMINI' ELSE 'OPENAI' END AND NEW.provider_credential_id IS NOT NULL
              AND NEW.actual_upstream_method IS NOT NULL AND NEW.actual_upstream_url IS NOT NULL
              AND (r.operation <> 'GENERATION' OR (NEW.patch_snapshot_payload IS NOT NULL AND (NEW.patch_snapshot_payload::jsonb ->> 'executable') = 'true'))
          ))) THEN
        RAISE EXCEPTION 'channel API snapshot does not match immutable request record';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER trg_request_channel_snapshot_matches_record BEFORE INSERT ON request_channel_api_snapshot
FOR EACH ROW EXECUTE FUNCTION r101_channel_snapshot_matches_record();
CREATE TRIGGER trg_immutable_channel_snapshot BEFORE UPDATE OR DELETE ON request_channel_api_snapshot
FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();
