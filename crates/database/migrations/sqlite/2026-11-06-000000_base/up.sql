-- Approved 1.0 database base specification; execution order is defined in ../1.0-rebase.md.
-- Business schema only. Bootstrap owns the outer transaction, registration and four setting seeds.
-- Target: 43 business tables, 386 columns. No history conversion or data import.


-- 01. system_setting
CREATE TABLE system_setting (
    setting_key TEXT PRIMARY KEY NOT NULL CHECK (setting_key IN ('user.max_keys_per_user','user.default_group_id','fx.automatic_enabled','diagnostic.consumer_key_id')),
    value_json TEXT NOT NULL CHECK (length(value_json) <= 128 AND json_valid(value_json)),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
    CHECK (CASE WHEN json_valid(value_json) THEN ((setting_key='fx.automatic_enabled' AND json_type(value_json) IN ('true','false')) OR (setting_key='user.max_keys_per_user' AND json_type(value_json)='integer' AND json_extract(value_json,'$') BETWEEN 1 AND 2147483647) OR (setting_key IN ('user.default_group_id','diagnostic.consumer_key_id') AND (json_type(value_json)='null' OR (json_type(value_json)='integer' AND json_extract(value_json,'$') BETWEEN 1 AND 9223372036854775807)))) ELSE 0 END),
    CHECK (revision IS NULL OR typeof(revision)='integer'),
    CHECK (updated_at IS NULL OR typeof(updated_at)='integer')
);

-- 02. users
CREATE TABLE users (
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
    password_verifier TEXT NOT NULL CHECK (length(password_verifier) BETWEEN 20 AND 1024 AND substr(password_verifier,1,10)='$argon2id$'),
    credential_epoch TEXT NOT NULL CHECK (length(credential_epoch)=36 AND credential_epoch=lower(credential_epoch)),
    credential_revision INTEGER NOT NULL DEFAULT 1 CHECK (credential_revision >= 1)
);

