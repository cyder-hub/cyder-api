-- Approved 1.0 database base specification; execution order is defined in ../1.0-rebase.md.
-- Business schema only. Bootstrap owns the outer transaction, registration and four setting seeds.
-- Target: 43 business tables, 386 columns. No history conversion or data import.


CREATE FUNCTION public.json_text_valid(value text)
 RETURNS boolean
 LANGUAGE plpgsql
 IMMUTABLE STRICT
AS $function$
BEGIN PERFORM value::JSONB; RETURN TRUE; EXCEPTION WHEN invalid_text_representation THEN RETURN FALSE; END $function$;

CREATE FUNCTION public.json_text_type(value text, path text DEFAULT '$'::text)
 RETURNS text
 LANGUAGE plpgsql
 IMMUTABLE STRICT
AS $function$
DECLARE node JSONB; kind TEXT;
BEGIN
 node:=value::JSONB;
 IF path<>'$' THEN node:=node #> string_to_array(substr(path,3),'.'); END IF;
 kind:=jsonb_typeof(node);
 IF kind='number' THEN RETURN CASE WHEN node::TEXT ~ '^-?[0-9]+$' THEN 'integer' ELSE 'real' END; END IF;
 IF kind='boolean' THEN RETURN node::TEXT; END IF;
 RETURN kind;
EXCEPTION WHEN invalid_text_representation THEN RETURN NULL;
END $function$;

CREATE FUNCTION public.system_setting_value_valid(key text, value text)
 RETURNS boolean
 LANGUAGE plpgsql
 IMMUTABLE STRICT
AS $function$
DECLARE node JSONB; amount NUMERIC;
BEGIN
 node:=value::JSONB;
 IF key='fx.automatic_enabled' THEN RETURN jsonb_typeof(node)='boolean'; END IF;
 IF key IN ('user.default_group_id','diagnostic.consumer_key_id') AND jsonb_typeof(node)='null' THEN RETURN TRUE; END IF;
 IF jsonb_typeof(node)<>'number' OR node::TEXT !~ '^-?[0-9]+$' THEN RETURN FALSE; END IF;
 amount:=(node::TEXT)::NUMERIC;
 RETURN CASE key WHEN 'user.max_keys_per_user' THEN amount BETWEEN 1 AND 2147483647
 WHEN 'user.default_group_id' THEN amount BETWEEN 1 AND 9223372036854775807
 WHEN 'diagnostic.consumer_key_id' THEN amount BETWEEN 1 AND 9223372036854775807 ELSE FALSE END;
EXCEPTION WHEN invalid_text_representation OR numeric_value_out_of_range THEN RETURN FALSE;
END
$function$;

CREATE FUNCTION public.date_text_valid(value text)
 RETURNS boolean
 LANGUAGE plpgsql
 IMMUTABLE STRICT
AS $function$
BEGIN
 RETURN length(value)=10 AND value ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$' AND to_char(value::DATE,'YYYY-MM-DD')=value;
EXCEPTION WHEN invalid_datetime_format OR datetime_field_overflow THEN RETURN FALSE;
END
$function$;

-- 01. system_setting
CREATE TABLE public.system_setting (
    setting_key TEXT NOT NULL,
    value_json TEXT NOT NULL,
    revision BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT system_setting_pkey PRIMARY KEY (setting_key),
    CONSTRAINT system_setting_check CHECK (system_setting_value_valid(setting_key, value_json)),
    CONSTRAINT system_setting_revision_check CHECK ((revision >= 0)),
    CONSTRAINT system_setting_setting_key_check CHECK ((setting_key = ANY (ARRAY['user.max_keys_per_user'::text, 'user.default_group_id'::text, 'fx.automatic_enabled'::text, 'diagnostic.consumer_key_id'::text]))),
    CONSTRAINT system_setting_updated_at_check CHECK ((updated_at >= 0)),
    CONSTRAINT system_setting_value_json_check CHECK (((octet_length(value_json) <= 128) AND json_text_valid(value_json)))
);

-- 02. users
CREATE TABLE public.users (
    id BIGINT NOT NULL,
    username TEXT COLLATE "C" NOT NULL,
    nickname TEXT NOT NULL,
    is_enabled BOOLEAN NOT NULL,
    revision BIGINT NOT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    role TEXT NOT NULL DEFAULT 'user'::text,
    password_verifier TEXT NOT NULL,
    credential_epoch TEXT NOT NULL,
    credential_revision BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT users_pkey PRIMARY KEY (id),
    CONSTRAINT users_username_key UNIQUE (username),
    CONSTRAINT users_check CHECK ((updated_at >= created_at)),
    CONSTRAINT users_check1 CHECK (((role = ANY (ARRAY['admin'::text, 'manager'::text, 'user'::text])) AND ((role <> 'admin'::text) OR (is_enabled = true)))),
    CONSTRAINT users_created_at_check CHECK ((created_at >= 0)),
    CONSTRAINT users_credential_epoch_check CHECK (((length(credential_epoch) = 36) AND (credential_epoch = lower(credential_epoch)))),
    CONSTRAINT users_credential_revision_check CHECK (credential_revision >= 1),
    CONSTRAINT users_id_check CHECK ((id > 0)),
    CONSTRAINT users_is_enabled_check CHECK ((is_enabled = ANY (ARRAY[false, true]))),
    CONSTRAINT users_nickname_check CHECK ((length(btrim(nickname, ((((((((((((((((((((((((chr(9) || chr(10)) || chr(11)) || chr(12)) || chr(13)) || chr(32)) || chr(133)) || chr(160)) || chr(5760)) || chr(8192)) || chr(8193)) || chr(8194)) || chr(8195)) || chr(8196)) || chr(8197)) || chr(8198)) || chr(8199)) || chr(8200)) || chr(8201)) || chr(8202)) || chr(8232)) || chr(8233)) || chr(8239)) || chr(8287)) || chr(12288)))) > 0)),
    CONSTRAINT users_password_verifier_check CHECK (length(password_verifier) BETWEEN 20 AND 1024 AND substr(password_verifier,1,10)='$argon2id$'),
    CONSTRAINT users_revision_check CHECK ((revision >= 0)),
    CONSTRAINT users_username_check CHECK ((((length(username) >= 1) AND (length(username) <= 64)) AND (username ~ '^[a-z0-9_-]+$'::text)))
);

