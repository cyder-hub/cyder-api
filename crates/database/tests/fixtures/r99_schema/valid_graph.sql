INSERT INTO provider (
    id, current_version_id, provider_key, current_name, revision, deleted_at, created_at, updated_at
) VALUES
    (1, 101, 'provider-a', 'Provider A', 0, NULL, 1, 1),
    (2, 102, 'provider-b', 'Provider B', 0, NULL, 1, 1);

INSERT INTO upstream_source (
    id, provider_id, current_version_id, wire_family, profile_type, revision, deleted_at, created_at, updated_at
) VALUES
    (11, 1, 111, 'OPENAI', 'OPENAI_COMPATIBLE', 0, NULL, 2, 2),
    (12, 2, 112, 'OPENAI', 'OPENAI_COMPATIBLE', 0, NULL, 2, 2);

INSERT INTO provider_version (
    id, provider_id, version_no, name, is_enabled, credential_selection_mode, default_source_id, created_at
) VALUES
    (101, 1, 1, 'Provider A', {{TRUE}}, 'QUEUE', 11, 3),
    (102, 2, 1, 'Provider B', {{TRUE}}, 'RANDOM', 12, 3);

INSERT INTO upstream_source_version (
    id, source_id, version_no, is_enabled, reported_cost_profile, base_url, use_proxy,
    chat_completions_enabled, chat_completions_path_override,
    embeddings_enabled, embeddings_path_override, rerank_enabled, rerank_path_override, created_at
) VALUES
    (111, 11, 1, {{TRUE}}, 'NONE', 'https://a.invalid/v1', {{FALSE}}, {{TRUE}}, '/chat/completions', NULL, NULL, NULL, NULL, 4),
    (112, 12, 1, {{TRUE}}, 'NONE', 'https://b.invalid/v1', {{FALSE}}, {{TRUE}}, '/chat/completions', NULL, NULL, NULL, NULL, 4);

INSERT INTO provider_credential (
    id, provider_id, description, key_prefix, key_last4, secret_ciphertext, secret_nonce,
    secret_format_version, secret_key_fingerprint, secret_hmac, is_enabled, deleted_at, created_at, updated_at
) VALUES
    (31, 1, NULL, 'sk-a', '0001', {{BLOB8}}, {{BLOB8}}, 1, 'key-a', 'hmac-a', {{TRUE}}, NULL, 5, 5),
    (32, 2, NULL, 'sk-b', '0002', {{BLOB8}}, {{BLOB8}}, 1, 'key-b', 'hmac-b', {{TRUE}}, NULL, 5, 5);

INSERT INTO rate_card (
    id, name_key, name, description, model_kind, currency_code, archived_at, revision, created_at, updated_at
) VALUES (401, 'rate-a', 'Rate A', NULL, 'CHAT', 'USD', NULL, 0, 5, 5);

INSERT INTO rate_card_version (
    id, rate_card_id, version_no, effective_from, pricing_schema_version, pricing_payload,
    payload_hash, cancelled_at, cancellation_reason, created_at
) VALUES (411, 401, 1, 1000, 1, '{}', {{BLOB32}}, NULL, NULL, 6);

INSERT INTO model (
    id, provider_id, current_version_id, current_public_name, model_kind, billing_mode,
    current_rate_card_id, revision, deleted_at, created_at, updated_at
) VALUES
    (21, 1, 121, 'model-a', 'CHAT', 'METERED', 401, 0, NULL, 6, 6),
    (22, 2, 122, 'model-b', 'CHAT', 'FREE', NULL, 0, NULL, 6, 6);

INSERT INTO model_version (
    id, model_id, provider_id, version_no, public_name, upstream_model_name,
    source_selection_mode, is_enabled, direct_access_enabled, created_at
) VALUES
    (121, 21, 1, 1, 'model-a', 'upstream-a', 'EXPLICIT', {{TRUE}}, {{TRUE}}, 7),
    (122, 22, 2, 1, 'model-b', 'upstream-b', 'EXPLICIT', {{TRUE}}, {{TRUE}}, 7);

INSERT INTO model_version_source_binding (model_version_id, provider_id, source_id, is_default) VALUES
    (121, 1, 11, {{TRUE}}),
    (122, 2, 12, {{TRUE}});

INSERT INTO logical_model (
    id, current_version_id, current_public_name, model_kind, description, revision, deleted_at, created_at, updated_at
) VALUES (41, 141, 'logical-a', 'CHAT', NULL, 0, NULL, 8, 8);
INSERT INTO logical_model_version (
    id, logical_model_id, version_no, public_name, target_model_id, is_enabled, created_at
) VALUES (141, 41, 1, 'logical-a', 21, {{TRUE}}, 8);

INSERT INTO request_patch_variant (
    id, source_id, model_id, current_version_id, current_suffix, revision, deleted_at, created_at, updated_at
) VALUES (51, 11, 21, 151, 'tools', 0, NULL, 9, 9);
INSERT INTO request_patch_variant_version (
    id, variant_id, version_no, suffix, is_enabled, expose_in_models,
    rules_schema_version, rules_payload, payload_hash, created_at
) VALUES (151, 51, 1, 'tools', {{TRUE}}, {{TRUE}}, 1, '[]', {{BLOB32}}, 9);

INSERT INTO api_key (
    id, current_version_id, current_name, description, revision, deleted_at, created_at, updated_at
) VALUES
    (61, 161, 'Key A', NULL, 0, NULL, 10, 10),
    (62, 162, 'Key B', NULL, 0, NULL, 10, 10);