-- 03. user_auth_session
CREATE TABLE user_auth_session (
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
    CONSTRAINT user_auth_session_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 04. user_totp
CREATE TABLE user_totp (
    user_id INTEGER PRIMARY KEY CHECK (user_id > 0),
    secret_ciphertext BLOB NOT NULL CHECK (length(secret_ciphertext) BETWEEN 1 AND 4096),
    secret_nonce BLOB NOT NULL CHECK (length(secret_nonce)=24),
    secret_key_fingerprint TEXT NOT NULL CHECK (length(secret_key_fingerprint)=64 AND secret_key_fingerprint=lower(secret_key_fingerprint) AND secret_key_fingerprint NOT GLOB '*[^0-9a-f]*'),
    last_accepted_step INTEGER NOT NULL CHECK (last_accepted_step >= 0),
    enabled_at INTEGER NOT NULL CHECK (enabled_at >= 0),
    CONSTRAINT user_totp_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 05. user_totp_recovery_code
CREATE TABLE user_totp_recovery_code (
    user_id INTEGER NOT NULL CHECK (user_id > 0),
    code_id TEXT NOT NULL CHECK (length(code_id)=4 AND code_id=upper(code_id) AND code_id NOT GLOB '*[^0123456789ABCDEFGHJKMNPQRSTVWXYZ]*'),
    code_verifier TEXT NOT NULL CHECK (length(code_verifier) BETWEEN 20 AND 1024),
    PRIMARY KEY (user_id,code_id),
    CONSTRAINT user_totp_recovery_code_user_id_fkey FOREIGN KEY (user_id) REFERENCES user_totp(user_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 06. api_key
CREATE TABLE api_key (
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
    CONSTRAINT api_key_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 07. api_key_credential
CREATE TABLE api_key_credential (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    api_key_id INTEGER NOT NULL,
    api_key_hash TEXT,
    key_mask TEXT NOT NULL CHECK (length(key_mask) BETWEEN 1 AND 128),
    secret_ciphertext BLOB,
    secret_nonce BLOB,
    secret_key_fingerprint TEXT,
    created_at INTEGER NOT NULL,
    revoked_at INTEGER,
    UNIQUE (api_key_id,id),
    CHECK ((revoked_at IS NULL AND api_key_hash IS NOT NULL) OR (revoked_at IS NOT NULL AND api_key_hash IS NULL AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_key_fingerprint IS NULL)),
    CONSTRAINT api_key_credential_api_key_id_fkey FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT api_key_credential_secret_check CHECK ((secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_key_fingerprint IS NULL) OR (secret_ciphertext IS NOT NULL AND secret_nonce IS NOT NULL AND secret_key_fingerprint IS NOT NULL AND length(secret_ciphertext)>0 AND length(secret_nonce)=24 AND length(secret_key_fingerprint)=64 AND secret_key_fingerprint=lower(secret_key_fingerprint) AND secret_key_fingerprint NOT GLOB '*[^0-9a-f]*'))
);

-- 08. user_admission_policy
CREATE TABLE user_admission_policy (
    user_id INTEGER PRIMARY KEY NOT NULL CHECK (user_id > 0),
    rate_limit_rpm INTEGER CHECK (rate_limit_rpm IS NULL OR rate_limit_rpm BETWEEN 1 AND 2147483647),
    max_concurrent_requests INTEGER CHECK (max_concurrent_requests IS NULL OR max_concurrent_requests BETWEEN 1 AND 2147483647),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
    CONSTRAINT user_admission_policy_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 09. user_group
CREATE TABLE user_group (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0 AND name = trim(name)),
    description TEXT,
    default_action TEXT NOT NULL DEFAULT 'DENY' CHECK (default_action IN ('ALLOW','DENY')),
    is_enabled INTEGER NOT NULL DEFAULT 1 CHECK (is_enabled IN (0,1)),
    revision INTEGER NOT NULL DEFAULT 0 CHECK (revision >= 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
    deleted_at INTEGER CHECK (deleted_at IS NULL OR deleted_at >= created_at)
);

-- 10. user_group_member
CREATE TABLE user_group_member (
    user_id INTEGER NOT NULL,
    group_id INTEGER NOT NULL,
    PRIMARY KEY (user_id,group_id),
    CONSTRAINT user_group_member_group_id_fkey FOREIGN KEY (group_id) REFERENCES user_group(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT user_group_member_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 11. user_sensitive_content_policy
CREATE TABLE user_sensitive_content_policy (
    user_id INTEGER PRIMARY KEY CHECK (user_id > 0),
    policy_revision INTEGER NOT NULL CHECK (policy_revision > 0),
    ciphertext BLOB NOT NULL CHECK (typeof(ciphertext) = 'blob' AND length(ciphertext) >= 16),
    nonce BLOB NOT NULL CHECK (typeof(nonce) = 'blob' AND length(nonce) = 24),
    key_fingerprint TEXT NOT NULL CHECK (length(key_fingerprint) = 64 AND key_fingerprint = lower(key_fingerprint) AND key_fingerprint NOT GLOB '*[^0-9a-f]*'),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
    CONSTRAINT user_sensitive_content_policy_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT user_sensitive_content_policy_policy_revision_type_check CHECK (typeof(policy_revision)='integer'),
    CONSTRAINT user_sensitive_content_policy_created_at_type_check CHECK (typeof(created_at)='integer'),
    CONSTRAINT user_sensitive_content_policy_updated_at_type_check CHECK (typeof(updated_at)='integer')
);

-- 12. provider
CREATE TABLE provider (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    current_version_id INTEGER NOT NULL CHECK (current_version_id > 0),
    provider_key TEXT NOT NULL CHECK (length(provider_key) BETWEEN 1 AND 120),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    deleted_at INTEGER,
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= created_at),
    CONSTRAINT provider_id_current_version_id_fkey FOREIGN KEY (id, current_version_id) REFERENCES provider_version(provider_id, id) ON DELETE NO ACTION ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED
);

-- 13. provider_version
CREATE TABLE provider_version (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    provider_id INTEGER NOT NULL CHECK (provider_id > 0),
    is_enabled BOOLEAN NOT NULL,
    credential_selection_mode TEXT NOT NULL CHECK (credential_selection_mode IN ('QUEUE','RANDOM')),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    channel_type TEXT NOT NULL CHECK (channel_type IN ('OPENAI','ANTHROPIC','GEMINI','VERTEX_AI','OPENAI_COMPATIBLE','RESPONSES_COMPATIBLE','ANTHROPIC_COMPATIBLE','GEMINI_COMPATIBLE','DEEPSEEK','CLINEPASS','CLIPROXYAPI','SILICONFLOW','OPENROUTER','OPENCODE_ZEN','XAI','NEW_API','OPENCODE_GO','COMMAND_CODE')),
    config_json TEXT NOT NULL CHECK (length(config_json) <= 8192),
    UNIQUE (provider_id, id),
    CONSTRAINT provider_version_provider_id_fkey FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 14. provider_credential
CREATE TABLE provider_credential (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    provider_id INTEGER NOT NULL CHECK (provider_id > 0),
    description TEXT,
    key_mask TEXT NOT NULL CHECK (length(key_mask) BETWEEN 1 AND 128),
    secret_ciphertext BLOB,
    secret_nonce BLOB,
    secret_key_fingerprint TEXT,
    secret_hmac TEXT,
    is_enabled BOOLEAN NOT NULL,
    deleted_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    credential_form TEXT NOT NULL CHECK (credential_form IN ('API_KEY','VERTEX_SERVICE_ACCOUNT')),
    revision INTEGER NOT NULL CHECK (revision >= 1),
    UNIQUE (provider_id,id),
    CHECK ((deleted_at IS NULL AND secret_ciphertext IS NOT NULL AND secret_nonce IS NOT NULL AND secret_key_fingerprint IS NOT NULL AND secret_hmac IS NOT NULL) OR (deleted_at IS NOT NULL AND is_enabled = 0 AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_key_fingerprint IS NULL AND secret_hmac IS NULL)),
    CONSTRAINT provider_credential_provider_id_fkey FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 15. model
CREATE TABLE model (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    provider_id INTEGER NOT NULL CHECK (provider_id > 0),
    current_version_id INTEGER NOT NULL CHECK (current_version_id > 0),
    current_public_name TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision >= 0),
    deleted_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (provider_id,id),
    CONSTRAINT fk_model_current_version FOREIGN KEY (id, current_version_id) REFERENCES model_version(model_id, id) ON DELETE NO ACTION ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED,
    CONSTRAINT model_provider_id_fkey FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 16. model_version
CREATE TABLE model_version (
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
    CONSTRAINT model_version_provider_id_default_image_tool_model_id_fkey FOREIGN KEY (provider_id, default_image_tool_model_id) REFERENCES model(provider_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT model_version_provider_id_model_id_fkey FOREIGN KEY (provider_id, model_id) REFERENCES model(provider_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 17. model_version_capability
CREATE TABLE model_version_capability (
    model_version_id INTEGER NOT NULL,
    capability TEXT NOT NULL CHECK (capability IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','CONVERSATION_IMAGE_OUTPUT','HOSTED_IMAGE_TOOL')),
    PRIMARY KEY (model_version_id,capability),
    CONSTRAINT model_version_capability_model_version_id_fkey FOREIGN KEY (model_version_id) REFERENCES model_version(id) ON DELETE CASCADE ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED
);

-- 18. logical_model
CREATE TABLE logical_model (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    current_version_id INTEGER NOT NULL CHECK (current_version_id > 0),
    current_public_name TEXT NOT NULL,
    description TEXT,
    revision INTEGER NOT NULL CHECK (revision >= 0),
    deleted_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CONSTRAINT fk_logical_current_version FOREIGN KEY (id, current_version_id) REFERENCES logical_model_version(logical_model_id, id) ON DELETE NO ACTION ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED
);

-- 19. logical_model_version
CREATE TABLE logical_model_version (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    logical_model_id INTEGER NOT NULL CHECK (logical_model_id > 0),
    public_name TEXT NOT NULL,
    target_model_id INTEGER NOT NULL CHECK (target_model_id > 0),
    is_enabled BOOLEAN NOT NULL,
    capability_policy TEXT NOT NULL CHECK (capability_policy IN ('FOLLOW_TARGET','ALLOW_ONLY')),
    created_at INTEGER NOT NULL,
    UNIQUE (logical_model_id,id),
    CONSTRAINT logical_model_version_logical_model_id_fkey FOREIGN KEY (logical_model_id) REFERENCES logical_model(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT logical_model_version_target_model_id_fkey FOREIGN KEY (target_model_id) REFERENCES model(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 20. logical_model_version_capability
CREATE TABLE logical_model_version_capability (
    logical_model_version_id INTEGER NOT NULL,
    capability TEXT NOT NULL CHECK (capability IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','CONVERSATION_IMAGE_OUTPUT','HOSTED_IMAGE_TOOL')),
    PRIMARY KEY (logical_model_version_id,capability),
    CONSTRAINT logical_model_version_capability_logical_model_version_id_fkey FOREIGN KEY (logical_model_version_id) REFERENCES logical_model_version(id) ON DELETE CASCADE ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED
);

-- 21. user_group_model_rule
CREATE TABLE user_group_model_rule (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    group_id INTEGER NOT NULL,
    effect TEXT NOT NULL CHECK (effect IN ('ALLOW','DENY')),
    target_kind TEXT NOT NULL CHECK (target_kind IN ('PROVIDER','MODEL','LOGICAL_MODEL')),
    provider_id INTEGER,
    model_id INTEGER,
    logical_model_id INTEGER,
    CHECK (
        (target_kind='PROVIDER' AND provider_id IS NOT NULL AND provider_id > 0 AND model_id IS NULL AND logical_model_id IS NULL)
        OR (target_kind='MODEL' AND provider_id IS NULL AND model_id IS NOT NULL AND model_id > 0 AND logical_model_id IS NULL)
        OR (target_kind='LOGICAL_MODEL' AND provider_id IS NULL AND model_id IS NULL AND logical_model_id IS NOT NULL AND logical_model_id > 0)
    ),
    CONSTRAINT user_group_model_rule_group_id_fkey FOREIGN KEY (group_id) REFERENCES user_group(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT user_group_model_rule_logical_model_id_fkey FOREIGN KEY (logical_model_id) REFERENCES logical_model(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT user_group_model_rule_model_id_fkey FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT user_group_model_rule_provider_id_fkey FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 22. pricing_schedule
CREATE TABLE pricing_schedule (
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

-- 23. pricing_schedule_version
CREATE TABLE pricing_schedule_version (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    schedule_id INTEGER NOT NULL,
    effective_from INTEGER NOT NULL CHECK (effective_from >= 0),
    schedule_payload TEXT NOT NULL CHECK (length(CAST(schedule_payload AS BLOB)) <= 1048576 AND json_valid(schedule_payload) AND json_type(schedule_payload)='object'),
    cancelled_at INTEGER,
    cancellation_reason TEXT,
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    CHECK (created_at <= effective_from),
    CHECK ((cancelled_at IS NULL AND cancellation_reason IS NULL) OR
           (cancelled_at IS NOT NULL AND cancellation_reason IS NOT NULL AND
            cancelled_at >= created_at AND cancelled_at < effective_from AND length(cancellation_reason) BETWEEN 1 AND 500)),
    CONSTRAINT pricing_schedule_version_schedule_id_fkey FOREIGN KEY (schedule_id) REFERENCES pricing_schedule(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 24. rate_card
CREATE TABLE rate_card (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    name_key TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    description TEXT,
    billing_scene TEXT NOT NULL CHECK (billing_scene IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','HOSTED_IMAGE_TOOL')),
    currency_code TEXT NOT NULL CHECK (currency_code IN ('USD','CNY')),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    archived_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK (id IS NULL OR typeof(id)='integer'),
    CHECK (revision IS NULL OR typeof(revision)='integer'),
    CHECK (archived_at IS NULL OR typeof(archived_at)='integer'),
    CHECK (created_at IS NULL OR typeof(created_at)='integer'),
    CHECK (updated_at IS NULL OR typeof(updated_at)='integer')
);

-- 25. rate_card_version
CREATE TABLE rate_card_version (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    rate_card_id INTEGER NOT NULL,
    effective_from INTEGER NOT NULL CHECK (effective_from >= 0),
    pricing_payload TEXT NOT NULL CHECK (length(CAST(pricing_payload AS BLOB)) <= 3145728 AND json_valid(pricing_payload) AND json_type(pricing_payload)='object'),
    schedule_id INTEGER,
    cancelled_at INTEGER,
    cancellation_reason TEXT,
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    CHECK (created_at <= effective_from),
    CHECK ((cancelled_at IS NULL AND cancellation_reason IS NULL) OR (cancelled_at IS NOT NULL AND cancellation_reason IS NOT NULL AND cancelled_at >= created_at AND cancelled_at < effective_from AND length(cancellation_reason) BETWEEN 1 AND 500)),
    CHECK (COALESCE(CASE WHEN json_valid(pricing_payload) THEN ((schedule_id IS NULL AND json_type(pricing_payload,'$.standard')='object' AND json_type(pricing_payload,'$.scheduled')='null') OR (schedule_id IS NOT NULL AND json_type(pricing_payload,'$.standard')='null' AND json_type(pricing_payload,'$.scheduled')='object')) ELSE 0 END,0)),
    CHECK (id IS NULL OR typeof(id)='integer'),
    CHECK (rate_card_id IS NULL OR typeof(rate_card_id)='integer'),
    CHECK (effective_from IS NULL OR typeof(effective_from)='integer'),
    CHECK (schedule_id IS NULL OR typeof(schedule_id)='integer'),
    CHECK (cancelled_at IS NULL OR typeof(cancelled_at)='integer'),
    CHECK (created_at IS NULL OR typeof(created_at)='integer'),
    CONSTRAINT rate_card_version_rate_card_id_fkey FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT rate_card_version_schedule_id_fkey FOREIGN KEY (schedule_id) REFERENCES pricing_schedule(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 26. model_billing_profile
CREATE TABLE model_billing_profile (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    model_id INTEGER NOT NULL,
    billing_scene TEXT NOT NULL CHECK (billing_scene IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','HOSTED_IMAGE_TOOL')),
    current_version_id INTEGER NOT NULL,
    revision INTEGER NOT NULL CHECK (revision >= 0),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (model_id,billing_scene),
    UNIQUE (model_id,id),
    CONSTRAINT fk_billing_profile_current_version FOREIGN KEY (id, current_version_id) REFERENCES model_billing_profile_version(profile_id, id) ON DELETE NO ACTION ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED,
    CONSTRAINT model_billing_profile_model_id_fkey FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 27. model_billing_profile_version
CREATE TABLE model_billing_profile_version (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    profile_id INTEGER NOT NULL,
    model_id INTEGER NOT NULL,
    accounting_mode TEXT NOT NULL CHECK (accounting_mode IN ('VALUATION_ONLY','WALLET_ONLY','COST_ONLY','WALLET_AND_COST')),
    rate_card_id INTEGER,
    created_at INTEGER NOT NULL,
    UNIQUE (profile_id,id),
    CHECK (accounting_mode NOT IN ('WALLET_ONLY','WALLET_AND_COST') OR rate_card_id IS NOT NULL),
    CONSTRAINT model_billing_profile_version_model_id_profile_id_fkey FOREIGN KEY (model_id, profile_id) REFERENCES model_billing_profile(model_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT model_billing_profile_version_rate_card_id_fkey FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 28. pricing_adjustment
CREATE TABLE pricing_adjustment (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    model_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    factor_permille INTEGER NOT NULL CHECK (factor_permille BETWEEN 0 AND 1000000),
    starts_at INTEGER NOT NULL,
    ends_at INTEGER NOT NULL,
    stopped_at INTEGER,
    created_at INTEGER NOT NULL,
    CHECK (created_at <= starts_at AND starts_at < ends_at),
    CHECK (stopped_at IS NULL OR (starts_at <= stopped_at AND stopped_at < ends_at)),
    CONSTRAINT pricing_adjustment_model_id_fkey FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 29. fx_rate_fact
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
    CHECK ((source='ECB' AND provider_date IS NOT NULL AND manual_reason IS NULL) OR (source='MANUAL' AND provider_date IS NULL)),
    CHECK (provider_date IS NULL OR (length(provider_date)=10 AND provider_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' AND COALESCE(date(provider_date)=provider_date,0))),
    CHECK (manual_reason IS NULL OR (length(manual_reason) BETWEEN 1 AND 500 AND manual_reason=trim(manual_reason) AND instr(manual_reason,char(0))=0))
);

-- 30. request_patch_variant
CREATE TABLE request_patch_variant (
    id INTEGER PRIMARY KEY CONSTRAINT request_patch_variant_id_check CHECK (typeof(id)='integer' AND (id > 0)),
    provider_id INTEGER NOT NULL,
    request_contract TEXT NOT NULL,
    model_id INTEGER,
    current_version_id INTEGER NOT NULL,
    current_suffix TEXT,
    revision INTEGER NOT NULL CONSTRAINT request_patch_variant_revision_check CHECK (typeof(revision)='integer' AND (revision >= 0)),
    deleted_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CONSTRAINT request_patch_variant_id_current_version_id_fkey FOREIGN KEY (id, current_version_id) REFERENCES request_patch_variant_version(variant_id, id) ON DELETE NO ACTION ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED,
    CONSTRAINT request_patch_variant_provider_id_fkey FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE NO ACTION ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_patch_variant_provider_id_model_id_fkey FOREIGN KEY (provider_id, model_id) REFERENCES model(provider_id, id) ON DELETE NO ACTION ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_patch_variant_created_at_check CHECK (typeof(created_at)='integer' AND (created_at >= 0)),
    CONSTRAINT request_patch_variant_updated_at_check CHECK (typeof(updated_at)='integer' AND (updated_at >= 0 AND updated_at >= created_at)),
    CONSTRAINT request_patch_variant_deleted_at_check CHECK ((deleted_at IS NULL OR typeof(deleted_at)='integer') AND (deleted_at IS NULL OR deleted_at >= 0)),
    CONSTRAINT request_patch_variant_provider_id_type_check CHECK (typeof(provider_id)='integer'),
    CONSTRAINT request_patch_variant_model_id_type_check CHECK (model_id IS NULL OR (typeof(model_id)='integer')),
    CONSTRAINT request_patch_variant_current_version_id_type_check CHECK (typeof(current_version_id)='integer')
);

-- 31. request_patch_variant_version
CREATE TABLE request_patch_variant_version (
    id INTEGER PRIMARY KEY CONSTRAINT request_patch_variant_version_id_check CHECK (typeof(id)='integer' AND (id > 0)),
    variant_id INTEGER NOT NULL,
    suffix TEXT,
    is_enabled BOOLEAN NOT NULL,
    expose_in_models BOOLEAN NOT NULL,
    rules_payload TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (variant_id,id),
    CONSTRAINT request_patch_variant_version_variant_id_fkey FOREIGN KEY (variant_id) REFERENCES request_patch_variant(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_patch_variant_version_created_at_check CHECK (typeof(created_at)='integer' AND (created_at >= 0)),
    CONSTRAINT request_patch_variant_version_exposure_check CHECK (NOT expose_in_models OR (is_enabled AND suffix IS NOT NULL)),
    CONSTRAINT request_patch_variant_version_rules_payload_check CHECK (length(CAST(rules_payload AS BLOB)) BETWEEN 2 AND 9592320 AND CASE WHEN json_valid(rules_payload) THEN COALESCE(json_type(rules_payload)='array',0) ELSE 0 END),
    CONSTRAINT request_patch_variant_version_variant_id_type_check CHECK (typeof(variant_id)='integer'),
    CONSTRAINT request_patch_variant_version_is_enabled_check CHECK (typeof(is_enabled)='integer' AND is_enabled IN (0,1)),
    CONSTRAINT request_patch_variant_version_expose_in_models_check CHECK (typeof(expose_in_models)='integer' AND expose_in_models IN (0,1))
);

-- 32. credit_account
CREATE TABLE credit_account (
    user_id INTEGER NOT NULL,
    currency_code TEXT NOT NULL,
    available_amount_picos INTEGER NOT NULL,
    consumed_amount_picos INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK (typeof(user_id)='integer' AND user_id>0),
    CHECK (typeof(available_amount_picos)='integer'),
    CHECK (typeof(consumed_amount_picos)='integer' AND consumed_amount_picos>=0),
    CHECK (typeof(revision)='integer' AND revision>=0),
    CHECK (typeof(updated_at)='integer' AND updated_at>=0),
    PRIMARY KEY (user_id),
    CHECK (currency_code IN ('USD','CNY')),
    CONSTRAINT credit_account_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 33. credit_adjustment_receipt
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
    CHECK (operation IN ('ADD','DEDUCT','SET_TO')),
    CHECK (length(operation_id)=36 AND operation_id=lower(operation_id) AND substr(operation_id,9,1)='-' AND substr(operation_id,14,1)='-' AND substr(operation_id,19,1)='-' AND substr(operation_id,24,1)='-' AND length(replace(operation_id,'-',''))=32 AND replace(operation_id,'-','') NOT GLOB '*[^0-9a-f]*'),
    CHECK ((operation IN ('ADD','DEDUCT') AND requested_amount_picos>0) OR (operation='SET_TO' AND requested_amount_picos>=0)),
    CHECK (length(reason) BETWEEN 1 AND 500 AND reason=trim(reason) AND instr(reason,char(0))=0),
    CONSTRAINT credit_adjustment_receipt_user_id_fkey FOREIGN KEY (user_id) REFERENCES credit_account(user_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 34. credit_replenishment_plan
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
    CHECK (enabled OR next_scheduled_at IS NULL),
    CHECK (updated_at>=created_at),
    CHECK (last_processed_cycle_key IS NULL OR ((last_processed_cycle_key GLOB 'DAILY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' OR last_processed_cycle_key GLOB 'WEEKLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' OR last_processed_cycle_key GLOB 'MONTHLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'))),
    CONSTRAINT credit_replenishment_plan_user_id_fkey FOREIGN KEY (user_id) REFERENCES credit_account(user_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT fk_credit_replenishment_plan_current_version FOREIGN KEY (user_id, current_version_id) REFERENCES credit_replenishment_plan_version(user_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED
);

-- 35. credit_replenishment_plan_version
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
    CHECK (mode IN ('FIXED_GRANT','TOP_UP_TO')),
    CHECK (interval_kind IN ('DAILY','WEEKLY','MONTHLY')),
    CHECK ((mode='FIXED_GRANT' AND (cap_amount_picos IS NULL OR cap_amount_picos>0)) OR (mode='TOP_UP_TO' AND cap_amount_picos IS NULL)),
    CHECK (length(timezone) BETWEEN 1 AND 128),
    CONSTRAINT credit_replenishment_plan_version_user_id_fkey FOREIGN KEY (user_id) REFERENCES credit_replenishment_plan(user_id) ON DELETE RESTRICT ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED
);

CREATE UNIQUE INDEX uq_credit_replenishment_plan_version_owner ON credit_replenishment_plan_version(user_id,id);

-- 36. credit_replenishment_cycle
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
    CHECK (execution_reason IN ('SCHEDULED','PLAN_ENABLED','USER_ENABLED')),
    CHECK (local_cycle_key IS NULL OR ((local_cycle_key GLOB 'DAILY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' OR local_cycle_key GLOB 'WEEKLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' OR local_cycle_key GLOB 'MONTHLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'))),
    CONSTRAINT credit_replenishment_cycle_user_id_fkey FOREIGN KEY (user_id) REFERENCES credit_replenishment_plan(user_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT credit_replenishment_cycle_user_plan_version_fkey FOREIGN KEY (user_id, plan_version_id) REFERENCES credit_replenishment_plan_version(user_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 37. request_record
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
    request_source TEXT NOT NULL CHECK (request_source IN ('STANDARD','ADMIN_DIAGNOSTIC')),
    upstream_request_sent_after_ms INTEGER CHECK (upstream_request_sent_after_ms IS NULL OR (typeof(upstream_request_sent_after_ms)='integer' AND upstream_request_sent_after_ms>=0)),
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
    CONSTRAINT request_record_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_api_key_user_fkey FOREIGN KEY (api_key_id, user_id) REFERENCES api_key(id, user_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_api_key_credential_fkey FOREIGN KEY (api_key_id, api_key_credential_id) REFERENCES api_key_credential(api_key_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_logical_model_version_fkey FOREIGN KEY (logical_model_id, logical_model_version_id) REFERENCES logical_model_version(logical_model_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_model_version_fkey FOREIGN KEY (model_id, model_version_id) REFERENCES model_version(model_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_model_provider_fkey FOREIGN KEY (model_version_id, provider_id) REFERENCES model_version(id, provider_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_provider_version_fkey FOREIGN KEY (provider_id, provider_version_id) REFERENCES provider_version(provider_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_provider_credential_fkey FOREIGN KEY (provider_id, provider_credential_id) REFERENCES provider_credential(provider_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_data_fkey FOREIGN KEY (record_id) REFERENCES request_record_data(request_record_id) ON DELETE RESTRICT ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED
);

-- 38. request_record_data
CREATE TABLE request_record_data (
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
    CONSTRAINT request_record_data_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_data_rate_card_version_id_fkey FOREIGN KEY (rate_card_version_id) REFERENCES rate_card_version(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_data_pricing_adjustment_id_fkey FOREIGN KEY (pricing_adjustment_id) REFERENCES pricing_adjustment(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 39. request_record_tool
CREATE TABLE request_record_tool (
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
    CONSTRAINT request_record_tool_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_tool_rate_card_version_id_fkey FOREIGN KEY (rate_card_version_id) REFERENCES rate_card_version(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_tool_pricing_adjustment_id_fkey FOREIGN KEY (pricing_adjustment_id) REFERENCES pricing_adjustment(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 40. request_artifact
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
    CONSTRAINT request_artifact_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 41. request_sensitive_content_summary
CREATE TABLE request_sensitive_content_summary (
    request_record_id INTEGER PRIMARY KEY,
    summary_payload TEXT NOT NULL CHECK (length(CAST(summary_payload AS BLOB)) BETWEEN 1 AND 65536 AND CASE WHEN json_valid(summary_payload) THEN COALESCE(json_type(summary_payload)='object',0) ELSE 0 END),
    CONSTRAINT request_sensitive_content_summary_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 42. credit_transaction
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
    CHECK (kind IN ('OPENING_GRANT','PERIODIC_GRANT','MANUAL_ADD','MANUAL_DEDUCT','MANUAL_SET','COST_DEBIT')),
    CHECK ((kind='OPENING_GRANT' AND amount_picos>0 AND adjustment_operation_id IS NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='PERIODIC_GRANT' AND amount_picos>0 AND adjustment_operation_id IS NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NOT NULL) OR (kind='MANUAL_ADD' AND amount_picos>0 AND adjustment_operation_id IS NOT NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='MANUAL_DEDUCT' AND amount_picos<0 AND adjustment_operation_id IS NOT NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='MANUAL_SET' AND amount_picos<>0 AND adjustment_operation_id IS NOT NULL AND request_record_id IS NULL AND replenishment_cycle_id IS NULL) OR (kind='COST_DEBIT' AND amount_picos<0 AND adjustment_operation_id IS NULL AND request_record_id IS NOT NULL AND replenishment_cycle_id IS NULL)),
    CONSTRAINT credit_transaction_user_id_fkey FOREIGN KEY (user_id) REFERENCES credit_account(user_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT credit_transaction_adjustment_operation_id_fkey FOREIGN KEY (adjustment_operation_id) REFERENCES credit_adjustment_receipt(operation_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT credit_transaction_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT credit_transaction_replenishment_cycle_id_fkey FOREIGN KEY (replenishment_cycle_id) REFERENCES credit_replenishment_cycle(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 43. operation_audit
CREATE TABLE operation_audit (
    id BIGINT PRIMARY KEY NOT NULL CHECK (typeof(id)='integer' AND id>0),
    occurred_at INTEGER NOT NULL CHECK (typeof(occurred_at)='integer' AND occurred_at>=0),
    actor_user_id INTEGER NOT NULL CHECK (typeof(actor_user_id)='integer' AND actor_user_id>0),
    operation_kind TEXT NOT NULL CHECK (operation_kind IN ('PROVIDER_CREATE','PROVIDER_UPDATE','PROVIDER_DELETE','PROVIDER_BOOTSTRAP','PROVIDER_CREDENTIAL_CREATE','PROVIDER_CREDENTIAL_UPDATE','PROVIDER_CREDENTIAL_DELETE','PROVIDER_CREDENTIAL_REVEAL','MODEL_CREATE','MODEL_UPDATE','MODEL_DELETE','MODEL_BILLING_UPDATE','MODEL_IMPORT','MODEL_BATCH_UPDATE','LOGICAL_MODEL_CREATE','LOGICAL_MODEL_UPDATE','LOGICAL_MODEL_DELETE','REQUEST_PATCH_CREATE','REQUEST_PATCH_REPLACE','REQUEST_PATCH_DELETE','RATE_CARD_CREATE','RATE_CARD_VERSION_CREATE','RATE_CARD_VERSION_CANCEL','PRICING_SCHEDULE_CREATE','PRICING_SCHEDULE_UPDATE','PRICING_SCHEDULE_VERSION_CREATE','PRICING_SCHEDULE_VERSION_CANCEL','PRICING_ADJUSTMENT_CREATE','PRICING_ADJUSTMENT_STOP','PRICING_ADJUSTMENT_DELETE','FX_MANUAL_RECORD','FX_SOURCE_CONFIGURE','USER_CREATE','USER_UPDATE','USER_PASSWORD_RESET','USER_ROLE_CHANGE','USER_TOTP_CLEAR','USER_GROUP_CREATE','USER_GROUP_UPDATE','USER_GROUP_DELETE','USER_GROUP_MEMBERS_REPLACE','DEFAULT_GROUP_SET','USER_KEY_CREATE','USER_KEY_UPDATE','USER_KEY_ROTATE','USER_KEY_SECRET_REPLACE','USER_KEY_REVOKE','USER_KEY_REVEAL','KEY_POLICY_UPDATE','USER_WALLET_ADJUST','USER_PLAN_REPLACE','USER_PLAN_ENABLE','USER_PLAN_DISABLE','DIAGNOSTIC_SETTINGS_UPDATE')),
    result TEXT NOT NULL CHECK (result IN ('SUCCESS','PARTIAL','FAILED','UNKNOWN')),
    target_kind TEXT NOT NULL CHECK (target_kind IN ('PROVIDER','PROVIDER_CREDENTIAL','PHYSICAL_MODEL','LOGICAL_MODEL','REQUEST_PATCH','RATE_CARD','PRICING_SCHEDULE','PRICING_ADJUSTMENT','FX','USER','USER_KEY','USER_WALLET','USER_PLAN','USER_GROUP','GROUP_POLICY','KEY_POLICY','DIAGNOSTIC_SETTINGS','MODEL_BATCH')),
    target_id INTEGER CHECK (target_id IS NULL OR (typeof(target_id)='integer' AND target_id>0)),
    detail_json TEXT NOT NULL CHECK (CASE WHEN json_valid(detail_json) THEN COALESCE(json_type(detail_json)='object',0) ELSE 0 END)
);

CREATE INDEX idx_api_key_user ON api_key(user_id,id);

CREATE INDEX idx_credit_replenishment_cycle_user_executed ON credit_replenishment_cycle(user_id,executed_at,id);

CREATE INDEX idx_credit_replenishment_plan_due ON credit_replenishment_plan(enabled,next_scheduled_at,user_id);

CREATE INDEX idx_credit_transaction_user_created ON credit_transaction(user_id,created_at,id);

CREATE INDEX idx_fx_rate_fact_quote_effective ON fx_rate_fact(quote_currency,effective_at DESC,id DESC);

CREATE INDEX idx_pricing_schedule_version_effective ON pricing_schedule_version(schedule_id,effective_from);

CREATE INDEX idx_rate_card_effective ON rate_card_version(rate_card_id,effective_from DESC,created_at DESC,id DESC);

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

CREATE INDEX idx_user_auth_session_user_idle ON user_auth_session(user_id,idle_expires_at,id);

CREATE INDEX idx_user_group_member_group ON user_group_member(group_id,user_id);

CREATE INDEX idx_user_group_model_rule_group ON user_group_model_rule(group_id);

CREATE INDEX operation_audit_actor_time ON operation_audit(actor_user_id,occurred_at DESC,id DESC);

CREATE INDEX operation_audit_kind_time ON operation_audit(operation_kind,occurred_at DESC,id DESC);

CREATE INDEX operation_audit_result_time ON operation_audit(result,occurred_at DESC,id DESC);

CREATE INDEX operation_audit_target_time ON operation_audit(target_kind,target_id,occurred_at DESC,id DESC);

CREATE INDEX operation_audit_time ON operation_audit(occurred_at DESC,id DESC);

CREATE INDEX request_record_data_request_transform ON request_record_data(request_transform_status,request_record_id);

CREATE INDEX request_record_data_response_transform ON request_record_data(response_transform_status,request_record_id);

CREATE INDEX request_record_source_time ON request_record(request_source,received_at DESC,record_id DESC);

CREATE UNIQUE INDEX uq_api_key_active_credential ON api_key_credential(api_key_id) WHERE revoked_at IS NULL;

CREATE UNIQUE INDEX uq_api_key_active_hash ON api_key_credential(api_key_hash) WHERE api_key_hash IS NOT NULL;

CREATE UNIQUE INDEX uq_credit_replenishment_cycle_user_key ON credit_replenishment_cycle(user_id,local_cycle_key);

CREATE UNIQUE INDEX uq_credit_transaction_adjustment ON credit_transaction(adjustment_operation_id) WHERE adjustment_operation_id IS NOT NULL;

CREATE UNIQUE INDEX uq_credit_transaction_cycle ON credit_transaction(replenishment_cycle_id) WHERE replenishment_cycle_id IS NOT NULL;

CREATE UNIQUE INDEX uq_credit_transaction_request ON credit_transaction(request_record_id) WHERE request_record_id IS NOT NULL;

CREATE UNIQUE INDEX uq_logical_model_live_public_name ON logical_model(current_public_name) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_model_live_public_name ON model(provider_id,current_public_name) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_pricing_schedule_effective_live ON pricing_schedule_version(schedule_id,effective_from) WHERE cancelled_at IS NULL;

CREATE UNIQUE INDEX uq_provider_live_key ON provider(provider_key) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_provider_live_name ON provider(name) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_rate_card_effective_live ON rate_card_version(rate_card_id,effective_from) WHERE cancelled_at IS NULL;

CREATE UNIQUE INDEX uq_request_patch_variant_scope
ON request_patch_variant(provider_id,request_contract,COALESCE(model_id,0),COALESCE(current_suffix,''))
WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_request_record_request_id ON request_record(request_id);

CREATE UNIQUE INDEX uq_user_group_live_name ON user_group(name) WHERE deleted_at IS NULL;

CREATE UNIQUE INDEX uq_user_group_logical_rule ON user_group_model_rule(group_id,effect,logical_model_id) WHERE target_kind='LOGICAL_MODEL';

CREATE UNIQUE INDEX uq_user_group_model_rule ON user_group_model_rule(group_id,effect,model_id) WHERE target_kind='MODEL';

CREATE UNIQUE INDEX uq_user_group_provider_rule ON user_group_model_rule(group_id,effect,provider_id) WHERE target_kind='PROVIDER';

CREATE UNIQUE INDEX uq_users_single_admin ON users(role) WHERE role='admin';

CREATE TRIGGER operation_audit_no_delete BEFORE DELETE ON operation_audit BEGIN SELECT RAISE(ABORT,'operation record is append-only'); END;

CREATE TRIGGER operation_audit_no_update BEFORE UPDATE ON operation_audit BEGIN SELECT RAISE(ABORT,'operation record is append-only'); END;

CREATE TRIGGER trg_admin_enabled BEFORE UPDATE OF is_enabled ON users
WHEN OLD.role='admin' AND NEW.is_enabled<>1
BEGIN SELECT RAISE(ABORT,'admin cannot be disabled'); END;

CREATE TRIGGER trg_admin_no_delete BEFORE DELETE ON users WHEN OLD.role='admin'
BEGIN SELECT RAISE(ABORT,'admin cannot be deleted'); END;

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

CREATE TRIGGER trg_billing_profile_identity BEFORE UPDATE ON model_billing_profile WHEN NEW.id IS NOT OLD.id OR NEW.model_id IS NOT OLD.model_id OR NEW.billing_scene IS NOT OLD.billing_scene OR NEW.created_at IS NOT OLD.created_at BEGIN SELECT RAISE(ABORT,'accounting profile identity is immutable'); END;

CREATE TRIGGER trg_credit_account_wallet_identity_immutable BEFORE UPDATE ON credit_account WHEN NEW.user_id IS NOT OLD.user_id OR NEW.currency_code IS NOT OLD.currency_code BEGIN SELECT RAISE(ABORT,'identity or capture is immutable'); END;

CREATE TRIGGER trg_credit_adjustment_receipt_immutable_delete BEFORE DELETE ON credit_adjustment_receipt BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_credit_adjustment_receipt_immutable_update BEFORE UPDATE ON credit_adjustment_receipt BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_credit_replenishment_cycle_immutable_delete BEFORE DELETE ON credit_replenishment_cycle BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_credit_replenishment_cycle_immutable_update BEFORE UPDATE ON credit_replenishment_cycle BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_credit_replenishment_plan_plan_owner_immutable BEFORE UPDATE ON credit_replenishment_plan WHEN NEW.user_id IS NOT OLD.user_id OR NEW.created_at IS NOT OLD.created_at BEGIN SELECT RAISE(ABORT,'identity or capture is immutable'); END;

CREATE TRIGGER trg_credit_replenishment_plan_version_immutable_delete BEFORE DELETE ON credit_replenishment_plan_version BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_credit_replenishment_plan_version_immutable_update BEFORE UPDATE ON credit_replenishment_plan_version BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_credit_transaction_immutable_delete BEFORE DELETE ON credit_transaction BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_credit_transaction_immutable_update BEFORE UPDATE ON credit_transaction BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_credit_transaction_source_owner BEFORE INSERT ON credit_transaction WHEN (NEW.adjustment_operation_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM credit_adjustment_receipt r WHERE r.operation_id=NEW.adjustment_operation_id AND r.user_id=NEW.user_id AND ((NEW.kind='MANUAL_ADD' AND r.operation='ADD' AND NEW.amount_picos=r.requested_amount_picos) OR (NEW.kind='MANUAL_DEDUCT' AND r.operation='DEDUCT' AND NEW.amount_picos=-r.requested_amount_picos) OR (NEW.kind='MANUAL_SET' AND r.operation='SET_TO')))) OR (NEW.request_record_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM request_record r WHERE r.record_id=NEW.request_record_id AND r.user_id=NEW.user_id)) OR (NEW.replenishment_cycle_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM credit_replenishment_cycle c WHERE c.id=NEW.replenishment_cycle_id AND c.user_id=NEW.user_id)) BEGIN SELECT RAISE(ABORT,'ledger source owner mismatch'); END;

CREATE TRIGGER trg_fx_rate_fact_immutable_delete BEFORE DELETE ON fx_rate_fact BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_fx_rate_fact_immutable_update BEFORE UPDATE ON fx_rate_fact BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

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

CREATE TRIGGER trg_immutable_logical_capability_delete BEFORE DELETE ON logical_model_version_capability BEGIN SELECT RAISE(ABORT,'logical_model_version_capability is immutable'); END;

CREATE TRIGGER trg_immutable_logical_capability_update BEFORE UPDATE ON logical_model_version_capability BEGIN SELECT RAISE(ABORT,'logical_model_version_capability is immutable'); END;

CREATE TRIGGER trg_immutable_logical_version_delete BEFORE DELETE ON logical_model_version BEGIN SELECT RAISE(ABORT, 'logical_model_version is immutable'); END;

CREATE TRIGGER trg_immutable_logical_version_update BEFORE UPDATE ON logical_model_version BEGIN SELECT RAISE(ABORT, 'logical_model_version is immutable'); END;

CREATE TRIGGER trg_immutable_model_capability_delete BEFORE DELETE ON model_version_capability BEGIN SELECT RAISE(ABORT,'model_version_capability is immutable'); END;

CREATE TRIGGER trg_immutable_model_capability_update BEFORE UPDATE ON model_version_capability BEGIN SELECT RAISE(ABORT,'model_version_capability is immutable'); END;

CREATE TRIGGER trg_immutable_model_version_delete BEFORE DELETE ON model_version BEGIN SELECT RAISE(ABORT, 'model_version is immutable'); END;

CREATE TRIGGER trg_immutable_model_version_update BEFORE UPDATE ON model_version BEGIN SELECT RAISE(ABORT, 'model_version is immutable'); END;

CREATE TRIGGER trg_immutable_provider_version_delete
BEFORE DELETE ON provider_version
BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;

CREATE TRIGGER trg_immutable_provider_version_update
BEFORE UPDATE ON provider_version
BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;

CREATE TRIGGER trg_immutable_sensitive_summary_update BEFORE UPDATE ON request_sensitive_content_summary
BEGIN SELECT RAISE(ABORT, 'sensitive summary is immutable'); END;

CREATE TRIGGER trg_logical_version_policy BEFORE INSERT ON logical_model_version
WHEN NEW.capability_policy='FOLLOW_TARGET' AND EXISTS (
    SELECT 1 FROM logical_model_version_capability WHERE logical_model_version_id=NEW.id)
BEGIN SELECT RAISE(ABORT,'FOLLOW_TARGET cannot persist declared capabilities'); END;

CREATE TRIGGER trg_pricing_adjustment_content_immutable BEFORE UPDATE ON pricing_adjustment WHEN NEW.id IS NOT OLD.id OR NEW.model_id IS NOT OLD.model_id OR NEW.name IS NOT OLD.name OR NEW.description IS NOT OLD.description OR NEW.factor_permille IS NOT OLD.factor_permille OR NEW.starts_at IS NOT OLD.starts_at OR NEW.ends_at IS NOT OLD.ends_at OR NEW.created_at IS NOT OLD.created_at OR OLD.stopped_at IS NOT NULL OR NEW.stopped_at IS NULL BEGIN SELECT RAISE(ABORT,'pricing adjustment content is immutable'); END;

CREATE TRIGGER trg_pricing_adjustment_insert_guard BEFORE INSERT ON pricing_adjustment
WHEN NEW.stopped_at IS NOT NULL
 OR NOT EXISTS (SELECT 1 FROM model WHERE id=NEW.model_id AND deleted_at IS NULL)
 OR EXISTS (SELECT 1 FROM pricing_adjustment a WHERE a.model_id=NEW.model_id AND NEW.starts_at<COALESCE(a.stopped_at,a.ends_at) AND a.starts_at<NEW.ends_at)
BEGIN SELECT RAISE(ABORT,'pricing adjustment creation or interval is invalid'); END;

CREATE TRIGGER trg_pricing_schedule_version_immutable_delete BEFORE DELETE ON pricing_schedule_version
BEGIN SELECT RAISE(ABORT,'pricing_schedule_version is immutable'); END;

CREATE TRIGGER trg_pricing_schedule_version_immutable_update BEFORE UPDATE ON pricing_schedule_version
WHEN NEW.id IS NOT OLD.id OR NEW.schedule_id IS NOT OLD.schedule_id
  OR NEW.effective_from IS NOT OLD.effective_from OR NEW.schedule_payload IS NOT OLD.schedule_payload OR NEW.created_at IS NOT OLD.created_at
  OR OLD.cancelled_at IS NOT NULL OR NEW.cancelled_at IS NULL OR NEW.cancellation_reason IS NULL
BEGIN SELECT RAISE(ABORT,'pricing_schedule_version content is immutable'); END;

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
                AND OLD.secret_ciphertext IS NOT NULL AND OLD.secret_nonce IS NOT NULL AND OLD.secret_key_fingerprint IS NOT NULL AND OLD.secret_hmac IS NOT NULL
                AND NEW.secret_ciphertext IS NOT NULL AND NEW.secret_nonce IS NOT NULL AND NEW.secret_key_fingerprint IS NOT NULL AND NEW.secret_hmac IS NOT NULL
                AND (NEW.secret_ciphertext <> OLD.secret_ciphertext OR NEW.secret_nonce <> OLD.secret_nonce OR NEW.secret_key_fingerprint <> OLD.secret_key_fingerprint)
            )
        )) OR
        (OLD.deleted_at IS NULL AND NEW.deleted_at IS NOT NULL AND NEW.is_enabled = FALSE
         AND NEW.secret_ciphertext IS NULL AND NEW.secret_nonce IS NULL
         AND NEW.secret_key_fingerprint IS NULL AND NEW.secret_hmac IS NULL)
    )
)
BEGIN SELECT RAISE(ABORT, 'Provider Credential identity or Secret cannot be replaced'); END;

CREATE TRIGGER trg_provider_credential_no_delete BEFORE DELETE ON provider_credential
BEGIN SELECT RAISE(ABORT, 'Provider Credential cannot be deleted'); END;

CREATE TRIGGER trg_rate_card_identity BEFORE UPDATE ON rate_card WHEN NEW.id IS NOT OLD.id OR NEW.billing_scene IS NOT OLD.billing_scene OR NEW.currency_code IS NOT OLD.currency_code OR NEW.created_at IS NOT OLD.created_at BEGIN SELECT RAISE(ABORT,'Rate Card identity is immutable'); END;

CREATE TRIGGER trg_rate_card_version_immutable_delete BEFORE DELETE ON rate_card_version BEGIN SELECT RAISE(ABORT,'configuration version is immutable'); END;

CREATE TRIGGER trg_rate_card_version_immutable_update BEFORE UPDATE ON rate_card_version WHEN NEW.id IS NOT OLD.id OR NEW.rate_card_id IS NOT OLD.rate_card_id OR NEW.effective_from IS NOT OLD.effective_from OR NEW.pricing_payload IS NOT OLD.pricing_payload OR NEW.schedule_id IS NOT OLD.schedule_id OR NEW.created_at IS NOT OLD.created_at OR OLD.cancelled_at IS NOT NULL OR NEW.cancelled_at IS NULL OR NEW.cancellation_reason IS NULL BEGIN SELECT RAISE(ABORT,'configuration version is immutable'); END;

CREATE TRIGGER trg_request_artifact_capture_immutable BEFORE UPDATE ON request_artifact WHEN NEW.request_record_id IS NOT OLD.request_record_id OR NEW.artifact_kind IS NOT OLD.artifact_kind OR NEW.storage_backend IS NOT OLD.storage_backend OR NEW.captured_at IS NOT OLD.captured_at OR NEW.partial_reason IS NOT OLD.partial_reason OR NEW.failure_code IS NOT OLD.failure_code OR NEW.content_type IS NOT OLD.content_type OR NEW.content_encoding IS NOT OLD.content_encoding OR NEW.original_size_bytes IS NOT OLD.original_size_bytes OR NEW.stored_size_bytes IS NOT OLD.stored_size_bytes OR NEW.content_sha256 IS NOT OLD.content_sha256 OR NEW.object_sha256 IS NOT OLD.object_sha256 BEGIN SELECT RAISE(ABORT,'identity or capture is immutable'); END;

CREATE TRIGGER trg_request_artifact_state_time BEFORE UPDATE ON request_artifact WHEN (NEW.object_state IS OLD.object_state AND NEW.object_state_updated_at IS NOT OLD.object_state_updated_at) OR (NEW.object_state IS NOT OLD.object_state AND NEW.object_state_updated_at<OLD.object_state_updated_at) BEGIN SELECT RAISE(ABORT,'artifact state time mismatch'); END;

CREATE TRIGGER trg_request_patch_variant_scope_immutable BEFORE UPDATE ON request_patch_variant
WHEN NEW.id IS NOT OLD.id OR NEW.provider_id IS NOT OLD.provider_id
 OR NEW.request_contract IS NOT OLD.request_contract OR NEW.model_id IS NOT OLD.model_id
 OR NEW.created_at IS NOT OLD.created_at
BEGIN SELECT RAISE(ABORT,'request patch scope is immutable'); END;

CREATE TRIGGER trg_request_patch_variant_version_immutable_delete BEFORE DELETE ON request_patch_variant_version BEGIN SELECT RAISE(ABORT,'configuration version is immutable'); END;

CREATE TRIGGER trg_request_patch_variant_version_immutable_update BEFORE UPDATE ON request_patch_variant_version BEGIN SELECT RAISE(ABORT,'configuration version is immutable'); END;

CREATE TRIGGER trg_request_record_data_immutable_delete BEFORE DELETE ON request_record_data BEGIN SELECT RAISE(ABORT,'V24 fact is immutable'); END;

CREATE TRIGGER trg_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'V24 fact is immutable'); END;

CREATE TRIGGER trg_request_record_immutable_delete BEFORE DELETE ON request_record BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_request_record_immutable_update BEFORE UPDATE ON request_record BEGIN SELECT RAISE(ABORT,'fact is immutable'); END;

CREATE TRIGGER trg_request_record_tool_immutable_delete BEFORE DELETE ON request_record_tool BEGIN SELECT RAISE(ABORT,'V24 fact is immutable'); END;

CREATE TRIGGER trg_request_record_tool_immutable_update BEFORE UPDATE ON request_record_tool BEGIN SELECT RAISE(ABORT,'V24 fact is immutable'); END;

CREATE TRIGGER trg_request_record_tool_owner BEFORE INSERT ON request_record_tool WHEN (NEW.model_version_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM request_record r JOIN model_version v ON v.id=NEW.model_version_id AND v.provider_id=r.provider_id WHERE r.record_id=NEW.request_record_id)) OR (NEW.wallet_amount_picos>0 AND NOT EXISTS(SELECT 1 FROM request_record_data d WHERE d.request_record_id=NEW.request_record_id AND d.wallet_currency_code IS NOT NULL)) BEGIN SELECT RAISE(ABORT,'tool owner mismatch'); END;

CREATE TRIGGER trg_sealed_logical_capability_insert BEFORE INSERT ON logical_model_version_capability
WHEN EXISTS (SELECT 1 FROM logical_model_version WHERE id=NEW.logical_model_version_id)
BEGIN SELECT RAISE(ABORT,'logical_model_version capability content is already sealed'); END;

CREATE TRIGGER trg_sealed_model_capability_insert BEFORE INSERT ON model_version_capability
WHEN EXISTS (SELECT 1 FROM model_version WHERE id=NEW.model_version_id)
BEGIN SELECT RAISE(ABORT,'model_version capability content is already sealed'); END;

CREATE TRIGGER trg_sensitive_policy_identity BEFORE UPDATE ON user_sensitive_content_policy
WHEN NEW.user_id <> OLD.user_id OR NEW.created_at <> OLD.created_at
     OR NEW.policy_revision < OLD.policy_revision OR NEW.policy_revision > OLD.policy_revision + 1
BEGIN SELECT RAISE(ABORT, 'sensitive policy identity or revision is invalid'); END;

CREATE TRIGGER trg_sensitive_summary_matches_record BEFORE INSERT ON request_sensitive_content_summary
WHEN NOT EXISTS (
    SELECT 1 FROM request_record r WHERE r.record_id = NEW.request_record_id
    AND r.request_id = json_extract(NEW.summary_payload, '$.request_id')
    AND r.user_id = json_extract(NEW.summary_payload, '$.user_id')
)
BEGIN SELECT RAISE(ABORT, 'sensitive summary does not match request ownership'); END;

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

CREATE TRIGGER trg_user_key_owner_immutable BEFORE UPDATE OF user_id ON api_key
WHEN NEW.user_id <> OLD.user_id
BEGIN SELECT RAISE(ABORT,'API Key User owner is immutable'); END;

CREATE TRIGGER trg_user_role_change BEFORE UPDATE OF role ON users
WHEN NEW.role<>OLD.role AND (
    OLD.role='admin' OR NEW.role='admin'
    OR NEW.revision<>OLD.revision+1 OR NEW.credential_revision<>OLD.credential_revision+1
    OR NEW.credential_epoch=OLD.credential_epoch
    OR NEW.updated_at<OLD.updated_at
    OR NEW.password_verifier IS NOT OLD.password_verifier
    OR NEW.nickname IS NOT OLD.nickname OR NEW.is_enabled IS NOT OLD.is_enabled)
BEGIN SELECT RAISE(ABORT,'role change requires both revisions and a new credential epoch'); END;

CREATE TRIGGER trg_user_totp_enabled_insert BEFORE INSERT ON user_totp
WHEN NOT EXISTS(SELECT 1 FROM users WHERE id=NEW.user_id AND is_enabled=1)
BEGIN SELECT RAISE(ABORT,'TOTP requires enabled User'); END;

CREATE TRIGGER trg_user_totp_owner_immutable BEFORE UPDATE OF user_id ON user_totp
WHEN NEW.user_id<>OLD.user_id BEGIN SELECT RAISE(ABORT,'TOTP owner is immutable'); END;
