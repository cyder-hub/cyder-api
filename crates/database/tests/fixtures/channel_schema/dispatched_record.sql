-- SQL shape/ownership fixture; not a canonical EvidenceEnvelope or CostFact.
INSERT INTO request_record (
    record_id, request_id, api_key_id, api_key_version_id, api_key_credential_id,
    provider_id, provider_version_id, model_id, model_version_id,
    provider_credential_id, channel_snapshot_record_id, operation,
    downstream_protocol, upstream_protocol, stream_mode, requested_model_name,
    requested_model_namespace, requested_model_variant, status, terminal_stage,
    visibility, received_at, persisted_at, total_duration_ms,
    upstream_request_sent_after_ms, first_response_body_after_ms
) VALUES (
    100, '7a24ee24-6268-47f0-89ce-e76e501ef101', 3, 33, 4,
    1, 11, 2, 22, 5, 100, 'GENERATION', 'OPENAI', 'RESPONSES',
    'NON_STREAMING', 'provider/model', 'PHYSICAL', 'BASE', 'SUCCESS',
    'downstream_send', 'headers_committed', 1000, 1010, 10, 1, 9
);
INSERT INTO request_channel_api_snapshot (
    request_record_id, provider_id, provider_version_id, model_id, model_version_id,
    channel_type, api_id, request_contract, rules_version, selection_reason,
    provider_credential_id, credential_form, credential_key_prefix, credential_key_last4,
    patch_snapshot_schema_version, patch_snapshot_payload, patch_snapshot_sha256,
    actual_upstream_method, actual_upstream_url,
    actual_upstream_url_truncated, actual_upstream_url_original_bytes
) VALUES (
    100, 1, 11, 2, 22, 'OPENAI', 'responses', 'RESPONSES', 1, 'CHANNEL_DEFAULT',
    5, 'API_KEY', 'sk-demo', '1234', 1,
    '{"provider_id":1,"model_id":2,"request_contract":"RESPONSES","suffix":null,"provider_base":null,"model_base":null,"provider_suffix":null,"model_suffix":null,"executable":true,"has_conflicts":false}',
    {{BLOB32}}, 'POST', 'https://example.com/v1/responses?key=%5BREDACTED%5D',
    {{FALSE}}, 51
);