INSERT INTO api_key_version (
    id, api_key_id, version_no, name, is_enabled, expires_at, default_action,
    rate_limit_rpm, max_concurrent_requests, quota_daily_requests,
    quota_daily_tokens, quota_monthly_tokens, created_at
) VALUES
    (161, 61, 1, 'Key A', {{TRUE}}, NULL, 'ALLOW', 60, 2, 100, 1000, 10000, 11),
    (162, 62, 1, 'Key B', {{TRUE}}, NULL, 'ALLOW', 60, 2, 100, 1000, 10000, 11);
INSERT INTO api_key_credential (
    id, api_key_id, api_key_hash, key_prefix, key_last4, secret_ciphertext,
    secret_nonce, secret_format_version, secret_key_fingerprint, created_at, revoked_at
) VALUES
    (171, 61, 'hash-a', 'ck-a', '1001', NULL, NULL, NULL, NULL, 12, NULL),
    (172, 62, 'hash-b', 'ck-b', '1002', NULL, NULL, NULL, NULL, 12, NULL);

INSERT INTO credit_account (
    id, api_key_id, currency_code, status, revision, created_at, updated_at, closed_at
) VALUES
    (501, 61, 'USD', 'OPEN', 0, 13, 13, NULL),
    (502, 62, 'USD', 'OPEN', 0, 13, 13, NULL);
INSERT INTO credit_balance_projection (
    credit_account_id, revision, available_amount_picos, consumed_amount_picos,
    unknown_exposure_count, updated_at
) VALUES
    (501, 0, 0, 0, 0, 13),
    (502, 0, 0, 0, 0, 13);

INSERT INTO fx_rate_observation (
    id, kind, provider, provider_date, published_at, observed_at, server_local_date,
    idempotency_sha256, raw_sha256, manual_reason
) VALUES (601, 'MANUAL', NULL, NULL, NULL, 14, '2026-09-07', {{BLOB32}}, NULL, 'contract fixture');
INSERT INTO fx_rate_fact (
    id, observation_id, ordinal, base_currency, quote_currency, rate_numerator,
    rate_denominator, derivation, parent_fact_id_a, parent_fact_id_b, effective_at
) VALUES (611, 601, 0, 'USD', 'CNY', 7, 1, 'DIRECT', NULL, NULL, 14);

INSERT INTO request_record (
    record_id, request_id, client_request_id, api_key_id, api_key_version_id, api_key_credential_id,
    logical_model_id, logical_model_version_id, provider_id, provider_version_id, model_id,
    model_version_id, source_id, source_version_id, provider_credential_id, operation,
    downstream_protocol, upstream_protocol, stream_mode, requested_model_name,
    requested_model_namespace, requested_model_variant, status, terminal_stage, visibility,
    error_code, received_at, persisted_at, total_duration_ms, upstream_request_sent_after_ms,
    first_response_body_after_ms, first_token_after_ms
) VALUES (
    701, '00000000-0000-0000-0000-000000000701', NULL, 61, 161, 171,
    NULL, NULL, 1, 101, 21, 121, 11, 111, 31, 'GENERATION',
    'OPENAI', 'OPENAI', 'NON_STREAMING', 'model-a', 'PHYSICAL', 'BASE', 'ERROR',
    'upstream_response', 'not_visible', 'server_error', 20, 30, 10, 2, NULL, NULL
);

INSERT INTO request_record_detail (
    request_record_id, evidence_schema_version, evidence_content_sha256, client_ip,
    downstream_route_id, base_requested_model_name, resolved_patch_suffix,
    source_selection_reason, upstream_request_target, upstream_request_target_truncated,
    upstream_request_target_original_bytes, upstream_outcome, actual_response_mode,
    upstream_http_status, downstream_http_status, error_http_status, timeout_phase,
    retry_after_seconds, error_summary, error_summary_truncated,
    error_summary_original_bytes, upstream_request_sent_at,
    upstream_response_headers_after_ms, upstream_first_body_chunk_after_ms,
    max_upstream_response_idle_ms
) VALUES (
    701, 13, {{BLOB32}}, '192.0.2.10', 'OPENAI_CHAT_COMPLETIONS', 'model-a', NULL,
    'protocol_match', '/v1/chat/completions?key=%5BREDACTED%5D', {{FALSE}}, 43,
    'FAILED', 'NON_STREAMING', 500, 502, 502, NULL, NULL, 'upstream failed',
    {{FALSE}}, 15, 22, 4, 5, 1
);

INSERT INTO cost_fact (
    request_record_id, fact_schema_version, detail_schema_version, pricing_schema_version,
    pricing_engine_version, billing_mode, non_billable_reason, rating_status, context_state,
    pricing_at, rate_card_id, rate_card_version_id, selected_price_profile,
    pricing_adjustment_id, currency_code, calculated_amount_picos, known_subtotal_amount_picos,
    input_fingerprint, detail_sha256, detail_payload, created_at
) VALUES (
    701, 2, 1, NULL, 2, 'METERED', NULL, 'RATING_FAILED', 'RESOLUTION_FAILED',
    22, NULL, NULL, NULL, NULL, NULL, NULL, NULL, {{BLOB32}}, {{BLOB32}}, '{}', 30
);

INSERT INTO pricing_adjustment (
    id, model_id, name, description, factor_ppm, starts_at, ends_at, stopped_at, created_at
) VALUES (421, 21, 'Adjustment A', NULL, 1000000, 100, 200, NULL, 15);
