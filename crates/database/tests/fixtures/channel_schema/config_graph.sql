-- SQL constraint fixture only. Dummy Secret/hash bytes are not credentials.
-- The caller owns a transaction because root/current-version FKs are deferred.
INSERT INTO provider (
    id, current_version_id, provider_key, current_name, revision, created_at, updated_at
) VALUES
    (1, 11, 'provider', 'provider-at-dispatch', 0, 0, 0),
    (6, 66, 'vertex', 'vertex', 0, 0, 0);

INSERT INTO provider_version (
    id, provider_id, version_no, name, is_enabled, credential_selection_mode,
    channel_type, config_structure_version, config_json, created_at
) VALUES
    (11, 1, 1, 'provider-at-dispatch', {{TRUE}}, 'QUEUE', 'OPENAI', 1,
     '{"base_url_override":null,"use_proxy":false}', 0),
    (66, 6, 1, 'vertex', {{TRUE}}, 'RANDOM', 'VERTEX_AI', 1,
     '{"project":"fixture-project","location":"global","use_proxy":false}', 0);

INSERT INTO provider_credential (
    id, provider_id, credential_form, key_prefix, key_last4, secret_ciphertext,
    secret_nonce, secret_format_version, secret_key_fingerprint, secret_hmac,
    is_enabled, created_at, updated_at
) VALUES
    (5, 1, 'API_KEY', 'sk-demo', '1234', {{BLOB8}}, {{BLOB8}}, 1,
     'fixture-fingerprint', 'fixture-hmac', {{TRUE}}, 0, 0),
    (8, 6, 'VERTEX_SERVICE_ACCOUNT', 'vertex-demo', '5678', {{BLOB8}}, {{BLOB8}}, 1,
     'fixture-fingerprint', 'fixture-hmac', {{TRUE}}, 0, 0);

INSERT INTO model (
    id, provider_id, current_version_id, current_public_name,
    revision, created_at, updated_at
) VALUES
    (2, 1, 22, 'model', 0, 0, 0),
    (7, 6, 77, 'vertex-model', 0, 0, 0);

INSERT INTO model_version (
    id, model_id, provider_id, version_no, public_name, upstream_model_name,
    is_enabled, direct_access_enabled, created_at
) VALUES
    (22, 2, 1, 1, 'model', 'remote-model', {{TRUE}}, {{TRUE}}, 0),
    (77, 7, 6, 1, 'vertex-model', 'remote-vertex-model', {{TRUE}}, {{TRUE}}, 0);

INSERT INTO model_version_capability(model_version_id, capability) VALUES
    (22, 'CONVERSATION'),
    (77, 'CONVERSATION');

INSERT INTO api_key (
    id, current_version_id, current_name, revision, created_at, updated_at
) VALUES (3, 33, 'downstream', 0, 0, 0);
INSERT INTO api_key_version (
    id, api_key_id, version_no, name, is_enabled, default_action, created_at
) VALUES (33, 3, 1, 'downstream', {{TRUE}}, 'ALLOW', 0);
INSERT INTO api_key_credential (
    id, api_key_id, api_key_hash, key_prefix, key_last4, created_at
) VALUES (4, 3, 'fixture-opaque-hash', 'cyder-a', '5678', 0);