-- 03. user_auth_session
CREATE TABLE public.user_auth_session (
    id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    current_refresh_jti TEXT NOT NULL,
    refresh_generation BIGINT NOT NULL,
    signing_key_id TEXT NOT NULL,
    credential_epoch TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    last_rotated_at BIGINT NOT NULL,
    idle_expires_at BIGINT NOT NULL,
    absolute_expires_at BIGINT NOT NULL,
    revoked_at BIGINT,
    revoked_reason TEXT,
    CONSTRAINT user_auth_session_pkey PRIMARY KEY (id),
    CONSTRAINT user_auth_session_current_refresh_jti_key UNIQUE (current_refresh_jti),
    CONSTRAINT user_auth_session_check CHECK ((last_rotated_at >= created_at)),
    CONSTRAINT user_auth_session_check1 CHECK ((idle_expires_at >= last_rotated_at)),
    CONSTRAINT user_auth_session_check2 CHECK ((absolute_expires_at >= idle_expires_at)),
    CONSTRAINT user_auth_session_check3 CHECK (((revoked_at IS NULL) OR (revoked_at >= created_at))),
    CONSTRAINT user_auth_session_check4 CHECK (((revoked_at IS NULL) = (revoked_reason IS NULL))),
    CONSTRAINT user_auth_session_created_at_check CHECK ((created_at >= 0)),
    CONSTRAINT user_auth_session_credential_epoch_check CHECK (((length(credential_epoch) = 36) AND (credential_epoch = lower(credential_epoch)))),
    CONSTRAINT user_auth_session_current_refresh_jti_check CHECK (((length(current_refresh_jti) >= 1) AND (length(current_refresh_jti) <= 128))),
    CONSTRAINT user_auth_session_id_check CHECK ((id > 0)),
    CONSTRAINT user_auth_session_refresh_generation_check CHECK ((refresh_generation >= 0)),
    CONSTRAINT user_auth_session_revoked_reason_check CHECK (((revoked_reason IS NULL) OR ((length(revoked_reason) >= 1) AND (length(revoked_reason) <= 128)))),
    CONSTRAINT user_auth_session_signing_key_id_check CHECK (((length(signing_key_id) >= 1) AND (length(signing_key_id) <= 128))),
    CONSTRAINT user_auth_session_user_id_check CHECK ((user_id > 0)),
    CONSTRAINT user_auth_session_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 04. user_totp
CREATE TABLE public.user_totp (
    user_id BIGINT NOT NULL,
    secret_ciphertext BYTEA NOT NULL,
    secret_nonce BYTEA NOT NULL,
    secret_key_fingerprint TEXT NOT NULL,
    last_accepted_step BIGINT NOT NULL,
    enabled_at BIGINT NOT NULL,
    CONSTRAINT user_totp_pkey PRIMARY KEY (user_id),
    CONSTRAINT user_totp_enabled_at_check CHECK ((enabled_at >= 0)),
    CONSTRAINT user_totp_last_accepted_step_check CHECK ((last_accepted_step >= 0)),
    CONSTRAINT user_totp_secret_ciphertext_check CHECK (((octet_length(secret_ciphertext) >= 1) AND (octet_length(secret_ciphertext) <= 4096))),
    CONSTRAINT user_totp_secret_key_fingerprint_check CHECK ((secret_key_fingerprint ~ '^[0-9a-f]{64}$'::text)),
    CONSTRAINT user_totp_secret_nonce_check CHECK ((octet_length(secret_nonce) = 24)),
    CONSTRAINT user_totp_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 05. user_totp_recovery_code
CREATE TABLE public.user_totp_recovery_code (
    user_id BIGINT NOT NULL,
    code_id TEXT NOT NULL,
    code_verifier TEXT NOT NULL,
    CONSTRAINT user_totp_recovery_code_pkey PRIMARY KEY (user_id, code_id),
    CONSTRAINT user_totp_recovery_code_code_id_check CHECK (((length(code_id) = 4) AND (code_id = upper(code_id)) AND (code_id ~ '^[0123456789ABCDEFGHJKMNPQRSTVWXYZ]+$'::text))),
    CONSTRAINT user_totp_recovery_code_code_verifier_check CHECK (((length(code_verifier) >= 20) AND (length(code_verifier) <= 1024))),
    CONSTRAINT user_totp_recovery_code_user_id_check CHECK ((user_id > 0)),
    CONSTRAINT user_totp_recovery_code_user_id_fkey FOREIGN KEY (user_id) REFERENCES user_totp(user_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 06. api_key
CREATE TABLE public.api_key (
    id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    is_enabled BOOLEAN NOT NULL,
    expires_at BIGINT,
    revision BIGINT NOT NULL,
    revoked_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT api_key_pkey PRIMARY KEY (id),
    CONSTRAINT api_key_id_user_id_key UNIQUE (id, user_id),
    CONSTRAINT api_key_expires_at_check CHECK (((expires_at IS NULL) OR (expires_at >= 0))),
    CONSTRAINT api_key_id_check CHECK ((id > 0)),
    CONSTRAINT api_key_is_enabled_check CHECK ((is_enabled = ANY (ARRAY[false, true]))),
    CONSTRAINT api_key_name_check CHECK (((length(name) >= 1) AND (length(name) <= 120))),
    CONSTRAINT api_key_revision_check CHECK ((revision >= 0)),
    CONSTRAINT api_key_user_id_check CHECK ((user_id > 0)),
    CONSTRAINT api_key_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 07. api_key_credential
CREATE TABLE public.api_key_credential (
    id BIGINT NOT NULL,
    api_key_id BIGINT NOT NULL,
    api_key_hash TEXT,
    key_mask TEXT NOT NULL,
    secret_ciphertext BYTEA,
    secret_nonce BYTEA,
    secret_key_fingerprint TEXT,
    created_at BIGINT NOT NULL,
    revoked_at BIGINT,
    CONSTRAINT api_key_credential_pkey PRIMARY KEY (id),
    CONSTRAINT api_key_credential_api_key_id_id_key UNIQUE (api_key_id, id),
    CONSTRAINT api_key_credential_check CHECK ((((revoked_at IS NULL) AND (api_key_hash IS NOT NULL)) OR ((revoked_at IS NOT NULL) AND (api_key_hash IS NULL) AND (secret_ciphertext IS NULL) AND (secret_nonce IS NULL) AND (secret_key_fingerprint IS NULL)))),
    CONSTRAINT api_key_credential_id_check CHECK ((id > 0)),
    CONSTRAINT api_key_credential_key_mask_check CHECK (((length(key_mask) >= 1) AND (length(key_mask) <= 128))),
    CONSTRAINT api_key_credential_secret_check CHECK ((secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_key_fingerprint IS NULL) OR (secret_ciphertext IS NOT NULL AND secret_nonce IS NOT NULL AND secret_key_fingerprint IS NOT NULL AND octet_length(secret_ciphertext)>0 AND octet_length(secret_nonce)=24 AND secret_key_fingerprint ~ '^[0-9a-f]{64}$')),
    CONSTRAINT api_key_credential_api_key_id_fkey FOREIGN KEY (api_key_id) REFERENCES api_key(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 08. user_admission_policy
CREATE TABLE public.user_admission_policy (
    user_id BIGINT NOT NULL,
    rate_limit_rpm INTEGER,
    max_concurrent_requests INTEGER,
    revision BIGINT NOT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT user_admission_policy_pkey PRIMARY KEY (user_id),
    CONSTRAINT user_admission_policy_check CHECK ((updated_at >= created_at)),
    CONSTRAINT user_admission_policy_created_at_check CHECK ((created_at >= 0)),
    CONSTRAINT user_admission_policy_max_concurrent_requests_check CHECK (((max_concurrent_requests IS NULL) OR ((max_concurrent_requests >= 1) AND (max_concurrent_requests <= 2147483647)))),
    CONSTRAINT user_admission_policy_rate_limit_rpm_check CHECK (((rate_limit_rpm IS NULL) OR ((rate_limit_rpm >= 1) AND (rate_limit_rpm <= 2147483647)))),
    CONSTRAINT user_admission_policy_revision_check CHECK ((revision >= 0)),
    CONSTRAINT user_admission_policy_user_id_check CHECK ((user_id > 0)),
    CONSTRAINT user_admission_policy_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 09. user_group
CREATE TABLE public.user_group (
    id BIGINT NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    default_action TEXT NOT NULL DEFAULT 'DENY'::text,
    is_enabled BOOLEAN NOT NULL DEFAULT true,
    revision BIGINT NOT NULL DEFAULT 0,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    deleted_at BIGINT,
    CONSTRAINT user_group_pkey PRIMARY KEY (id),
    CONSTRAINT user_group_check CHECK ((updated_at >= created_at)),
    CONSTRAINT user_group_check1 CHECK (((deleted_at IS NULL) OR (deleted_at >= created_at))),
    CONSTRAINT user_group_created_at_check CHECK ((created_at >= 0)),
    CONSTRAINT user_group_default_action_check CHECK ((default_action = ANY (ARRAY['ALLOW'::text, 'DENY'::text]))),
    CONSTRAINT user_group_id_check CHECK ((id > 0)),
    CONSTRAINT user_group_name_check CHECK (((length(btrim(name)) > 0) AND (name = btrim(name)))),
    CONSTRAINT user_group_revision_check CHECK ((revision >= 0))
);

-- 10. user_group_member
CREATE TABLE public.user_group_member (
    user_id BIGINT NOT NULL,
    group_id BIGINT NOT NULL,
    CONSTRAINT user_group_member_pkey PRIMARY KEY (user_id, group_id),
    CONSTRAINT user_group_member_group_id_fkey FOREIGN KEY (group_id) REFERENCES user_group(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT user_group_member_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 11. user_sensitive_content_policy
CREATE TABLE public.user_sensitive_content_policy (
    user_id BIGINT NOT NULL,
    policy_revision BIGINT NOT NULL,
    ciphertext BYTEA NOT NULL,
    nonce BYTEA NOT NULL,
    key_fingerprint TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT user_sensitive_content_policy_pkey PRIMARY KEY (user_id),
    CONSTRAINT user_sensitive_content_policy_check CHECK ((updated_at >= created_at)),
    CONSTRAINT user_sensitive_content_policy_ciphertext_check CHECK ((octet_length(ciphertext) >= 16)),
    CONSTRAINT user_sensitive_content_policy_created_at_check CHECK ((created_at >= 0)),
    CONSTRAINT user_sensitive_content_policy_key_fingerprint_check CHECK ((key_fingerprint ~ '^[0-9a-f]{64}$'::text)),
    CONSTRAINT user_sensitive_content_policy_nonce_check CHECK ((octet_length(nonce) = 24)),
    CONSTRAINT user_sensitive_content_policy_policy_revision_check CHECK ((policy_revision > 0)),
    CONSTRAINT user_sensitive_content_policy_user_id_check CHECK ((user_id > 0)),
    CONSTRAINT user_sensitive_content_policy_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 12. provider
CREATE TABLE public.provider (
    id BIGINT NOT NULL,
    current_version_id BIGINT NOT NULL,
    provider_key TEXT NOT NULL,
    name TEXT NOT NULL,
    revision BIGINT NOT NULL,
    deleted_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT provider_pkey PRIMARY KEY (id),
    CONSTRAINT provider_check CHECK ((updated_at >= created_at)),
    CONSTRAINT provider_created_at_check CHECK ((created_at >= 0)),
    CONSTRAINT provider_current_version_id_check CHECK ((current_version_id > 0)),
    CONSTRAINT provider_id_check CHECK ((id > 0)),
    CONSTRAINT provider_name_check CHECK (((length(name) >= 1) AND (length(name) <= 120))),
    CONSTRAINT provider_provider_key_check CHECK (((length(provider_key) >= 1) AND (length(provider_key) <= 120))),
    CONSTRAINT provider_revision_check CHECK ((revision >= 0))
);

-- 13. provider_version
CREATE TABLE public.provider_version (
    id BIGINT NOT NULL,
    provider_id BIGINT NOT NULL,
    is_enabled BOOLEAN NOT NULL,
    credential_selection_mode TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    channel_type TEXT NOT NULL,
    config_json TEXT NOT NULL,
    CONSTRAINT provider_version_pkey PRIMARY KEY (id),
    CONSTRAINT provider_version_provider_id_id_key UNIQUE (provider_id, id),
    CONSTRAINT provider_version_channel_type_check CHECK ((channel_type = ANY (ARRAY['OPENAI'::text, 'ANTHROPIC'::text, 'GEMINI'::text, 'VERTEX_AI'::text, 'OPENAI_COMPATIBLE'::text, 'RESPONSES_COMPATIBLE'::text, 'ANTHROPIC_COMPATIBLE'::text, 'GEMINI_COMPATIBLE'::text, 'DEEPSEEK'::text, 'CLINEPASS'::text, 'CLIPROXYAPI'::text, 'SILICONFLOW'::text, 'OPENROUTER'::text, 'OPENCODE_ZEN'::text, 'XAI'::text, 'NEW_API'::text, 'OPENCODE_GO'::text, 'COMMAND_CODE'::text]))),
    CONSTRAINT provider_version_config_json_check CHECK ((length(config_json) <= 8192)),
    CONSTRAINT provider_version_created_at_check CHECK ((created_at >= 0)),
    CONSTRAINT provider_version_credential_selection_mode_check CHECK ((credential_selection_mode = ANY (ARRAY['QUEUE'::text, 'RANDOM'::text]))),
    CONSTRAINT provider_version_id_check CHECK ((id > 0)),
    CONSTRAINT provider_version_provider_id_check CHECK ((provider_id > 0)),
    CONSTRAINT provider_version_provider_id_fkey FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 14. provider_credential
CREATE TABLE public.provider_credential (
    id BIGINT NOT NULL,
    provider_id BIGINT NOT NULL,
    description TEXT,
    key_mask TEXT NOT NULL,
    secret_ciphertext BYTEA,
    secret_nonce BYTEA,
    secret_key_fingerprint TEXT,
    secret_hmac TEXT,
    is_enabled BOOLEAN NOT NULL,
    deleted_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    credential_form TEXT NOT NULL,
    revision BIGINT NOT NULL,
    CONSTRAINT provider_credential_pkey PRIMARY KEY (id),
    CONSTRAINT provider_credential_provider_id_id_key UNIQUE (provider_id, id),
    CONSTRAINT provider_credential_check CHECK ((((deleted_at IS NULL) AND (secret_ciphertext IS NOT NULL) AND (secret_nonce IS NOT NULL) AND (secret_key_fingerprint IS NOT NULL) AND (secret_hmac IS NOT NULL)) OR ((deleted_at IS NOT NULL) AND (is_enabled = false) AND (secret_ciphertext IS NULL) AND (secret_nonce IS NULL) AND (secret_key_fingerprint IS NULL) AND (secret_hmac IS NULL)))),
    CONSTRAINT provider_credential_credential_form_check CHECK ((credential_form = ANY (ARRAY['API_KEY'::text, 'VERTEX_SERVICE_ACCOUNT'::text]))),
    CONSTRAINT provider_credential_id_check CHECK ((id > 0)),
    CONSTRAINT provider_credential_key_mask_check CHECK (((length(key_mask) >= 1) AND (length(key_mask) <= 128))),
    CONSTRAINT provider_credential_provider_id_check CHECK ((provider_id > 0)),
    CONSTRAINT provider_credential_revision_check CHECK ((revision >= 1)),
    CONSTRAINT provider_credential_provider_id_fkey FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 15. model
CREATE TABLE public.model (
    id BIGINT NOT NULL,
    provider_id BIGINT NOT NULL,
    current_version_id BIGINT NOT NULL,
    current_public_name TEXT NOT NULL,
    revision BIGINT NOT NULL,
    deleted_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT model_pkey PRIMARY KEY (id),
    CONSTRAINT model_provider_id_id_key UNIQUE (provider_id, id),
    CONSTRAINT model_current_version_id_check CHECK ((current_version_id > 0)),
    CONSTRAINT model_id_check CHECK ((id > 0)),
    CONSTRAINT model_provider_id_check CHECK ((provider_id > 0)),
    CONSTRAINT model_revision_check CHECK ((revision >= 0)),
    CONSTRAINT model_provider_id_fkey FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 16. model_version
CREATE TABLE public.model_version (
    id BIGINT NOT NULL,
    model_id BIGINT NOT NULL,
    provider_id BIGINT NOT NULL,
    public_name TEXT NOT NULL,
    upstream_model_name TEXT NOT NULL,
    is_enabled BOOLEAN NOT NULL,
    direct_access_enabled BOOLEAN NOT NULL,
    default_image_tool_model_id BIGINT,
    created_at BIGINT NOT NULL,
    CONSTRAINT model_version_pkey PRIMARY KEY (id),
    CONSTRAINT model_version_id_provider_id_key UNIQUE (id, provider_id),
    CONSTRAINT model_version_model_id_id_key UNIQUE (model_id, id),
    CONSTRAINT model_version_id_check CHECK ((id > 0)),
    CONSTRAINT model_version_model_id_check CHECK ((model_id > 0)),
    CONSTRAINT model_version_provider_id_check CHECK ((provider_id > 0)),
    CONSTRAINT model_version_public_name_check CHECK (((length(public_name) >= 1) AND (length(public_name) <= 255))),
    CONSTRAINT model_version_upstream_model_name_check CHECK (((length(upstream_model_name) >= 1) AND (length(upstream_model_name) <= 1024))),
    CONSTRAINT model_version_provider_id_default_image_tool_model_id_fkey FOREIGN KEY (provider_id, default_image_tool_model_id) REFERENCES model(provider_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT model_version_provider_id_model_id_fkey FOREIGN KEY (provider_id, model_id) REFERENCES model(provider_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 17. model_version_capability
CREATE TABLE public.model_version_capability (
    model_version_id BIGINT NOT NULL,
    capability TEXT NOT NULL,
    CONSTRAINT model_version_capability_pkey PRIMARY KEY (model_version_id, capability),
    CONSTRAINT model_version_capability_capability_check CHECK ((capability = ANY (ARRAY['CONVERSATION'::text, 'IMAGE_GENERATION'::text, 'IMAGE_EDIT'::text, 'EMBEDDING'::text, 'RERANK'::text, 'COUNT_TOKENS'::text, 'CONVERSATION_IMAGE_OUTPUT'::text, 'HOSTED_IMAGE_TOOL'::text]))),
    CONSTRAINT model_version_capability_model_version_id_fkey FOREIGN KEY (model_version_id) REFERENCES model_version(id) ON DELETE CASCADE ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED
);

-- 18. logical_model
CREATE TABLE public.logical_model (
    id BIGINT NOT NULL,
    current_version_id BIGINT NOT NULL,
    current_public_name TEXT NOT NULL,
    description TEXT,
    revision BIGINT NOT NULL,
    deleted_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT logical_model_pkey PRIMARY KEY (id),
    CONSTRAINT logical_model_current_version_id_check CHECK ((current_version_id > 0)),
    CONSTRAINT logical_model_id_check CHECK ((id > 0)),
    CONSTRAINT logical_model_revision_check CHECK ((revision >= 0))
);

-- 19. logical_model_version
CREATE TABLE public.logical_model_version (
    id BIGINT NOT NULL,
    logical_model_id BIGINT NOT NULL,
    public_name TEXT NOT NULL,
    target_model_id BIGINT NOT NULL,
    is_enabled BOOLEAN NOT NULL,
    capability_policy TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    CONSTRAINT logical_model_version_pkey PRIMARY KEY (id),
    CONSTRAINT logical_model_version_logical_model_id_id_key UNIQUE (logical_model_id, id),
    CONSTRAINT logical_model_version_capability_policy_check CHECK ((capability_policy = ANY (ARRAY['FOLLOW_TARGET'::text, 'ALLOW_ONLY'::text]))),
    CONSTRAINT logical_model_version_id_check CHECK ((id > 0)),
    CONSTRAINT logical_model_version_logical_model_id_check CHECK ((logical_model_id > 0)),
    CONSTRAINT logical_model_version_target_model_id_check CHECK ((target_model_id > 0)),
    CONSTRAINT logical_model_version_logical_model_id_fkey FOREIGN KEY (logical_model_id) REFERENCES logical_model(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT logical_model_version_target_model_id_fkey FOREIGN KEY (target_model_id) REFERENCES model(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 20. logical_model_version_capability
CREATE TABLE public.logical_model_version_capability (
    logical_model_version_id BIGINT NOT NULL,
    capability TEXT NOT NULL,
    CONSTRAINT logical_model_version_capability_pkey PRIMARY KEY (logical_model_version_id, capability),
    CONSTRAINT logical_model_version_capability_capability_check CHECK ((capability = ANY (ARRAY['CONVERSATION'::text, 'IMAGE_GENERATION'::text, 'IMAGE_EDIT'::text, 'EMBEDDING'::text, 'RERANK'::text, 'COUNT_TOKENS'::text, 'CONVERSATION_IMAGE_OUTPUT'::text, 'HOSTED_IMAGE_TOOL'::text]))),
    CONSTRAINT logical_model_version_capability_logical_model_version_id_fkey FOREIGN KEY (logical_model_version_id) REFERENCES logical_model_version(id) ON DELETE CASCADE ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED
);

-- 21. user_group_model_rule
CREATE TABLE public.user_group_model_rule (
    id BIGINT NOT NULL,
    group_id BIGINT NOT NULL,
    effect TEXT NOT NULL,
    target_kind TEXT NOT NULL,
    provider_id BIGINT,
    model_id BIGINT,
    logical_model_id BIGINT,
    CONSTRAINT user_group_model_rule_pkey PRIMARY KEY (id),
    CONSTRAINT user_group_model_rule_check CHECK ((((target_kind = 'PROVIDER'::text) AND (provider_id IS NOT NULL) AND (provider_id > 0) AND (model_id IS NULL) AND (logical_model_id IS NULL)) OR ((target_kind = 'MODEL'::text) AND (provider_id IS NULL) AND (model_id IS NOT NULL) AND (model_id > 0) AND (logical_model_id IS NULL)) OR ((target_kind = 'LOGICAL_MODEL'::text) AND (provider_id IS NULL) AND (model_id IS NULL) AND (logical_model_id IS NOT NULL) AND (logical_model_id > 0)))),
    CONSTRAINT user_group_model_rule_effect_check CHECK ((effect = ANY (ARRAY['ALLOW'::text, 'DENY'::text]))),
    CONSTRAINT user_group_model_rule_id_check CHECK ((id > 0)),
    CONSTRAINT user_group_model_rule_target_kind_check CHECK ((target_kind = ANY (ARRAY['PROVIDER'::text, 'MODEL'::text, 'LOGICAL_MODEL'::text]))),
    CONSTRAINT user_group_model_rule_group_id_fkey FOREIGN KEY (group_id) REFERENCES user_group(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT user_group_model_rule_logical_model_id_fkey FOREIGN KEY (logical_model_id) REFERENCES logical_model(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT user_group_model_rule_model_id_fkey FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT user_group_model_rule_provider_id_fkey FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 22. pricing_schedule
CREATE TABLE public.pricing_schedule (
    id BIGINT NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    revision BIGINT NOT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    archived_at BIGINT,
    CONSTRAINT pricing_schedule_pkey PRIMARY KEY (id),
    CONSTRAINT pricing_schedule_name_key UNIQUE (name),
    CONSTRAINT pricing_schedule_check CHECK ((updated_at >= created_at)),
    CONSTRAINT pricing_schedule_check1 CHECK (((archived_at IS NULL) OR ((archived_at >= created_at) AND (archived_at <= updated_at)))),
    CONSTRAINT pricing_schedule_id_check CHECK ((id > 0)),
    CONSTRAINT pricing_schedule_name_check CHECK (((length(name) >= 1) AND (length(name) <= 120))),
    CONSTRAINT pricing_schedule_revision_check CHECK ((revision >= 0))
);

-- 23. pricing_schedule_version
CREATE TABLE public.pricing_schedule_version (
    id BIGINT NOT NULL,
    schedule_id BIGINT NOT NULL,
    effective_from BIGINT NOT NULL,
    schedule_payload TEXT NOT NULL,
    cancelled_at BIGINT,
    cancellation_reason TEXT,
    created_at BIGINT NOT NULL,
    CONSTRAINT pricing_schedule_version_pkey PRIMARY KEY (id),
    CONSTRAINT pricing_schedule_version_check CHECK ((created_at <= effective_from)),
    CONSTRAINT pricing_schedule_version_check1 CHECK ((((cancelled_at IS NULL) AND (cancellation_reason IS NULL)) OR ((cancelled_at IS NOT NULL) AND (cancellation_reason IS NOT NULL) AND (cancelled_at >= created_at) AND (cancelled_at < effective_from) AND ((length(cancellation_reason) >= 1) AND (length(cancellation_reason) <= 500))))),
    CONSTRAINT pricing_schedule_version_created_at_check CHECK ((created_at >= 0)),
    CONSTRAINT pricing_schedule_version_effective_from_check CHECK ((effective_from >= 0)),
    CONSTRAINT pricing_schedule_version_id_check CHECK ((id > 0)),
    CONSTRAINT pricing_schedule_version_schedule_payload_check CHECK (((octet_length(schedule_payload) <= 1048576) AND json_text_valid(schedule_payload) AND (json_text_type(schedule_payload) = 'object'::text))),
    CONSTRAINT pricing_schedule_version_schedule_id_fkey FOREIGN KEY (schedule_id) REFERENCES pricing_schedule(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 24. rate_card
CREATE TABLE public.rate_card (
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
    CONSTRAINT rate_card_pkey PRIMARY KEY (id),
    CONSTRAINT rate_card_name_key_key UNIQUE (name_key),
    CONSTRAINT rate_card_billing_scene_check CHECK ((billing_scene = ANY (ARRAY['CONVERSATION'::text, 'IMAGE_GENERATION'::text, 'IMAGE_EDIT'::text, 'EMBEDDING'::text, 'RERANK'::text, 'COUNT_TOKENS'::text, 'HOSTED_IMAGE_TOOL'::text]))),
    CONSTRAINT rate_card_currency_code_check CHECK ((currency_code = ANY (ARRAY['USD'::text, 'CNY'::text]))),
    CONSTRAINT rate_card_id_check CHECK ((id > 0)),
    CONSTRAINT rate_card_revision_check CHECK ((revision >= 0))
);

-- 25. rate_card_version
CREATE TABLE public.rate_card_version (
    id BIGINT NOT NULL,
    rate_card_id BIGINT NOT NULL,
    effective_from BIGINT NOT NULL,
    pricing_payload TEXT NOT NULL,
    schedule_id BIGINT,
    cancelled_at BIGINT,
    cancellation_reason TEXT,
    created_at BIGINT NOT NULL,
    CONSTRAINT rate_card_version_pkey PRIMARY KEY (id),
    CONSTRAINT rate_card_version_check CHECK ((created_at <= effective_from)),
    CONSTRAINT rate_card_version_check1 CHECK ((((cancelled_at IS NULL) AND (cancellation_reason IS NULL)) OR ((cancelled_at IS NOT NULL) AND (cancellation_reason IS NOT NULL) AND (cancelled_at >= created_at) AND (cancelled_at < effective_from) AND ((length(cancellation_reason) >= 1) AND (length(cancellation_reason) <= 500))))),
    CONSTRAINT rate_card_version_check2 CHECK (COALESCE(
CASE
    WHEN json_text_valid(pricing_payload) THEN (((schedule_id IS NULL) AND (json_text_type(pricing_payload, '$.standard'::text) = 'object'::text) AND (json_text_type(pricing_payload, '$.scheduled'::text) = 'null'::text)) OR ((schedule_id IS NOT NULL) AND (json_text_type(pricing_payload, '$.standard'::text) = 'null'::text) AND (json_text_type(pricing_payload, '$.scheduled'::text) = 'object'::text)))
    ELSE false
END, false)),
    CONSTRAINT rate_card_version_created_at_check CHECK ((created_at >= 0)),
    CONSTRAINT rate_card_version_effective_from_check CHECK ((effective_from >= 0)),
    CONSTRAINT rate_card_version_id_check CHECK ((id > 0)),
    CONSTRAINT rate_card_version_pricing_payload_check CHECK (((octet_length(pricing_payload) <= 3145728) AND json_text_valid(pricing_payload) AND (json_text_type(pricing_payload) = 'object'::text))),
    CONSTRAINT rate_card_version_rate_card_id_fkey FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT rate_card_version_schedule_id_fkey FOREIGN KEY (schedule_id) REFERENCES pricing_schedule(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 26. model_billing_profile
CREATE TABLE public.model_billing_profile (
    id BIGINT NOT NULL,
    model_id BIGINT NOT NULL,
    billing_scene TEXT NOT NULL,
    current_version_id BIGINT NOT NULL,
    revision BIGINT NOT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT model_billing_profile_pkey PRIMARY KEY (id),
    CONSTRAINT model_billing_profile_model_id_billing_scene_key UNIQUE (model_id, billing_scene),
    CONSTRAINT model_billing_profile_model_id_id_key UNIQUE (model_id, id),
    CONSTRAINT model_billing_profile_billing_scene_check CHECK ((billing_scene = ANY (ARRAY['CONVERSATION'::text, 'IMAGE_GENERATION'::text, 'IMAGE_EDIT'::text, 'EMBEDDING'::text, 'RERANK'::text, 'COUNT_TOKENS'::text, 'HOSTED_IMAGE_TOOL'::text]))),
    CONSTRAINT model_billing_profile_id_check CHECK ((id > 0)),
    CONSTRAINT model_billing_profile_revision_check CHECK ((revision >= 0)),
    CONSTRAINT model_billing_profile_model_id_fkey FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 27. model_billing_profile_version
CREATE TABLE public.model_billing_profile_version (
    id BIGINT NOT NULL,
    profile_id BIGINT NOT NULL,
    model_id BIGINT NOT NULL,
    accounting_mode TEXT NOT NULL,
    rate_card_id BIGINT,
    created_at BIGINT NOT NULL,
    CONSTRAINT model_billing_profile_version_pkey PRIMARY KEY (id),
    CONSTRAINT model_billing_profile_version_profile_id_id_key UNIQUE (profile_id, id),
    CONSTRAINT model_billing_profile_version_accounting_mode_check CHECK ((accounting_mode = ANY (ARRAY['VALUATION_ONLY'::text, 'WALLET_ONLY'::text, 'COST_ONLY'::text, 'WALLET_AND_COST'::text]))),
    CONSTRAINT model_billing_profile_version_check CHECK (((accounting_mode <> ALL (ARRAY['WALLET_ONLY'::text, 'WALLET_AND_COST'::text])) OR (rate_card_id IS NOT NULL))),
    CONSTRAINT model_billing_profile_version_id_check CHECK ((id > 0)),
    CONSTRAINT model_billing_profile_version_model_id_profile_id_fkey FOREIGN KEY (model_id, profile_id) REFERENCES model_billing_profile(model_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT model_billing_profile_version_rate_card_id_fkey FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 28. pricing_adjustment
CREATE TABLE public.pricing_adjustment (
    id BIGINT NOT NULL,
    model_id BIGINT NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    factor_permille BIGINT NOT NULL,
    starts_at BIGINT NOT NULL,
    ends_at BIGINT NOT NULL,
    stopped_at BIGINT,
    created_at BIGINT NOT NULL,
    CONSTRAINT pricing_adjustment_pkey PRIMARY KEY (id),
    CONSTRAINT pricing_adjustment_check CHECK (((created_at <= starts_at) AND (starts_at < ends_at))),
    CONSTRAINT pricing_adjustment_check1 CHECK (((stopped_at IS NULL) OR ((starts_at <= stopped_at) AND (stopped_at < ends_at)))),
    CONSTRAINT pricing_adjustment_factor_permille_check CHECK (((factor_permille >= 0) AND (factor_permille <= 1000000))),
    CONSTRAINT pricing_adjustment_id_check CHECK ((id > 0)),
    CONSTRAINT pricing_adjustment_model_id_fkey FOREIGN KEY (model_id) REFERENCES model(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 29. fx_rate_fact
CREATE TABLE public.fx_rate_fact (
    id BIGINT NOT NULL,
    quote_currency TEXT NOT NULL,
    rate_numerator BIGINT NOT NULL,
    rate_denominator BIGINT NOT NULL,
    source TEXT NOT NULL,
    provider_date TEXT,
    manual_reason TEXT,
    effective_at BIGINT NOT NULL,
    CONSTRAINT fx_rate_fact_pkey PRIMARY KEY (id),
    CONSTRAINT fx_rate_fact_check CHECK (quote_currency = 'CNY'),
    CONSTRAINT fx_rate_fact_check1 CHECK ((((source = 'ECB'::text) AND (provider_date IS NOT NULL) AND (manual_reason IS NULL)) OR ((source = 'MANUAL'::text) AND (provider_date IS NULL)))),
    CONSTRAINT fx_rate_fact_effective_at_check CHECK ((effective_at >= 0)),
    CONSTRAINT fx_rate_fact_id_check CHECK ((id > 0)),
    CONSTRAINT fx_rate_fact_manual_reason_check CHECK (((manual_reason IS NULL) OR (((length(manual_reason) >= 1) AND (length(manual_reason) <= 500)) AND (manual_reason = TRIM(BOTH FROM manual_reason)) AND true))),
    CONSTRAINT fx_rate_fact_provider_date_check CHECK (((provider_date IS NULL) OR date_text_valid(provider_date))),
    CONSTRAINT fx_rate_fact_rate_denominator_check CHECK ((rate_denominator > 0)),
    CONSTRAINT fx_rate_fact_rate_numerator_check CHECK ((rate_numerator > 0))
);

-- 30. request_patch_variant
CREATE TABLE public.request_patch_variant (
    id BIGINT NOT NULL,
    provider_id BIGINT NOT NULL,
    request_contract TEXT NOT NULL,
    model_id BIGINT,
    current_version_id BIGINT NOT NULL,
    current_suffix TEXT,
    revision BIGINT NOT NULL,
    deleted_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT request_patch_variant_pkey PRIMARY KEY (id),
    CONSTRAINT request_patch_variant_created_at_check CHECK (created_at >= 0),
    CONSTRAINT request_patch_variant_deleted_at_check CHECK (deleted_at IS NULL OR deleted_at >= 0),
    CONSTRAINT request_patch_variant_id_check CHECK ((id > 0)),
    CONSTRAINT request_patch_variant_revision_check CHECK ((revision >= 0)),
    CONSTRAINT request_patch_variant_updated_at_check CHECK (updated_at >= 0 AND updated_at >= created_at),
    CONSTRAINT request_patch_variant_provider_id_fkey FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE NO ACTION ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_patch_variant_provider_id_model_id_fkey FOREIGN KEY (provider_id, model_id) REFERENCES model(provider_id, id) ON DELETE NO ACTION ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 31. request_patch_variant_version
CREATE TABLE public.request_patch_variant_version (
    id BIGINT NOT NULL,
    variant_id BIGINT NOT NULL,
    suffix TEXT,
    is_enabled BOOLEAN NOT NULL,
    expose_in_models BOOLEAN NOT NULL,
    rules_payload TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    CONSTRAINT request_patch_variant_version_pkey PRIMARY KEY (id),
    CONSTRAINT request_patch_variant_version_variant_id_id_key UNIQUE (variant_id, id),
    CONSTRAINT request_patch_variant_version_created_at_check CHECK (created_at >= 0),
    CONSTRAINT request_patch_variant_version_exposure_check CHECK (NOT expose_in_models OR (is_enabled AND suffix IS NOT NULL)),
    CONSTRAINT request_patch_variant_version_id_check CHECK ((id > 0)),
    CONSTRAINT request_patch_variant_version_rules_payload_check CHECK (octet_length(rules_payload) BETWEEN 2 AND 9592320 AND CASE WHEN json_text_valid(rules_payload) THEN COALESCE(json_text_type(rules_payload)='array',false) ELSE false END),
    CONSTRAINT request_patch_variant_version_variant_id_fkey FOREIGN KEY (variant_id) REFERENCES request_patch_variant(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 32. credit_account
CREATE TABLE public.credit_account (
    user_id BIGINT NOT NULL,
    currency_code TEXT NOT NULL,
    available_amount_picos BIGINT NOT NULL,
    consumed_amount_picos BIGINT NOT NULL,
    revision BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT credit_account_pkey PRIMARY KEY (user_id),
    CONSTRAINT credit_account_consumed_amount_picos_check CHECK ((consumed_amount_picos >= 0)),
    CONSTRAINT credit_account_currency_code_check CHECK ((currency_code = ANY (ARRAY['USD'::text, 'CNY'::text]))),
    CONSTRAINT credit_account_revision_check CHECK ((revision >= 0)),
    CONSTRAINT credit_account_updated_at_check CHECK ((updated_at >= 0)),
    CONSTRAINT credit_account_user_id_check CHECK ((user_id > 0)),
    CONSTRAINT credit_account_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 33. credit_adjustment_receipt
CREATE TABLE public.credit_adjustment_receipt (
    operation_id TEXT NOT NULL,
    user_id BIGINT NOT NULL,
    operation TEXT NOT NULL,
    requested_amount_picos BIGINT NOT NULL,
    resulting_available_amount_picos BIGINT NOT NULL,
    balance_revision BIGINT NOT NULL,
    reason TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    CONSTRAINT credit_adjustment_receipt_pkey PRIMARY KEY (operation_id),
    CONSTRAINT credit_adjustment_receipt_balance_revision_check CHECK ((balance_revision >= 0)),
    CONSTRAINT credit_adjustment_receipt_check CHECK ((((operation = ANY (ARRAY['ADD'::text, 'DEDUCT'::text])) AND (requested_amount_picos > 0)) OR ((operation = 'SET_TO'::text) AND (requested_amount_picos >= 0)))),
    CONSTRAINT credit_adjustment_receipt_created_at_check CHECK ((created_at >= 0)),
    CONSTRAINT credit_adjustment_receipt_operation_check CHECK ((operation = ANY (ARRAY['ADD'::text, 'DEDUCT'::text, 'SET_TO'::text]))),
    CONSTRAINT credit_adjustment_receipt_operation_id_check CHECK (((length(operation_id) = 36) AND (operation_id = lower(operation_id)) AND (substr(operation_id, 9, 1) = '-'::text) AND (substr(operation_id, 14, 1) = '-'::text) AND (substr(operation_id, 19, 1) = '-'::text) AND (substr(operation_id, 24, 1) = '-'::text) AND (length(replace(operation_id, '-'::text, ''::text)) = 32) AND (replace(operation_id, '-'::text, ''::text) !~ '[^0-9a-f]'::text))),
    CONSTRAINT credit_adjustment_receipt_reason_check CHECK ((((length(reason) >= 1) AND (length(reason) <= 500)) AND (reason = TRIM(BOTH FROM reason)) AND true)),
    CONSTRAINT credit_adjustment_receipt_requested_amount_picos_check CHECK ((requested_amount_picos >= 0)),
    CONSTRAINT credit_adjustment_receipt_user_id_check CHECK ((user_id > 0)),
    CONSTRAINT credit_adjustment_receipt_user_id_fkey FOREIGN KEY (user_id) REFERENCES credit_account(user_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 34. credit_replenishment_plan
CREATE TABLE public.credit_replenishment_plan (
    user_id BIGINT NOT NULL,
    current_version_id BIGINT NOT NULL,
    revision BIGINT NOT NULL,
    enabled BOOLEAN NOT NULL,
    last_processed_cycle_key TEXT,
    next_scheduled_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT credit_replenishment_plan_pkey PRIMARY KEY (user_id),
    CONSTRAINT credit_replenishment_plan_check CHECK ((enabled OR (next_scheduled_at IS NULL))),
    CONSTRAINT credit_replenishment_plan_check1 CHECK ((updated_at >= created_at)),
    CONSTRAINT credit_replenishment_plan_created_at_check CHECK ((created_at >= 0)),
    CONSTRAINT credit_replenishment_plan_current_version_id_check CHECK ((current_version_id > 0)),
    CONSTRAINT credit_replenishment_plan_last_processed_cycle_key_check CHECK (((last_processed_cycle_key IS NULL) OR ((last_processed_cycle_key ~ '^DAILY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$'::text) OR (last_processed_cycle_key ~ '^WEEKLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$'::text) OR (last_processed_cycle_key ~ '^MONTHLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$'::text)))),
    CONSTRAINT credit_replenishment_plan_next_scheduled_at_check CHECK ((next_scheduled_at >= 0)),
    CONSTRAINT credit_replenishment_plan_revision_check CHECK ((revision >= 0)),
    CONSTRAINT credit_replenishment_plan_updated_at_check CHECK ((updated_at >= 0)),
    CONSTRAINT credit_replenishment_plan_user_id_check CHECK ((user_id > 0)),
    CONSTRAINT credit_replenishment_plan_user_id_fkey FOREIGN KEY (user_id) REFERENCES credit_account(user_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 35. credit_replenishment_plan_version
CREATE TABLE public.credit_replenishment_plan_version (
    id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    mode TEXT NOT NULL,
    amount_picos BIGINT NOT NULL,
    cap_amount_picos BIGINT,
    interval_kind TEXT NOT NULL,
    timezone TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    CONSTRAINT credit_replenishment_plan_version_pkey PRIMARY KEY (id),
    CONSTRAINT credit_replenishment_plan_version_amount_picos_check CHECK ((amount_picos > 0)),
    CONSTRAINT credit_replenishment_plan_version_cap_amount_picos_check CHECK ((cap_amount_picos >= 0)),
    CONSTRAINT credit_replenishment_plan_version_check CHECK ((((mode = 'FIXED_GRANT'::text) AND ((cap_amount_picos IS NULL) OR (cap_amount_picos > 0))) OR ((mode = 'TOP_UP_TO'::text) AND (cap_amount_picos IS NULL)))),
    CONSTRAINT credit_replenishment_plan_version_created_at_check CHECK ((created_at >= 0)),
    CONSTRAINT credit_replenishment_plan_version_id_check CHECK ((id > 0)),
    CONSTRAINT credit_replenishment_plan_version_interval_kind_check CHECK ((interval_kind = ANY (ARRAY['DAILY'::text, 'WEEKLY'::text, 'MONTHLY'::text]))),
    CONSTRAINT credit_replenishment_plan_version_mode_check CHECK ((mode = ANY (ARRAY['FIXED_GRANT'::text, 'TOP_UP_TO'::text]))),
    CONSTRAINT credit_replenishment_plan_version_timezone_check CHECK (((length(timezone) >= 1) AND (length(timezone) <= 128))),
    CONSTRAINT credit_replenishment_plan_version_user_id_check CHECK ((user_id > 0)),
    CONSTRAINT credit_replenishment_plan_version_user_id_fkey FOREIGN KEY (user_id) REFERENCES credit_replenishment_plan(user_id) ON DELETE RESTRICT ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED
);

CREATE UNIQUE INDEX uq_credit_replenishment_plan_version_owner ON public.credit_replenishment_plan_version USING btree (user_id, id);

-- 36. credit_replenishment_cycle
CREATE TABLE public.credit_replenishment_cycle (
    id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    plan_version_id BIGINT NOT NULL,
    local_cycle_key TEXT NOT NULL,
    balance_before_picos BIGINT NOT NULL,
    execution_reason TEXT NOT NULL,
    executed_at BIGINT NOT NULL,
    CONSTRAINT credit_replenishment_cycle_pkey PRIMARY KEY (id),
    CONSTRAINT credit_replenishment_cycle_executed_at_check CHECK ((executed_at >= 0)),
    CONSTRAINT credit_replenishment_cycle_execution_reason_check CHECK ((execution_reason = ANY (ARRAY['SCHEDULED'::text, 'PLAN_ENABLED'::text, 'USER_ENABLED'::text]))),
    CONSTRAINT credit_replenishment_cycle_id_check CHECK ((id > 0)),
    CONSTRAINT credit_replenishment_cycle_local_cycle_key_check CHECK (((local_cycle_key IS NULL) OR ((local_cycle_key ~ '^DAILY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$'::text) OR (local_cycle_key ~ '^WEEKLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$'::text) OR (local_cycle_key ~ '^MONTHLY:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$'::text)))),
    CONSTRAINT credit_replenishment_cycle_plan_version_id_check CHECK ((plan_version_id > 0)),
    CONSTRAINT credit_replenishment_cycle_user_id_check CHECK ((user_id > 0)),
    CONSTRAINT credit_replenishment_cycle_user_id_fkey FOREIGN KEY (user_id) REFERENCES credit_replenishment_plan(user_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT credit_replenishment_cycle_user_plan_version_fkey FOREIGN KEY (user_id, plan_version_id) REFERENCES credit_replenishment_plan_version(user_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 37. request_record
CREATE TABLE public.request_record (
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
    request_source TEXT NOT NULL,
    upstream_request_sent_after_ms BIGINT,
    CONSTRAINT request_record_pkey PRIMARY KEY (record_id),
    CONSTRAINT request_record_actual_response_mode_check CHECK ((actual_response_mode = ANY (ARRAY['NOT_FORMED'::text, 'NON_STREAMING'::text, 'STREAMING'::text]))),
    CONSTRAINT request_record_api_id_check CHECK (((api_id IS NULL) OR ((length(api_id) >= 1) AND (length(api_id) <= 64)))),
    CONSTRAINT request_record_api_key_credential_id_check CHECK ((api_key_credential_id > 0)),
    CONSTRAINT request_record_api_key_id_check CHECK ((api_key_id > 0)),
    CONSTRAINT request_record_check CHECK (((logical_model_id IS NULL) = (logical_model_version_id IS NULL))),
    CONSTRAINT request_record_check1 CHECK (((model_id IS NULL) = (model_version_id IS NULL))),
    CONSTRAINT request_record_check2 CHECK (((provider_id IS NULL) = (provider_version_id IS NULL))),
    CONSTRAINT request_record_check3 CHECK ((((model_id IS NULL) AND (provider_credential_id IS NULL) AND (api_id IS NULL)) OR (provider_id IS NOT NULL))),
    CONSTRAINT request_record_downstream_protocol_check CHECK ((downstream_protocol = ANY (ARRAY['OPENAI'::text, 'RESPONSES'::text, 'ANTHROPIC'::text, 'GEMINI'::text]))),
    CONSTRAINT request_record_logical_model_id_check CHECK ((logical_model_id > 0)),
    CONSTRAINT request_record_logical_model_version_id_check CHECK ((logical_model_version_id > 0)),
    CONSTRAINT request_record_model_id_check CHECK ((model_id > 0)),
    CONSTRAINT request_record_model_version_id_check CHECK ((model_version_id > 0)),
    CONSTRAINT request_record_operation_check CHECK ((operation = ANY (ARRAY['CONVERSATION'::text, 'IMAGE_GENERATION'::text, 'IMAGE_EDIT'::text, 'EMBEDDING'::text, 'RERANK'::text, 'COUNT_TOKENS'::text]))),
    CONSTRAINT request_record_persisted_at_check CHECK ((persisted_at >= 0)),
    CONSTRAINT request_record_provider_credential_id_check CHECK ((provider_credential_id > 0)),
    CONSTRAINT request_record_provider_id_check CHECK ((provider_id > 0)),
    CONSTRAINT request_record_provider_version_id_check CHECK ((provider_version_id > 0)),
    CONSTRAINT request_record_received_at_check CHECK ((received_at >= 0)),
    CONSTRAINT request_record_record_id_check CHECK ((record_id > 0)),
    CONSTRAINT request_record_request_id_check CHECK (((length(request_id) = 36) AND (request_id = lower(request_id)) AND (substr(request_id, 9, 1) = '-'::text) AND (substr(request_id, 14, 1) = '-'::text) AND (substr(request_id, 19, 1) = '-'::text) AND (substr(request_id, 24, 1) = '-'::text) AND (length(replace(request_id, '-'::text, ''::text)) = 32) AND (replace(request_id, '-'::text, ''::text) !~ '[^0-9a-f]'::text))),
    CONSTRAINT request_record_request_source_check CHECK ((request_source = ANY (ARRAY['STANDARD'::text, 'ADMIN_DIAGNOSTIC'::text]))),
    CONSTRAINT request_record_status_check CHECK ((status = ANY (ARRAY['SUCCESS'::text, 'ERROR'::text, 'CANCELLED'::text]))),
    CONSTRAINT request_record_total_duration_ms_check CHECK ((total_duration_ms >= 0)),
    CONSTRAINT request_record_upstream_http_status_check CHECK ((upstream_http_status >= 0)),
    CONSTRAINT request_record_upstream_http_status_check1 CHECK (((upstream_http_status IS NULL) OR ((upstream_http_status >= 100) AND (upstream_http_status <= 599)))),
    CONSTRAINT request_record_upstream_outcome_check CHECK ((upstream_outcome = ANY (ARRAY['NOT_DISPATCHED'::text, 'SUCCEEDED'::text, 'FAILED'::text, 'INDETERMINATE'::text]))),
    CONSTRAINT request_record_upstream_request_sent_after_ms_check CHECK ((upstream_request_sent_after_ms >= 0)),
    CONSTRAINT request_record_user_id_check CHECK ((user_id > 0)),
    CONSTRAINT request_record_visibility_check CHECK ((visibility = ANY (ARRAY['not_visible'::text, 'headers_committed'::text, 'body_started'::text, 'unknown'::text]))),
    CONSTRAINT request_record_api_key_credential_fkey FOREIGN KEY (api_key_id, api_key_credential_id) REFERENCES api_key_credential(api_key_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_api_key_user_fkey FOREIGN KEY (api_key_id, user_id) REFERENCES api_key(id, user_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_logical_model_version_fkey FOREIGN KEY (logical_model_id, logical_model_version_id) REFERENCES logical_model_version(logical_model_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_model_provider_fkey FOREIGN KEY (model_version_id, provider_id) REFERENCES model_version(id, provider_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_model_version_fkey FOREIGN KEY (model_id, model_version_id) REFERENCES model_version(model_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_provider_credential_fkey FOREIGN KEY (provider_id, provider_credential_id) REFERENCES provider_credential(provider_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_provider_version_fkey FOREIGN KEY (provider_id, provider_version_id) REFERENCES provider_version(provider_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 38. request_record_data
CREATE TABLE public.request_record_data (
    request_record_id BIGINT NOT NULL,
    first_response_body_after_ms BIGINT,
    first_token_after_ms BIGINT,
    primary_usage_flags INTEGER NOT NULL DEFAULT 0,
    primary_token_lower_bound BIGINT NOT NULL DEFAULT 0,
    primary_input_tokens BIGINT NOT NULL DEFAULT 0,
    primary_output_tokens BIGINT NOT NULL DEFAULT 0,
    primary_uncached_input_tokens BIGINT NOT NULL DEFAULT 0,
    primary_cache_read_input_tokens BIGINT NOT NULL DEFAULT 0,
    primary_cache_write_input_tokens BIGINT NOT NULL DEFAULT 0,
    primary_input_images BIGINT NOT NULL DEFAULT 0,
    primary_output_images BIGINT NOT NULL DEFAULT 0,
    primary_pricing_currency_code TEXT,
    wallet_currency_code TEXT,
    primary_amount_picos BIGINT NOT NULL DEFAULT 0,
    primary_wallet_amount_picos BIGINT NOT NULL DEFAULT 0,
    primary_usd_amount_picos BIGINT NOT NULL DEFAULT 0,
    primary_pricing_status TEXT NOT NULL,
    primary_cost_status TEXT NOT NULL,
    primary_wallet_settlement_status TEXT NOT NULL,
    accounting_flags INTEGER NOT NULL DEFAULT 0,
    pricing_flags INTEGER NOT NULL DEFAULT 0,
    rate_card_version_id BIGINT,
    pricing_adjustment_id BIGINT,
    request_transform_status TEXT NOT NULL,
    response_transform_status TEXT NOT NULL,
    detail_json TEXT NOT NULL,
    billing_json TEXT NOT NULL,
    diagnostic_json TEXT,
    CONSTRAINT request_record_data_pkey PRIMARY KEY (request_record_id),
    CONSTRAINT request_record_data_accounting_flags_check CHECK ((accounting_flags >= 0)),
    CONSTRAINT request_record_data_accounting_flags_check1 CHECK (((accounting_flags >= 0) AND (accounting_flags <= 7))),
    CONSTRAINT request_record_data_accounting_flags_check2 CHECK ((((accounting_flags & 4) = 0) OR ((accounting_flags & 2) <> 0))),
    CONSTRAINT request_record_data_billing_json_check CHECK ((((octet_length(billing_json) >= 2) AND (octet_length(billing_json) <= 33554432)) AND
CASE
    WHEN json_text_valid(billing_json) THEN (json_text_type(billing_json) = 'object'::text)
    ELSE false
END)),
    CONSTRAINT request_record_data_check CHECK ((((accounting_flags & 4) <> 0) = (primary_wallet_amount_picos > 0))),
    CONSTRAINT request_record_data_check1 CHECK ((((primary_amount_picos = 0) AND (primary_usd_amount_picos = 0)) OR (primary_pricing_currency_code IS NOT NULL))),
    CONSTRAINT request_record_data_check10 CHECK ((((primary_usage_flags & 512) <> 0) OR (primary_output_images = 0))),
    CONSTRAINT request_record_data_check11 CHECK (((primary_wallet_amount_picos = 0) OR (wallet_currency_code IS NOT NULL))),
    CONSTRAINT request_record_data_check2 CHECK ((((primary_usage_flags & 32768) = 0) OR (((primary_usage_flags & 16392) = 16392) AND ((primary_usage_flags & 64) <> 0) AND (primary_cache_read_input_tokens <= primary_input_tokens)))),
    CONSTRAINT request_record_data_check3 CHECK ((((primary_usage_flags & 4) <> 0) OR (primary_token_lower_bound = 0))),
    CONSTRAINT request_record_data_check4 CHECK ((((primary_usage_flags & 8) <> 0) OR (primary_input_tokens = 0))),
    CONSTRAINT request_record_data_check5 CHECK ((((primary_usage_flags & 16) <> 0) OR (primary_output_tokens = 0))),
    CONSTRAINT request_record_data_check6 CHECK ((((primary_usage_flags & 32) <> 0) OR (primary_uncached_input_tokens = 0))),
    CONSTRAINT request_record_data_check7 CHECK ((((primary_usage_flags & 64) <> 0) OR (primary_cache_read_input_tokens = 0))),
    CONSTRAINT request_record_data_check8 CHECK ((((primary_usage_flags & 128) <> 0) OR (primary_cache_write_input_tokens = 0))),
    CONSTRAINT request_record_data_check9 CHECK ((((primary_usage_flags & 256) <> 0) OR (primary_input_images = 0))),
    CONSTRAINT request_record_data_detail_json_check CHECK ((((octet_length(detail_json) >= 2) AND (octet_length(detail_json) <= 33554432)) AND
CASE
    WHEN json_text_valid(detail_json) THEN (json_text_type(detail_json) = 'object'::text)
    ELSE false
END)),
    CONSTRAINT request_record_data_diagnostic_json_check CHECK (((diagnostic_json IS NULL) OR (((octet_length(diagnostic_json) >= 2) AND (octet_length(diagnostic_json) <= 33554432)) AND
CASE
    WHEN json_text_valid(diagnostic_json) THEN (json_text_type(diagnostic_json) = 'object'::text)
    ELSE false
END))),
    CONSTRAINT request_record_data_first_response_body_after_ms_check CHECK (((first_response_body_after_ms IS NULL) OR (first_response_body_after_ms >= 0))),
    CONSTRAINT request_record_data_first_token_after_ms_check CHECK (((first_token_after_ms IS NULL) OR (first_token_after_ms >= 0))),
    CONSTRAINT request_record_data_pricing_flags_check CHECK ((pricing_flags >= 0)),
    CONSTRAINT request_record_data_pricing_flags_check1 CHECK (((pricing_flags >= 0) AND (pricing_flags <= 7))),
    CONSTRAINT request_record_data_primary_amount_picos_check CHECK ((primary_amount_picos >= 0)),
    CONSTRAINT request_record_data_primary_cache_read_input_tokens_check CHECK ((primary_cache_read_input_tokens >= 0)),
    CONSTRAINT request_record_data_primary_cache_write_input_tokens_check CHECK ((primary_cache_write_input_tokens >= 0)),
    CONSTRAINT request_record_data_primary_cost_status_check CHECK ((primary_cost_status = ANY (ARRAY['RATED'::text, 'PARTIALLY_RATED'::text, 'UNRATED'::text, 'RATING_FAILED'::text, 'NOT_BILLABLE'::text]))),
    CONSTRAINT request_record_data_primary_input_images_check CHECK ((primary_input_images >= 0)),
    CONSTRAINT request_record_data_primary_input_tokens_check CHECK ((primary_input_tokens >= 0)),
    CONSTRAINT request_record_data_primary_output_images_check CHECK ((primary_output_images >= 0)),
    CONSTRAINT request_record_data_primary_output_tokens_check CHECK ((primary_output_tokens >= 0)),
    CONSTRAINT request_record_data_primary_pricing_currency_code_check CHECK (((primary_pricing_currency_code IS NULL) OR (primary_pricing_currency_code = ANY (ARRAY['USD'::text, 'CNY'::text])))),
    CONSTRAINT request_record_data_primary_pricing_status_check CHECK ((primary_pricing_status = ANY (ARRAY['RATED'::text, 'PARTIALLY_RATED'::text, 'UNRATED'::text, 'RATING_FAILED'::text, 'NOT_BILLABLE'::text]))),
    CONSTRAINT request_record_data_primary_token_lower_bound_check CHECK ((primary_token_lower_bound >= 0)),
    CONSTRAINT request_record_data_primary_uncached_input_tokens_check CHECK ((primary_uncached_input_tokens >= 0)),
    CONSTRAINT request_record_data_primary_usage_flags_check CHECK ((primary_usage_flags >= 0)),
    CONSTRAINT request_record_data_primary_usage_flags_check1 CHECK (((primary_usage_flags & (~ 524287)) = 0)),
    CONSTRAINT request_record_data_primary_usage_flags_check2 CHECK ((((primary_usage_flags & 3) <> 0) OR ((primary_usage_flags & 131068) = 0))),
    CONSTRAINT request_record_data_primary_usage_flags_check3 CHECK ((((primary_usage_flags & 65536) = 0) OR (((primary_usage_flags & 3) = ANY (ARRAY[2, 3])) AND ((primary_usage_flags & 16) <> 0)))),
    CONSTRAINT request_record_data_primary_usd_amount_picos_check CHECK ((primary_usd_amount_picos >= 0)),
    CONSTRAINT request_record_data_primary_wallet_amount_picos_check CHECK ((primary_wallet_amount_picos >= 0)),
    CONSTRAINT request_record_data_primary_wallet_settlement_status_check CHECK ((primary_wallet_settlement_status = ANY (ARRAY['NOT_REQUIRED'::text, 'SETTLED'::text, 'PARTIALLY_SETTLED'::text, 'UNSETTLED'::text]))),
    CONSTRAINT request_record_data_request_record_id_check CHECK ((request_record_id > 0)),
    CONSTRAINT request_record_data_request_transform_status_check CHECK ((request_transform_status = ANY (ARRAY['NOT_EXECUTED'::text, 'PASSTHROUGH'::text, 'CONVERTED'::text, 'LOSSY'::text, 'REJECTED'::text, 'ERROR'::text, 'UNKNOWN'::text]))),
    CONSTRAINT request_record_data_response_transform_status_check CHECK ((response_transform_status = ANY (ARRAY['NOT_EXECUTED'::text, 'PASSTHROUGH'::text, 'CONVERTED'::text, 'LOSSY'::text, 'REJECTED'::text, 'ERROR'::text, 'UNKNOWN'::text]))),
    CONSTRAINT request_record_data_wallet_currency_code_check CHECK (((wallet_currency_code IS NULL) OR (wallet_currency_code = ANY (ARRAY['USD'::text, 'CNY'::text])))),
    CONSTRAINT request_record_data_pricing_adjustment_id_fkey FOREIGN KEY (pricing_adjustment_id) REFERENCES pricing_adjustment(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_data_rate_card_version_id_fkey FOREIGN KEY (rate_card_version_id) REFERENCES rate_card_version(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_data_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 39. request_record_tool
CREATE TABLE public.request_record_tool (
    request_record_id BIGINT NOT NULL,
    tool_ordinal INTEGER NOT NULL,
    tool_kind TEXT NOT NULL,
    model_version_id BIGINT,
    upstream_reported_model TEXT,
    call_count BIGINT NOT NULL DEFAULT 0,
    usage_flags INTEGER NOT NULL DEFAULT 0,
    token_lower_bound BIGINT NOT NULL DEFAULT 0,
    input_tokens BIGINT NOT NULL DEFAULT 0,
    output_tokens BIGINT NOT NULL DEFAULT 0,
    uncached_input_tokens BIGINT NOT NULL DEFAULT 0,
    cache_read_input_tokens BIGINT NOT NULL DEFAULT 0,
    cache_write_input_tokens BIGINT NOT NULL DEFAULT 0,
    input_images BIGINT NOT NULL DEFAULT 0,
    output_images BIGINT NOT NULL DEFAULT 0,
    pricing_currency_code TEXT,
    amount_picos BIGINT NOT NULL DEFAULT 0,
    wallet_amount_picos BIGINT NOT NULL DEFAULT 0,
    usd_amount_picos BIGINT NOT NULL DEFAULT 0,
    pricing_status TEXT NOT NULL,
    cost_status TEXT NOT NULL,
    wallet_settlement_status TEXT NOT NULL,
    accounting_flags INTEGER NOT NULL DEFAULT 0,
    pricing_flags INTEGER NOT NULL DEFAULT 0,
    rate_card_version_id BIGINT,
    pricing_adjustment_id BIGINT,
    detail_json TEXT NOT NULL,
    billing_json TEXT NOT NULL,
    CONSTRAINT request_record_tool_pkey PRIMARY KEY (request_record_id, tool_ordinal),
    CONSTRAINT request_record_tool_accounting_flags_check CHECK ((accounting_flags >= 0)),
    CONSTRAINT request_record_tool_accounting_flags_check1 CHECK (((accounting_flags >= 0) AND (accounting_flags <= 7))),
    CONSTRAINT request_record_tool_accounting_flags_check2 CHECK ((((accounting_flags & 4) = 0) OR ((accounting_flags & 2) <> 0))),
    CONSTRAINT request_record_tool_amount_picos_check CHECK ((amount_picos >= 0)),
    CONSTRAINT request_record_tool_billing_json_check CHECK ((((octet_length(billing_json) >= 2) AND (octet_length(billing_json) <= 33554432)) AND
CASE
    WHEN json_text_valid(billing_json) THEN (json_text_type(billing_json) = 'object'::text)
    ELSE false
END)),
    CONSTRAINT request_record_tool_cache_read_input_tokens_check CHECK ((cache_read_input_tokens >= 0)),
    CONSTRAINT request_record_tool_cache_write_input_tokens_check CHECK ((cache_write_input_tokens >= 0)),
    CONSTRAINT request_record_tool_call_count_check CHECK ((call_count >= 0)),
    CONSTRAINT request_record_tool_check CHECK ((((accounting_flags & 4) <> 0) = (wallet_amount_picos > 0))),
    CONSTRAINT request_record_tool_check1 CHECK ((((amount_picos = 0) AND (usd_amount_picos = 0)) OR (pricing_currency_code IS NOT NULL))),
    CONSTRAINT request_record_tool_check10 CHECK ((((usage_flags & 512) <> 0) OR (output_images = 0))),
    CONSTRAINT request_record_tool_check11 CHECK (((tool_kind = 'SEARCH'::text) OR (model_version_id IS NOT NULL))),
    CONSTRAINT request_record_tool_check12 CHECK ((((usage_flags & 524288) <> 0) OR (call_count = 0))),
    CONSTRAINT request_record_tool_check2 CHECK ((((usage_flags & 32768) = 0) OR (((usage_flags & 16392) = 16392) AND ((usage_flags & 64) <> 0) AND (cache_read_input_tokens <= input_tokens)))),
    CONSTRAINT request_record_tool_check3 CHECK ((((usage_flags & 4) <> 0) OR (token_lower_bound = 0))),
    CONSTRAINT request_record_tool_check4 CHECK ((((usage_flags & 8) <> 0) OR (input_tokens = 0))),
    CONSTRAINT request_record_tool_check5 CHECK ((((usage_flags & 16) <> 0) OR (output_tokens = 0))),
    CONSTRAINT request_record_tool_check6 CHECK ((((usage_flags & 32) <> 0) OR (uncached_input_tokens = 0))),
    CONSTRAINT request_record_tool_check7 CHECK ((((usage_flags & 64) <> 0) OR (cache_read_input_tokens = 0))),
    CONSTRAINT request_record_tool_check8 CHECK ((((usage_flags & 128) <> 0) OR (cache_write_input_tokens = 0))),
    CONSTRAINT request_record_tool_check9 CHECK ((((usage_flags & 256) <> 0) OR (input_images = 0))),
    CONSTRAINT request_record_tool_cost_status_check CHECK ((cost_status = ANY (ARRAY['RATED'::text, 'PARTIALLY_RATED'::text, 'UNRATED'::text, 'RATING_FAILED'::text, 'NOT_BILLABLE'::text]))),
    CONSTRAINT request_record_tool_detail_json_check CHECK ((((octet_length(detail_json) >= 2) AND (octet_length(detail_json) <= 33554432)) AND
CASE
    WHEN json_text_valid(detail_json) THEN (json_text_type(detail_json) = 'object'::text)
    ELSE false
END)),
    CONSTRAINT request_record_tool_input_images_check CHECK ((input_images >= 0)),
    CONSTRAINT request_record_tool_input_tokens_check CHECK ((input_tokens >= 0)),
    CONSTRAINT request_record_tool_model_version_id_check CHECK (((model_version_id IS NULL) OR (model_version_id > 0))),
    CONSTRAINT request_record_tool_output_images_check CHECK ((output_images >= 0)),
    CONSTRAINT request_record_tool_output_tokens_check CHECK ((output_tokens >= 0)),
    CONSTRAINT request_record_tool_pricing_currency_code_check CHECK (((pricing_currency_code IS NULL) OR (pricing_currency_code = ANY (ARRAY['USD'::text, 'CNY'::text])))),
    CONSTRAINT request_record_tool_pricing_flags_check CHECK ((pricing_flags >= 0)),
    CONSTRAINT request_record_tool_pricing_flags_check1 CHECK (((pricing_flags >= 0) AND (pricing_flags <= 7))),
    CONSTRAINT request_record_tool_pricing_status_check CHECK ((pricing_status = ANY (ARRAY['RATED'::text, 'PARTIALLY_RATED'::text, 'UNRATED'::text, 'RATING_FAILED'::text, 'NOT_BILLABLE'::text]))),
    CONSTRAINT request_record_tool_request_record_id_check CHECK ((request_record_id > 0)),
    CONSTRAINT request_record_tool_token_lower_bound_check CHECK ((token_lower_bound >= 0)),
    CONSTRAINT request_record_tool_tool_kind_check CHECK ((tool_kind = ANY (ARRAY['IMAGE_MODEL'::text, 'ADVISOR_MODEL'::text, 'SEARCH'::text]))),
    CONSTRAINT request_record_tool_tool_ordinal_check CHECK (((tool_ordinal >= 0) AND (tool_ordinal <= 2147483647))),
    CONSTRAINT request_record_tool_uncached_input_tokens_check CHECK ((uncached_input_tokens >= 0)),
    CONSTRAINT request_record_tool_usage_flags_check CHECK ((usage_flags >= 0)),
    CONSTRAINT request_record_tool_usage_flags_check1 CHECK (((usage_flags & (~ 655359)) = 0)),
    CONSTRAINT request_record_tool_usage_flags_check2 CHECK ((((usage_flags & 3) <> 0) OR ((usage_flags & 131068) = 0))),
    CONSTRAINT request_record_tool_usage_flags_check3 CHECK ((((usage_flags & 65536) = 0) OR (((usage_flags & 3) = ANY (ARRAY[2, 3])) AND ((usage_flags & 16) <> 0)))),
    CONSTRAINT request_record_tool_usd_amount_picos_check CHECK ((usd_amount_picos >= 0)),
    CONSTRAINT request_record_tool_wallet_amount_picos_check CHECK ((wallet_amount_picos >= 0)),
    CONSTRAINT request_record_tool_wallet_settlement_status_check CHECK ((wallet_settlement_status = ANY (ARRAY['NOT_REQUIRED'::text, 'SETTLED'::text, 'PARTIALLY_SETTLED'::text, 'UNSETTLED'::text]))),
    CONSTRAINT request_record_tool_model_version_id_fkey FOREIGN KEY (model_version_id) REFERENCES model_version(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_tool_pricing_adjustment_id_fkey FOREIGN KEY (pricing_adjustment_id) REFERENCES pricing_adjustment(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_tool_rate_card_version_id_fkey FOREIGN KEY (rate_card_version_id) REFERENCES rate_card_version(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT request_record_tool_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 40. request_artifact
CREATE TABLE public.request_artifact (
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
    CONSTRAINT request_artifact_pkey PRIMARY KEY (request_record_id, artifact_kind),
    CONSTRAINT request_artifact_artifact_kind_check CHECK ((artifact_kind = ANY (ARRAY['DOWNSTREAM_REQUEST'::text, 'UPSTREAM_REQUEST'::text, 'UPSTREAM_RESPONSE'::text, 'DOWNSTREAM_RESPONSE'::text]))),
    CONSTRAINT request_artifact_captured_at_check CHECK ((captured_at >= 0)),
    CONSTRAINT request_artifact_check CHECK ((object_state_updated_at >= captured_at)),
    CONSTRAINT request_artifact_check1 CHECK ((((failure_code IS NOT NULL) AND (partial_reason IS NULL) AND (object_state = 'NOT_CREATED'::text) AND (storage_backend IS NULL) AND (stored_size_bytes IS NULL) AND (content_sha256 IS NULL) AND (object_sha256 IS NULL)) OR ((failure_code IS NULL) AND (object_state = ANY (ARRAY['PRESENT'::text, 'MISSING'::text, 'CORRUPT'::text])) AND (storage_backend IS NOT NULL) AND (original_size_bytes IS NOT NULL) AND (stored_size_bytes IS NOT NULL) AND (content_sha256 IS NOT NULL) AND (object_sha256 IS NOT NULL)))),
    CONSTRAINT request_artifact_content_encoding_check CHECK ((content_encoding = ANY (ARRAY['IDENTITY'::text, 'GZIP'::text, 'OTHER'::text]))),
    CONSTRAINT request_artifact_content_sha256_check CHECK (((content_sha256 IS NULL) OR ((length(content_sha256) = 64) AND (content_sha256 !~ '[^0-9a-f]'::text)))),
    CONSTRAINT request_artifact_content_type_check CHECK ((content_type = ANY (ARRAY['JSON'::text, 'TEXT'::text, 'BINARY'::text, 'UNKNOWN'::text]))),
    CONSTRAINT request_artifact_failure_code_check CHECK ((failure_code = ANY (ARRAY['BODY_READ_FAILED'::text, 'BODY_DECODE_FAILED'::text, 'BODY_LIMIT_EXCEEDED'::text, 'BODY_BUILD_FAILED'::text, 'ITEM_CAPACITY_EXHAUSTED'::text, 'BYTE_CAPACITY_EXHAUSTED'::text, 'DISK_RESERVE_EXHAUSTED'::text, 'WRITER_UNAVAILABLE'::text, 'COMPRESSION_FAILED'::text, 'OBJECT_WRITE_FAILED'::text, 'OBJECT_FINALIZE_FAILED'::text, 'OBJECT_CONFLICT'::text, 'COMPLETION_TIMEOUT'::text, 'SHUTDOWN_INTERRUPTED'::text]))),
    CONSTRAINT request_artifact_object_sha256_check CHECK (((object_sha256 IS NULL) OR ((length(object_sha256) = 64) AND (object_sha256 !~ '[^0-9a-f]'::text)))),
    CONSTRAINT request_artifact_object_state_check CHECK ((object_state = ANY (ARRAY['PRESENT'::text, 'NOT_CREATED'::text, 'MISSING'::text, 'CORRUPT'::text]))),
    CONSTRAINT request_artifact_object_state_updated_at_check CHECK ((object_state_updated_at >= 0)),
    CONSTRAINT request_artifact_original_size_bytes_check CHECK ((original_size_bytes >= 0)),
    CONSTRAINT request_artifact_partial_reason_check CHECK ((partial_reason = ANY (ARRAY['EXECUTION_INTERRUPTED'::text, 'CLIENT_CANCELLED'::text, 'TIMEOUT'::text, 'BODY_LIMIT_EXCEEDED'::text, 'CAPTURE_CAPACITY_EXHAUSTED'::text, 'CAPTURE_STORAGE_INTERRUPTED'::text, 'SHUTDOWN_INTERRUPTED'::text]))),
    CONSTRAINT request_artifact_request_record_id_check CHECK ((request_record_id > 0)),
    CONSTRAINT request_artifact_storage_backend_check CHECK ((storage_backend = ANY (ARRAY['LOCAL'::text, 'S3'::text]))),
    CONSTRAINT request_artifact_stored_size_bytes_check CHECK ((stored_size_bytes >= 0)),
    CONSTRAINT request_artifact_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 41. request_sensitive_content_summary
CREATE TABLE public.request_sensitive_content_summary (
    request_record_id BIGINT NOT NULL,
    summary_payload TEXT NOT NULL,
    CONSTRAINT request_sensitive_content_summary_pkey PRIMARY KEY (request_record_id),
    CONSTRAINT request_sensitive_content_summary_summary_payload_check CHECK (octet_length(summary_payload) BETWEEN 1 AND 65536 AND CASE WHEN json_text_valid(summary_payload) THEN COALESCE(json_text_type(summary_payload)='object',false) ELSE false END),
    CONSTRAINT request_sensitive_content_summary_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 42. credit_transaction
CREATE TABLE public.credit_transaction (
    id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    kind TEXT NOT NULL,
    amount_picos BIGINT NOT NULL,
    adjustment_operation_id TEXT,
    request_record_id BIGINT,
    replenishment_cycle_id BIGINT,
    created_at BIGINT NOT NULL,
    CONSTRAINT credit_transaction_pkey PRIMARY KEY (id),
    CONSTRAINT credit_transaction_check CHECK ((((kind = 'OPENING_GRANT'::text) AND (amount_picos > 0) AND (adjustment_operation_id IS NULL) AND (request_record_id IS NULL) AND (replenishment_cycle_id IS NULL)) OR ((kind = 'PERIODIC_GRANT'::text) AND (amount_picos > 0) AND (adjustment_operation_id IS NULL) AND (request_record_id IS NULL) AND (replenishment_cycle_id IS NOT NULL)) OR ((kind = 'MANUAL_ADD'::text) AND (amount_picos > 0) AND (adjustment_operation_id IS NOT NULL) AND (request_record_id IS NULL) AND (replenishment_cycle_id IS NULL)) OR ((kind = 'MANUAL_DEDUCT'::text) AND (amount_picos < 0) AND (adjustment_operation_id IS NOT NULL) AND (request_record_id IS NULL) AND (replenishment_cycle_id IS NULL)) OR ((kind = 'MANUAL_SET'::text) AND (amount_picos <> 0) AND (adjustment_operation_id IS NOT NULL) AND (request_record_id IS NULL) AND (replenishment_cycle_id IS NULL)) OR ((kind = 'COST_DEBIT'::text) AND (amount_picos < 0) AND (adjustment_operation_id IS NULL) AND (request_record_id IS NOT NULL) AND (replenishment_cycle_id IS NULL)))),
    CONSTRAINT credit_transaction_created_at_check CHECK ((created_at >= 0)),
    CONSTRAINT credit_transaction_id_check CHECK ((id > 0)),
    CONSTRAINT credit_transaction_kind_check CHECK ((kind = ANY (ARRAY['OPENING_GRANT'::text, 'PERIODIC_GRANT'::text, 'MANUAL_ADD'::text, 'MANUAL_DEDUCT'::text, 'MANUAL_SET'::text, 'COST_DEBIT'::text]))),
    CONSTRAINT credit_transaction_replenishment_cycle_id_check CHECK ((replenishment_cycle_id >= 0)),
    CONSTRAINT credit_transaction_request_record_id_check CHECK ((request_record_id > 0)),
    CONSTRAINT credit_transaction_user_id_check CHECK ((user_id > 0)),
    CONSTRAINT credit_transaction_adjustment_operation_id_fkey FOREIGN KEY (adjustment_operation_id) REFERENCES credit_adjustment_receipt(operation_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT credit_transaction_replenishment_cycle_id_fkey FOREIGN KEY (replenishment_cycle_id) REFERENCES credit_replenishment_cycle(id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT credit_transaction_request_record_id_fkey FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE,
    CONSTRAINT credit_transaction_user_id_fkey FOREIGN KEY (user_id) REFERENCES credit_account(user_id) ON DELETE RESTRICT ON UPDATE NO ACTION NOT DEFERRABLE
);

-- 43. operation_audit
CREATE TABLE public.operation_audit (
    id BIGINT NOT NULL,
    occurred_at BIGINT NOT NULL,
    actor_user_id BIGINT NOT NULL,
    operation_kind TEXT NOT NULL,
    result TEXT NOT NULL,
    target_kind TEXT NOT NULL,
    target_id BIGINT,
    detail_json TEXT NOT NULL,
    CONSTRAINT operation_audit_pkey PRIMARY KEY (id),
    CONSTRAINT operation_audit_actor_user_id_check CHECK ((actor_user_id > 0)),
    CONSTRAINT operation_audit_detail_json_check CHECK (CASE WHEN json_text_valid(detail_json) THEN COALESCE(json_text_type(detail_json)='object',false) ELSE false END),
    CONSTRAINT operation_audit_id_check CHECK ((id > 0)),
    CONSTRAINT operation_audit_occurred_at_check CHECK ((occurred_at >= 0)),
    CONSTRAINT operation_audit_operation_kind_check CHECK ((operation_kind = ANY (ARRAY['PROVIDER_CREATE'::text, 'PROVIDER_UPDATE'::text, 'PROVIDER_DELETE'::text, 'PROVIDER_BOOTSTRAP'::text, 'PROVIDER_CREDENTIAL_CREATE'::text, 'PROVIDER_CREDENTIAL_UPDATE'::text, 'PROVIDER_CREDENTIAL_DELETE'::text, 'PROVIDER_CREDENTIAL_REVEAL'::text, 'MODEL_CREATE'::text, 'MODEL_UPDATE'::text, 'MODEL_DELETE'::text, 'MODEL_BILLING_UPDATE'::text, 'MODEL_IMPORT'::text, 'MODEL_BATCH_UPDATE'::text, 'LOGICAL_MODEL_CREATE'::text, 'LOGICAL_MODEL_UPDATE'::text, 'LOGICAL_MODEL_DELETE'::text, 'REQUEST_PATCH_CREATE'::text, 'REQUEST_PATCH_REPLACE'::text, 'REQUEST_PATCH_DELETE'::text, 'RATE_CARD_CREATE'::text, 'RATE_CARD_VERSION_CREATE'::text, 'RATE_CARD_VERSION_CANCEL'::text, 'PRICING_SCHEDULE_CREATE'::text, 'PRICING_SCHEDULE_UPDATE'::text, 'PRICING_SCHEDULE_VERSION_CREATE'::text, 'PRICING_SCHEDULE_VERSION_CANCEL'::text, 'PRICING_ADJUSTMENT_CREATE'::text, 'PRICING_ADJUSTMENT_STOP'::text, 'PRICING_ADJUSTMENT_DELETE'::text, 'FX_MANUAL_RECORD'::text, 'FX_SOURCE_CONFIGURE'::text, 'USER_CREATE'::text, 'USER_UPDATE'::text, 'USER_PASSWORD_RESET'::text, 'USER_ROLE_CHANGE'::text, 'USER_TOTP_CLEAR'::text, 'USER_GROUP_CREATE'::text, 'USER_GROUP_UPDATE'::text, 'USER_GROUP_DELETE'::text, 'USER_GROUP_MEMBERS_REPLACE'::text, 'DEFAULT_GROUP_SET'::text, 'USER_KEY_CREATE'::text, 'USER_KEY_UPDATE'::text, 'USER_KEY_ROTATE'::text, 'USER_KEY_SECRET_REPLACE'::text, 'USER_KEY_REVOKE'::text, 'USER_KEY_REVEAL'::text, 'KEY_POLICY_UPDATE'::text, 'USER_WALLET_ADJUST'::text, 'USER_PLAN_REPLACE'::text, 'USER_PLAN_ENABLE'::text, 'USER_PLAN_DISABLE'::text, 'DIAGNOSTIC_SETTINGS_UPDATE'::text]))),
    CONSTRAINT operation_audit_result_check CHECK ((result = ANY (ARRAY['SUCCESS'::text, 'PARTIAL'::text, 'FAILED'::text, 'UNKNOWN'::text]))),
    CONSTRAINT operation_audit_target_id_check CHECK ((target_id > 0)),
    CONSTRAINT operation_audit_target_kind_check CHECK ((target_kind = ANY (ARRAY['PROVIDER'::text, 'PROVIDER_CREDENTIAL'::text, 'PHYSICAL_MODEL'::text, 'LOGICAL_MODEL'::text, 'REQUEST_PATCH'::text, 'RATE_CARD'::text, 'PRICING_SCHEDULE'::text, 'PRICING_ADJUSTMENT'::text, 'FX'::text, 'USER'::text, 'USER_KEY'::text, 'USER_WALLET'::text, 'USER_PLAN'::text, 'USER_GROUP'::text, 'GROUP_POLICY'::text, 'KEY_POLICY'::text, 'DIAGNOSTIC_SETTINGS'::text, 'MODEL_BATCH'::text])))
);

ALTER TABLE public.provider ADD CONSTRAINT provider_id_current_version_id_fkey FOREIGN KEY (id, current_version_id) REFERENCES provider_version(provider_id, id) ON DELETE NO ACTION ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE public.model ADD CONSTRAINT fk_model_current_version FOREIGN KEY (id, current_version_id) REFERENCES model_version(model_id, id) ON DELETE NO ACTION ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE public.logical_model ADD CONSTRAINT fk_logical_current_version FOREIGN KEY (id, current_version_id) REFERENCES logical_model_version(logical_model_id, id) ON DELETE NO ACTION ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE public.model_billing_profile ADD CONSTRAINT fk_billing_profile_current_version FOREIGN KEY (id, current_version_id) REFERENCES model_billing_profile_version(profile_id, id) ON DELETE NO ACTION ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE public.request_patch_variant ADD CONSTRAINT request_patch_variant_id_current_version_id_fkey FOREIGN KEY (id, current_version_id) REFERENCES request_patch_variant_version(variant_id, id) ON DELETE NO ACTION ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE public.credit_replenishment_plan ADD CONSTRAINT fk_credit_replenishment_plan_current_version FOREIGN KEY (user_id, current_version_id) REFERENCES credit_replenishment_plan_version(user_id, id) ON DELETE RESTRICT ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE public.request_record ADD CONSTRAINT request_record_data_fkey FOREIGN KEY (record_id) REFERENCES request_record_data(request_record_id) ON DELETE RESTRICT ON UPDATE NO ACTION DEFERRABLE INITIALLY DEFERRED;

CREATE INDEX idx_api_key_user ON public.api_key USING btree (user_id, id);

CREATE INDEX idx_credit_replenishment_cycle_user_executed ON public.credit_replenishment_cycle USING btree (user_id, executed_at, id);

CREATE INDEX idx_credit_replenishment_plan_due ON public.credit_replenishment_plan USING btree (enabled, next_scheduled_at, user_id);

CREATE INDEX idx_credit_transaction_user_created ON public.credit_transaction USING btree (user_id, created_at, id);

CREATE INDEX idx_fx_rate_fact_quote_effective ON public.fx_rate_fact USING btree (quote_currency, effective_at DESC, id DESC);

CREATE INDEX idx_pricing_schedule_version_effective ON public.pricing_schedule_version USING btree (schedule_id, effective_from);

CREATE INDEX idx_rate_card_effective ON public.rate_card_version USING btree (rate_card_id, effective_from DESC, created_at DESC, id DESC);

CREATE INDEX idx_request_artifact_present ON public.request_artifact USING btree (request_record_id, artifact_kind) WHERE (object_state = 'PRESENT'::text);

CREATE INDEX idx_request_record_api_key_time ON public.request_record USING btree (api_key_id, received_at DESC, record_id DESC);

CREATE INDEX idx_request_record_data_pricing_adjustment ON request_record_data(pricing_adjustment_id) WHERE pricing_adjustment_id IS NOT NULL;

CREATE INDEX idx_request_record_data_pricing_issue ON public.request_record_data USING btree (request_record_id) WHERE ((pricing_flags & 3) <> 0);

CREATE INDEX idx_request_record_data_rate_card_version ON request_record_data(rate_card_version_id) WHERE rate_card_version_id IS NOT NULL;

CREATE INDEX idx_request_record_end_time ON public.request_record USING btree (((received_at + total_duration_ms)), record_id);

CREATE INDEX idx_request_record_logical_model_time ON public.request_record USING btree (logical_model_id, received_at DESC, record_id DESC);

CREATE INDEX idx_request_record_model_time ON public.request_record USING btree (model_id, received_at DESC, record_id DESC);

CREATE INDEX idx_request_record_provider_time ON public.request_record USING btree (provider_id, received_at DESC, record_id DESC);

CREATE INDEX idx_request_record_time ON public.request_record USING btree (received_at DESC, record_id DESC);

CREATE INDEX idx_request_record_tool_model ON public.request_record_tool USING btree (model_version_id, request_record_id, tool_ordinal);

CREATE INDEX idx_request_record_tool_pricing_adjustment ON request_record_tool(pricing_adjustment_id) WHERE pricing_adjustment_id IS NOT NULL;

CREATE INDEX idx_request_record_tool_pricing_issue ON public.request_record_tool USING btree (request_record_id) WHERE ((pricing_flags & 3) <> 0);

CREATE INDEX idx_request_record_tool_rate_card_version ON request_record_tool(rate_card_version_id) WHERE rate_card_version_id IS NOT NULL;

CREATE INDEX idx_request_record_user_time ON public.request_record USING btree (user_id, received_at DESC, record_id DESC);

CREATE INDEX idx_user_auth_session_user_idle ON public.user_auth_session USING btree (user_id, idle_expires_at, id);

CREATE INDEX idx_user_group_member_group ON public.user_group_member USING btree (group_id, user_id);

CREATE INDEX idx_user_group_model_rule_group ON public.user_group_model_rule USING btree (group_id);

CREATE INDEX operation_audit_actor_time ON public.operation_audit USING btree (actor_user_id, occurred_at DESC, id DESC);

CREATE INDEX operation_audit_kind_time ON public.operation_audit USING btree (operation_kind, occurred_at DESC, id DESC);

CREATE INDEX operation_audit_result_time ON public.operation_audit USING btree (result, occurred_at DESC, id DESC);

CREATE INDEX operation_audit_target_time ON public.operation_audit USING btree (target_kind, target_id, occurred_at DESC, id DESC);

CREATE INDEX operation_audit_time ON public.operation_audit USING btree (occurred_at DESC, id DESC);

CREATE INDEX request_record_data_request_transform ON public.request_record_data USING btree (request_transform_status, request_record_id);

CREATE INDEX request_record_data_response_transform ON public.request_record_data USING btree (response_transform_status, request_record_id);

CREATE INDEX request_record_source_time ON public.request_record USING btree (request_source, received_at DESC, record_id DESC);

CREATE UNIQUE INDEX uq_api_key_active_credential ON public.api_key_credential USING btree (api_key_id) WHERE (revoked_at IS NULL);

CREATE UNIQUE INDEX uq_api_key_active_hash ON public.api_key_credential USING btree (api_key_hash) WHERE (api_key_hash IS NOT NULL);

CREATE UNIQUE INDEX uq_credit_replenishment_cycle_user_key ON public.credit_replenishment_cycle USING btree (user_id, local_cycle_key);

CREATE UNIQUE INDEX uq_credit_transaction_adjustment ON public.credit_transaction USING btree (adjustment_operation_id) WHERE (adjustment_operation_id IS NOT NULL);

CREATE UNIQUE INDEX uq_credit_transaction_cycle ON public.credit_transaction USING btree (replenishment_cycle_id) WHERE (replenishment_cycle_id IS NOT NULL);

CREATE UNIQUE INDEX uq_credit_transaction_request ON public.credit_transaction USING btree (request_record_id) WHERE (request_record_id IS NOT NULL);

CREATE UNIQUE INDEX uq_logical_model_live_public_name ON public.logical_model USING btree (current_public_name) WHERE (deleted_at IS NULL);

CREATE UNIQUE INDEX uq_model_live_public_name ON public.model USING btree (provider_id, current_public_name) WHERE (deleted_at IS NULL);

CREATE UNIQUE INDEX uq_pricing_schedule_effective_live ON public.pricing_schedule_version USING btree (schedule_id, effective_from) WHERE (cancelled_at IS NULL);

CREATE UNIQUE INDEX uq_provider_live_key ON public.provider USING btree (provider_key) WHERE (deleted_at IS NULL);

CREATE UNIQUE INDEX uq_provider_live_name ON public.provider USING btree (name) WHERE (deleted_at IS NULL);

CREATE UNIQUE INDEX uq_rate_card_effective_live ON public.rate_card_version USING btree (rate_card_id, effective_from) WHERE (cancelled_at IS NULL);

CREATE UNIQUE INDEX uq_request_patch_variant_scope ON public.request_patch_variant USING btree (provider_id, request_contract, COALESCE(model_id, (0)::bigint), COALESCE(current_suffix, ''::text)) WHERE (deleted_at IS NULL);

CREATE UNIQUE INDEX uq_request_record_request_id ON public.request_record USING btree (request_id);

CREATE UNIQUE INDEX uq_user_group_live_name ON public.user_group USING btree (name) WHERE (deleted_at IS NULL);

CREATE UNIQUE INDEX uq_user_group_logical_rule ON public.user_group_model_rule USING btree (group_id, effect, logical_model_id) WHERE (target_kind = 'LOGICAL_MODEL'::text);

CREATE UNIQUE INDEX uq_user_group_model_rule ON public.user_group_model_rule USING btree (group_id, effect, model_id) WHERE (target_kind = 'MODEL'::text);

CREATE UNIQUE INDEX uq_user_group_provider_rule ON public.user_group_model_rule USING btree (group_id, effect, provider_id) WHERE (target_kind = 'PROVIDER'::text);

CREATE UNIQUE INDEX uq_users_single_admin ON public.users USING btree (role) WHERE (role = 'admin'::text);

CREATE FUNCTION public.check_sensitive_policy_identity()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF NEW.user_id <> OLD.user_id OR NEW.created_at <> OLD.created_at
       OR NEW.policy_revision < OLD.policy_revision OR NEW.policy_revision::numeric > OLD.policy_revision::numeric + 1 THEN
        RAISE EXCEPTION 'sensitive policy identity or revision is invalid';
    END IF;
    RETURN NEW;
END;
$function$;

CREATE FUNCTION public.check_sensitive_summary_matches_record()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM request_record r WHERE r.record_id = NEW.request_record_id
        AND r.request_id = NEW.summary_payload::jsonb->>'request_id'
        AND r.user_id = (NEW.summary_payload::jsonb->>'user_id')::bigint
    ) THEN
        RAISE EXCEPTION 'sensitive summary does not match request ownership';
    END IF;
    RETURN NEW;
END;
$function$;

CREATE FUNCTION public.guard_admin_no_delete()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF OLD.role='admin' THEN RAISE EXCEPTION 'admin cannot be deleted'; END IF;
    RETURN OLD;
END $function$;

CREATE FUNCTION public.guard_billing_profile_identity()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
 IF NEW.id IS DISTINCT FROM OLD.id OR NEW.model_id IS DISTINCT FROM OLD.model_id OR NEW.billing_scene IS DISTINCT FROM OLD.billing_scene OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
  RAISE EXCEPTION 'accounting profile identity is immutable';
 END IF;
 RETURN NEW;
END $function$;

CREATE FUNCTION public.guard_credit_account_identity()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN IF NEW.user_id IS DISTINCT FROM OLD.user_id OR NEW.currency_code IS DISTINCT FROM OLD.currency_code THEN RAISE EXCEPTION 'wallet identity is immutable'; END IF; RETURN NEW; END
$function$;

CREATE FUNCTION public.guard_credit_replenishment_plan_identity()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN IF NEW.user_id IS DISTINCT FROM OLD.user_id OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN RAISE EXCEPTION 'plan identity is immutable'; END IF; RETURN NEW; END
$function$;

CREATE FUNCTION public.guard_credit_transaction_source_owner()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
 IF (NEW.adjustment_operation_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM credit_adjustment_receipt r WHERE r.operation_id=NEW.adjustment_operation_id AND r.user_id=NEW.user_id AND ((NEW.kind='MANUAL_ADD' AND r.operation='ADD' AND NEW.amount_picos=r.requested_amount_picos) OR (NEW.kind='MANUAL_DEDUCT' AND r.operation='DEDUCT' AND NEW.amount_picos=-r.requested_amount_picos) OR (NEW.kind='MANUAL_SET' AND r.operation='SET_TO'))))
 OR (NEW.request_record_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM request_record r WHERE r.record_id=NEW.request_record_id AND r.user_id=NEW.user_id))
 OR (NEW.replenishment_cycle_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM credit_replenishment_cycle c WHERE c.id=NEW.replenishment_cycle_id AND c.user_id=NEW.user_id)) THEN RAISE EXCEPTION 'ledger source owner mismatch'; END IF;
 RETURN NEW;
END
$function$;

CREATE FUNCTION public.guard_logical_capability_insert()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
 IF EXISTS (SELECT 1 FROM logical_model_version WHERE id=NEW.logical_model_version_id) THEN
  RAISE EXCEPTION 'logical_model_version capability content is already sealed';
 END IF;
 RETURN NEW;
END $function$;

CREATE FUNCTION public.guard_model_capability_insert()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
 IF EXISTS (SELECT 1 FROM model_version WHERE id=NEW.model_version_id) THEN
  RAISE EXCEPTION 'model_version capability content is already sealed';
 END IF;
 RETURN NEW;
END $function$;

CREATE FUNCTION public.guard_pricing_adjustment_insert()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
 IF NEW.stopped_at IS NOT NULL THEN RAISE EXCEPTION 'pricing adjustment must be created unstopped'; END IF;
 PERFORM id FROM model WHERE id=NEW.model_id AND deleted_at IS NULL FOR UPDATE;
 IF NOT FOUND THEN RAISE EXCEPTION 'pricing adjustment model is unavailable'; END IF;
 IF EXISTS (SELECT 1 FROM pricing_adjustment a WHERE a.model_id=NEW.model_id AND NEW.starts_at<COALESCE(a.stopped_at,a.ends_at) AND a.starts_at<NEW.ends_at) THEN
  RAISE EXCEPTION 'pricing adjustment intervals overlap';
 END IF;
 RETURN NEW;
END;
$function$;

CREATE FUNCTION public.guard_pricing_adjustment_mutation()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
 IF (to_jsonb(NEW)-'stopped_at') IS DISTINCT FROM (to_jsonb(OLD)-'stopped_at') OR OLD.stopped_at IS NOT NULL OR NEW.stopped_at IS NULL THEN RAISE EXCEPTION 'pricing adjustment content is immutable'; END IF;
 RETURN NEW;
END $function$;

CREATE FUNCTION public.guard_pricing_schedule_version_mutation()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF TG_OP = 'DELETE' THEN RAISE EXCEPTION 'pricing_schedule_version is immutable'; END IF;
    IF OLD.cancelled_at IS NOT NULL OR NEW.id IS DISTINCT FROM OLD.id
       OR NEW.schedule_id IS DISTINCT FROM OLD.schedule_id
       OR NEW.effective_from IS DISTINCT FROM OLD.effective_from OR NEW.schedule_payload IS DISTINCT FROM OLD.schedule_payload OR NEW.created_at IS DISTINCT FROM OLD.created_at
       OR NEW.cancelled_at IS NULL OR NEW.cancellation_reason IS NULL THEN
        RAISE EXCEPTION 'pricing_schedule_version content is immutable';
    END IF;
    RETURN NEW;
END $function$;

CREATE FUNCTION public.guard_rate_card_identity()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
 IF NEW.id IS DISTINCT FROM OLD.id OR NEW.billing_scene IS DISTINCT FROM OLD.billing_scene OR NEW.currency_code IS DISTINCT FROM OLD.currency_code OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
  RAISE EXCEPTION 'Rate Card identity is immutable';
 END IF;
 RETURN NEW;
END $function$;

CREATE FUNCTION public.guard_rate_card_version_mutation()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
 IF TG_OP='DELETE' THEN RAISE EXCEPTION 'rate_card_version is immutable'; END IF;
 IF (to_jsonb(NEW)-'cancelled_at'-'cancellation_reason') IS DISTINCT FROM (to_jsonb(OLD)-'cancelled_at'-'cancellation_reason')
 OR OLD.cancelled_at IS NOT NULL OR NEW.cancelled_at IS NULL OR NEW.cancellation_reason IS NULL THEN RAISE EXCEPTION 'rate_card_version is immutable'; END IF;
 RETURN NEW;
END $function$;

CREATE FUNCTION public.guard_request_artifact_mutation()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN IF NEW.request_record_id IS DISTINCT FROM OLD.request_record_id OR NEW.artifact_kind IS DISTINCT FROM OLD.artifact_kind OR NEW.storage_backend IS DISTINCT FROM OLD.storage_backend OR NEW.captured_at IS DISTINCT FROM OLD.captured_at OR NEW.partial_reason IS DISTINCT FROM OLD.partial_reason OR NEW.failure_code IS DISTINCT FROM OLD.failure_code OR NEW.content_type IS DISTINCT FROM OLD.content_type OR NEW.content_encoding IS DISTINCT FROM OLD.content_encoding OR NEW.original_size_bytes IS DISTINCT FROM OLD.original_size_bytes OR NEW.stored_size_bytes IS DISTINCT FROM OLD.stored_size_bytes OR NEW.content_sha256 IS DISTINCT FROM OLD.content_sha256 OR NEW.object_sha256 IS DISTINCT FROM OLD.object_sha256 THEN RAISE EXCEPTION 'capture fact is immutable'; END IF; IF (NEW.object_state IS NOT DISTINCT FROM OLD.object_state AND NEW.object_state_updated_at IS DISTINCT FROM OLD.object_state_updated_at) OR (NEW.object_state IS DISTINCT FROM OLD.object_state AND NEW.object_state_updated_at<OLD.object_state_updated_at) THEN RAISE EXCEPTION 'artifact state time mismatch'; END IF; RETURN NEW; END
$function$;

CREATE FUNCTION public.guard_request_patch_scope()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
 IF NEW.id IS DISTINCT FROM OLD.id OR NEW.provider_id IS DISTINCT FROM OLD.provider_id
  OR NEW.request_contract IS DISTINCT FROM OLD.request_contract OR NEW.model_id IS DISTINCT FROM OLD.model_id
  OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
  RAISE EXCEPTION 'request patch scope is immutable';
 END IF;
 RETURN NEW;
END $function$;

CREATE FUNCTION public.guard_request_record_tool_owner()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$ BEGIN IF (NEW.model_version_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM request_record r JOIN model_version v ON v.id=NEW.model_version_id AND v.provider_id=r.provider_id WHERE r.record_id=NEW.request_record_id)) OR (NEW.wallet_amount_picos>0 AND NOT EXISTS(SELECT 1 FROM request_record_data d WHERE d.request_record_id=NEW.request_record_id AND d.wallet_currency_code IS NOT NULL)) THEN RAISE EXCEPTION 'tool owner mismatch'; END IF; RETURN NEW; END $function$;

CREATE FUNCTION public.guard_user_identity_immutable()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF NEW.id <> OLD.id OR NEW.username <> OLD.username THEN
        RAISE EXCEPTION 'User identity is immutable';
    END IF;
    RETURN NEW;
END $function$;

CREATE FUNCTION public.guard_user_key_owner_immutable()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF NEW.user_id <> OLD.user_id THEN RAISE EXCEPTION 'API Key User owner is immutable'; END IF;
    RETURN NEW;
END $function$;

CREATE FUNCTION public.guard_user_login_credential_epoch()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF NEW.credential_epoch='00000000-0000-0000-0000-000000000000' THEN
        RAISE EXCEPTION 'new User requires credential epoch';
    END IF;
    RETURN NEW;
END $function$;

CREATE FUNCTION public.guard_user_login_role()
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
END $function$;

CREATE FUNCTION public.guard_user_totp_owner()
RETURNS trigger LANGUAGE plpgsql AS $function$
BEGIN
  IF TG_OP = 'INSERT' THEN
    IF NOT EXISTS (SELECT 1 FROM users WHERE id=NEW.user_id AND is_enabled) THEN
      RAISE EXCEPTION 'TOTP requires enabled User';
    END IF;
  ELSIF NEW.user_id <> OLD.user_id THEN
    RAISE EXCEPTION 'TOTP owner is immutable';
  END IF;
  RETURN NEW;
END
$function$;

CREATE FUNCTION public.provider_credential_lifecycle()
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
                    AND OLD.secret_ciphertext IS NOT NULL AND OLD.secret_nonce IS NOT NULL AND OLD.secret_key_fingerprint IS NOT NULL AND OLD.secret_hmac IS NOT NULL
                    AND NEW.secret_ciphertext IS NOT NULL AND NEW.secret_nonce IS NOT NULL AND NEW.secret_key_fingerprint IS NOT NULL AND NEW.secret_hmac IS NOT NULL
                    AND (NEW.secret_ciphertext <> OLD.secret_ciphertext OR NEW.secret_nonce <> OLD.secret_nonce OR NEW.secret_key_fingerprint <> OLD.secret_key_fingerprint)
                )
            )) OR
            (OLD.deleted_at IS NULL AND NEW.deleted_at IS NOT NULL AND NEW.is_enabled = FALSE
             AND NEW.secret_ciphertext IS NULL AND NEW.secret_nonce IS NULL
             AND NEW.secret_key_fingerprint IS NULL AND NEW.secret_hmac IS NULL)
        )
    ) THEN
        RAISE EXCEPTION 'Provider Credential identity or Secret cannot be replaced' USING ERRCODE='23000';
    END IF;
    RETURN NEW;
END
$function$;

CREATE FUNCTION public.reject_fact_mutation()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN RAISE EXCEPTION 'fact is immutable'; END
$function$;

CREATE FUNCTION public.reject_immutable()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN RAISE EXCEPTION '% is immutable', TG_TABLE_NAME USING ERRCODE='23000'; END
$function$;

CREATE FUNCTION public.reject_operation_audit_mutation()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN RAISE EXCEPTION 'operation audit is append-only'; END $function$;

CREATE FUNCTION public.reject_sensitive_summary_update()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN RAISE EXCEPTION 'sensitive summary is immutable'; END;
$function$;

CREATE FUNCTION public.validate_billing_binding_scene()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF NEW.rate_card_id IS NOT NULL AND NOT EXISTS (
        SELECT 1
        FROM model_billing_profile p
        JOIN rate_card c ON c.id=NEW.rate_card_id AND c.billing_scene=p.billing_scene
        WHERE p.id=NEW.profile_id AND p.model_id=NEW.model_id
    ) THEN
        RAISE EXCEPTION 'billing profile binding owner or scene mismatch' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END
$function$;

CREATE FUNCTION public.validate_logical_capability_policy()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
 IF NEW.capability_policy='FOLLOW_TARGET' AND EXISTS (
  SELECT 1 FROM logical_model_version_capability WHERE logical_model_version_id=NEW.id) THEN
  RAISE EXCEPTION 'FOLLOW_TARGET cannot persist declared capabilities';
 END IF;
 RETURN NEW;
END $function$;

CREATE TRIGGER operation_audit_immutable BEFORE DELETE OR UPDATE ON public.operation_audit FOR EACH ROW EXECUTE FUNCTION reject_operation_audit_mutation();

CREATE TRIGGER trg_admin_no_delete BEFORE DELETE ON public.users FOR EACH ROW EXECUTE FUNCTION guard_admin_no_delete();

CREATE TRIGGER trg_billing_binding_scene BEFORE INSERT ON public.model_billing_profile_version FOR EACH ROW EXECUTE FUNCTION validate_billing_binding_scene();

CREATE TRIGGER trg_billing_profile_identity BEFORE UPDATE ON public.model_billing_profile FOR EACH ROW EXECUTE FUNCTION guard_billing_profile_identity();

CREATE TRIGGER trg_credit_account_identity BEFORE UPDATE ON public.credit_account FOR EACH ROW EXECUTE FUNCTION guard_credit_account_identity();

CREATE TRIGGER trg_credit_adjustment_receipt_immutable BEFORE DELETE OR UPDATE ON public.credit_adjustment_receipt FOR EACH ROW EXECUTE FUNCTION reject_fact_mutation();

CREATE TRIGGER trg_credit_replenishment_cycle_immutable BEFORE DELETE OR UPDATE ON public.credit_replenishment_cycle FOR EACH ROW EXECUTE FUNCTION reject_fact_mutation();

CREATE TRIGGER trg_credit_replenishment_plan_identity BEFORE UPDATE ON public.credit_replenishment_plan FOR EACH ROW EXECUTE FUNCTION guard_credit_replenishment_plan_identity();

CREATE TRIGGER trg_credit_replenishment_plan_version_immutable BEFORE DELETE OR UPDATE ON public.credit_replenishment_plan_version FOR EACH ROW EXECUTE FUNCTION reject_fact_mutation();

CREATE TRIGGER trg_credit_transaction_immutable BEFORE DELETE OR UPDATE ON public.credit_transaction FOR EACH ROW EXECUTE FUNCTION reject_fact_mutation();

CREATE TRIGGER trg_credit_transaction_source_owner BEFORE INSERT ON public.credit_transaction FOR EACH ROW EXECUTE FUNCTION guard_credit_transaction_source_owner();

CREATE TRIGGER trg_fx_rate_fact_immutable BEFORE DELETE OR UPDATE ON public.fx_rate_fact FOR EACH ROW EXECUTE FUNCTION reject_fact_mutation();

CREATE TRIGGER trg_immutable_billing_version BEFORE DELETE OR UPDATE ON public.model_billing_profile_version FOR EACH ROW EXECUTE FUNCTION reject_immutable();

CREATE TRIGGER trg_immutable_logical_model_version_capability BEFORE DELETE OR UPDATE ON public.logical_model_version_capability FOR EACH ROW EXECUTE FUNCTION reject_immutable();

CREATE TRIGGER trg_immutable_logical_version BEFORE DELETE OR UPDATE ON public.logical_model_version FOR EACH ROW EXECUTE FUNCTION reject_immutable();

CREATE TRIGGER trg_immutable_model_version BEFORE DELETE OR UPDATE ON public.model_version FOR EACH ROW EXECUTE FUNCTION reject_immutable();

CREATE TRIGGER trg_immutable_model_version_capability BEFORE DELETE OR UPDATE ON public.model_version_capability FOR EACH ROW EXECUTE FUNCTION reject_immutable();

CREATE TRIGGER trg_immutable_provider_version BEFORE DELETE OR UPDATE ON public.provider_version FOR EACH ROW EXECUTE FUNCTION reject_immutable();

CREATE TRIGGER trg_immutable_sensitive_summary_update BEFORE UPDATE ON public.request_sensitive_content_summary FOR EACH ROW EXECUTE FUNCTION reject_sensitive_summary_update();

CREATE TRIGGER trg_logical_version_policy BEFORE INSERT ON public.logical_model_version FOR EACH ROW EXECUTE FUNCTION validate_logical_capability_policy();

CREATE TRIGGER trg_pricing_adjustment_content_immutable BEFORE UPDATE ON public.pricing_adjustment FOR EACH ROW EXECUTE FUNCTION guard_pricing_adjustment_mutation();

CREATE TRIGGER trg_pricing_adjustment_insert_guard BEFORE INSERT ON public.pricing_adjustment FOR EACH ROW EXECUTE FUNCTION guard_pricing_adjustment_insert();

CREATE TRIGGER trg_pricing_schedule_version_immutable BEFORE DELETE OR UPDATE ON public.pricing_schedule_version FOR EACH ROW EXECUTE FUNCTION guard_pricing_schedule_version_mutation();

CREATE TRIGGER trg_provider_credential_lifecycle BEFORE UPDATE ON public.provider_credential FOR EACH ROW EXECUTE FUNCTION provider_credential_lifecycle();

CREATE TRIGGER trg_provider_credential_no_delete BEFORE DELETE ON public.provider_credential FOR EACH ROW EXECUTE FUNCTION reject_immutable();

CREATE TRIGGER trg_rate_card_identity BEFORE UPDATE ON public.rate_card FOR EACH ROW EXECUTE FUNCTION guard_rate_card_identity();

CREATE TRIGGER trg_rate_card_version_immutable BEFORE DELETE OR UPDATE ON public.rate_card_version FOR EACH ROW EXECUTE FUNCTION guard_rate_card_version_mutation();

CREATE TRIGGER trg_request_artifact_mutation BEFORE UPDATE ON public.request_artifact FOR EACH ROW EXECUTE FUNCTION guard_request_artifact_mutation();

CREATE TRIGGER trg_request_patch_variant_scope_immutable BEFORE UPDATE ON public.request_patch_variant FOR EACH ROW EXECUTE FUNCTION guard_request_patch_scope();

CREATE TRIGGER trg_request_patch_variant_version_immutable BEFORE DELETE OR UPDATE ON public.request_patch_variant_version FOR EACH ROW EXECUTE FUNCTION reject_immutable();

CREATE TRIGGER trg_request_record_data_immutable BEFORE DELETE OR UPDATE ON public.request_record_data FOR EACH ROW EXECUTE FUNCTION reject_fact_mutation();

CREATE TRIGGER trg_request_record_immutable BEFORE DELETE OR UPDATE ON public.request_record FOR EACH ROW EXECUTE FUNCTION reject_fact_mutation();

CREATE TRIGGER trg_request_record_tool_immutable BEFORE DELETE OR UPDATE ON public.request_record_tool FOR EACH ROW EXECUTE FUNCTION reject_fact_mutation();

CREATE TRIGGER trg_request_record_tool_owner BEFORE INSERT ON public.request_record_tool FOR EACH ROW EXECUTE FUNCTION guard_request_record_tool_owner();

CREATE TRIGGER trg_sealed_logical_model_version_capability_insert BEFORE INSERT ON public.logical_model_version_capability FOR EACH ROW EXECUTE FUNCTION guard_logical_capability_insert();

CREATE TRIGGER trg_sealed_model_version_capability_insert BEFORE INSERT ON public.model_version_capability FOR EACH ROW EXECUTE FUNCTION guard_model_capability_insert();

CREATE TRIGGER trg_sensitive_policy_identity BEFORE UPDATE ON public.user_sensitive_content_policy FOR EACH ROW EXECUTE FUNCTION check_sensitive_policy_identity();

CREATE TRIGGER trg_sensitive_summary_matches_record BEFORE INSERT ON public.request_sensitive_content_summary FOR EACH ROW EXECUTE FUNCTION check_sensitive_summary_matches_record();

CREATE TRIGGER trg_user_identity_immutable BEFORE UPDATE OF id, username ON public.users FOR EACH ROW EXECUTE FUNCTION guard_user_identity_immutable();

CREATE TRIGGER trg_user_key_owner_immutable BEFORE UPDATE OF user_id ON public.api_key FOR EACH ROW EXECUTE FUNCTION guard_user_key_owner_immutable();

CREATE TRIGGER trg_user_login_credential_epoch BEFORE INSERT ON public.users FOR EACH ROW EXECUTE FUNCTION guard_user_login_credential_epoch();

CREATE TRIGGER trg_user_login_role BEFORE UPDATE OF role, is_enabled ON public.users FOR EACH ROW EXECUTE FUNCTION guard_user_login_role();

CREATE TRIGGER trg_user_totp_owner_guard BEFORE INSERT OR UPDATE OF user_id ON public.user_totp FOR EACH ROW EXECUTE FUNCTION guard_user_totp_owner();
