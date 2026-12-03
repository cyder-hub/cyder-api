-- Native evidence captured with the base-version pricing calculator and terminal Writer.
-- Requests 9001, 9002 and 9003 are the charged diagnostic, standard and cost-only diagnostic.

INSERT INTO users(
    id, username, nickname, is_enabled, revision, created_at, updated_at, role, password_verifier,
    credential_epoch, credential_revision
) VALUES (
    7,'native-terminal','Native terminal',TRUE,0,1,1,'user','$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture','00000000-0000-4000-8000-000000000001',1
);

INSERT INTO users(
    id, username, nickname, is_enabled, revision, created_at, updated_at, role, password_verifier,
    credential_epoch, credential_revision
) VALUES (
    8,'legacy-admin','Legacy administrator',TRUE,0,2,2,'admin','$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture','00000000-0000-4000-8000-000000000002',1
);

INSERT INTO api_key(
    id, user_id, name, description, is_enabled, expires_at, revision, revoked_at, created_at, updated_at
) VALUES (
    50,7,'native-terminal',NULL,TRUE,NULL,0,NULL,1,1
);

INSERT INTO api_key_credential(
    id, api_key_id, api_key_hash, key_mask, secret_ciphertext, secret_nonce, secret_key_fingerprint,
    created_at, revoked_at
) VALUES (
    52,50,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','synthetic-key',NULL,NULL,NULL,1,NULL
);

INSERT INTO provider(
    id, current_version_id, provider_key, name, revision, deleted_at, created_at, updated_at
) VALUES (
    1,2,'native-terminal','Native terminal',0,NULL,1,1
);

INSERT INTO provider_version(
    id, provider_id, is_enabled, credential_selection_mode, created_at, channel_type, config_json
) VALUES (
    2,1,TRUE,'QUEUE',1,'DEEPSEEK',
    '{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}'
);

INSERT INTO provider_credential(
    id, provider_id, description, key_mask, secret_ciphertext, secret_nonce, secret_key_fingerprint,
    secret_hmac, is_enabled, deleted_at, created_at, updated_at, credential_form, revision
) VALUES (
    3,1,NULL,'synthetic-provider',FIXTURE_CIPHERTEXT,FIXTURE_NONCE,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',TRUE,NULL,1,1,'API_KEY',1
);

INSERT INTO model(
    id, provider_id, current_version_id, current_public_name, revision, deleted_at, created_at, updated_at
) VALUES (
    10,1,11,'native-terminal',0,NULL,1,1
);

INSERT INTO model(
    id, provider_id, current_version_id, current_public_name, revision, deleted_at, created_at, updated_at
) VALUES (
    20,1,21,'native-tool',0,NULL,1,1
);

INSERT INTO model_version_capability(
    model_version_id, capability
) VALUES (
    11,'CONVERSATION'
);

INSERT INTO model_version_capability(
    model_version_id, capability
) VALUES (
    21,'HOSTED_IMAGE_TOOL'
);

INSERT INTO model_version(
    id, model_id, provider_id, public_name, upstream_model_name, is_enabled, direct_access_enabled,
    default_image_tool_model_id, created_at
) VALUES (
    11,10,1,'native-terminal','upstream',TRUE,TRUE,NULL,1
);

INSERT INTO model_version(
    id, model_id, provider_id, public_name, upstream_model_name, is_enabled, direct_access_enabled,
    default_image_tool_model_id, created_at
) VALUES (
    21,20,1,'native-tool','tool-upstream',TRUE,TRUE,NULL,1
);

INSERT INTO rate_card(
    id, name_key, name, description, billing_scene, currency_code, revision, archived_at, created_at,
    updated_at
) VALUES (
    100,'native terminal','Native terminal',NULL,'CONVERSATION','USD',0,NULL,1,1
);

INSERT INTO rate_card(
    id, name_key, name, description, billing_scene, currency_code, revision, archived_at, created_at,
    updated_at
) VALUES (
    200,'native tool','Native tool',NULL,'HOSTED_IMAGE_TOOL','CNY',0,NULL,1,1
);

INSERT INTO rate_card_version(
    id, rate_card_id, effective_from, pricing_payload, schedule_id, cancelled_at, cancellation_reason,
    created_at
) VALUES (
    101,100,1,
    '{"scheduled":null,"standard":{"base":{"items":[{"charge_trigger":"UPSTREAM_DISPATCHED","selector":{"kind":"REQUEST_COUNT"},"unit_price":{"amount_picos":10,"mode":"FLAT"}}],"min_basis_quantity":0},"tier_mode":"NONE","tiers":[]}}',NULL,NULL,NULL,1
);

INSERT INTO rate_card_version(
    id, rate_card_id, effective_from, pricing_payload, schedule_id, cancelled_at, cancellation_reason,
    created_at
) VALUES (
    201,200,1,
    '{"scheduled":null,"standard":{"base":{"items":[{"charge_trigger":null,"selector":{"key":{"cache":"NOT_APPLICABLE","direction":"OUTPUT","measure":"IMAGE","modality":"IMAGE","purpose":"FINAL_IMAGE","scope":"COMPONENT"},"kind":"USAGE"},"unit_price":{"amount_picos":7,"mode":"FLAT"}}],"min_basis_quantity":0},"tier_mode":"NONE","tiers":[]}}',NULL,NULL,NULL,1
);

INSERT INTO model_billing_profile(
    id, model_id, billing_scene, current_version_id, revision, created_at, updated_at
) VALUES (
    30,10,'CONVERSATION',32,1,1,1
);

INSERT INTO model_billing_profile(
    id, model_id, billing_scene, current_version_id, revision, created_at, updated_at
) VALUES (
    40,20,'HOSTED_IMAGE_TOOL',41,0,1,1
);

INSERT INTO model_billing_profile_version(
    id, profile_id, model_id, accounting_mode, rate_card_id, created_at
) VALUES (
    31,30,10,'WALLET_AND_COST',100,1
);

INSERT INTO model_billing_profile_version(
    id, profile_id, model_id, accounting_mode, rate_card_id, created_at
) VALUES (
    32,30,10,'COST_ONLY',100,1
);

INSERT INTO model_billing_profile_version(
    id, profile_id, model_id, accounting_mode, rate_card_id, created_at
) VALUES (
    41,40,20,'WALLET_AND_COST',200,1
);

INSERT INTO fx_rate_fact(
    id, quote_currency, rate_numerator, rate_denominator, source, provider_date, manual_reason, effective_at
) VALUES (
    500,'CNY',7,1,'MANUAL',NULL,NULL,1
);

INSERT INTO fx_rate_fact(
    id, quote_currency, rate_numerator, rate_denominator, source, provider_date, manual_reason, effective_at
) VALUES (
    502,'CNY',15,2,'ECB','2026-12-01',NULL,4102444800000
);

INSERT INTO credit_account(
    user_id, currency_code, available_amount_picos, consumed_amount_picos, revision, updated_at
) VALUES (
    7,'USD',89,11,1,1796219027509
);

INSERT INTO request_record(
    record_id, request_id, client_request_id, user_id, api_key_id, api_key_credential_id, logical_model_id,
    logical_model_version_id, model_id, model_version_id, provider_id, provider_version_id,
    provider_credential_id, api_id, requested_model_name, resolved_patch_suffix, upstream_reported_model,
    operation, downstream_protocol, status, visibility, error_code, upstream_outcome, actual_response_mode,
    upstream_http_status, received_at, persisted_at, total_duration_ms, request_source,
    upstream_request_sent_after_ms
) VALUES (
    9001,'00000000-0000-0000-0000-000000002329',NULL,7,50,52,NULL,NULL,10,11,1,2,3,'chat_completions','native-terminal',NULL,NULL,'CONVERSATION','OPENAI','SUCCESS','headers_committed',NULL,'SUCCEEDED','NON_STREAMING',200,100,110,10,'ADMIN_DIAGNOSTIC',0
);

INSERT INTO request_record(
    record_id, request_id, client_request_id, user_id, api_key_id, api_key_credential_id, logical_model_id,
    logical_model_version_id, model_id, model_version_id, provider_id, provider_version_id,
    provider_credential_id, api_id, requested_model_name, resolved_patch_suffix, upstream_reported_model,
    operation, downstream_protocol, status, visibility, error_code, upstream_outcome, actual_response_mode,
    upstream_http_status, received_at, persisted_at, total_duration_ms, request_source,
    upstream_request_sent_after_ms
) VALUES (
    9002,'00000000-0000-0000-0000-00000000232a',NULL,7,50,52,NULL,NULL,10,11,1,2,3,'chat_completions','native-terminal',NULL,NULL,'CONVERSATION','OPENAI','SUCCESS','headers_committed',NULL,'SUCCEEDED','NON_STREAMING',200,100,110,10,'STANDARD',0
);

INSERT INTO request_record(
    record_id, request_id, client_request_id, user_id, api_key_id, api_key_credential_id, logical_model_id,
    logical_model_version_id, model_id, model_version_id, provider_id, provider_version_id,
    provider_credential_id, api_id, requested_model_name, resolved_patch_suffix, upstream_reported_model,
    operation, downstream_protocol, status, visibility, error_code, upstream_outcome, actual_response_mode,
    upstream_http_status, received_at, persisted_at, total_duration_ms, request_source,
    upstream_request_sent_after_ms
) VALUES (
    9003,'00000000-0000-0000-0000-00000000232b',NULL,7,50,52,NULL,NULL,10,11,1,2,3,'chat_completions','native-terminal',NULL,NULL,'CONVERSATION','OPENAI','SUCCESS','headers_committed',NULL,'SUCCEEDED','NON_STREAMING',200,100,110,10,'ADMIN_DIAGNOSTIC',0
);

INSERT INTO request_record_data(
    request_record_id, first_response_body_after_ms, first_token_after_ms, primary_usage_flags,
    primary_token_lower_bound, primary_input_tokens, primary_output_tokens, primary_uncached_input_tokens,
    primary_cache_read_input_tokens, primary_cache_write_input_tokens, primary_input_images,
    primary_output_images, primary_pricing_currency_code, wallet_currency_code, primary_amount_picos,
    primary_wallet_amount_picos, primary_usd_amount_picos, primary_pricing_status, primary_cost_status,
    primary_wallet_settlement_status, accounting_flags, pricing_flags, rate_card_version_id,
    pricing_adjustment_id, request_transform_status, response_transform_status, detail_json, billing_json,
    diagnostic_json
) VALUES (
    9001,0,NULL,484415,0,0,0,0,0,0,0,0,'USD','USD',10,10,10,'RATED','RATED','SETTLED',7,0,101,NULL,'NOT_EXECUTED','NOT_EXECUTED',
    '{"actual_upstream_method":"POST","actual_upstream_url":"https://synthetic.invalid/chat","producer_profile":"OPEN_AI_CONVERSATION","request_contract":"CHAT_COMPLETIONS","terminal_stage":"DOWNSTREAM_DELIVERY","upstream_request_sent_at":100}',
    '{"billing_profile_version_id":"31","fx":[{"fx_rate_fact_id":"500","uses":[{"tool_ordinal":0,"use":"PRICING_TO_USD"}]}],"pricing_at":100,"request_charge":{"amount_picos":"10","unit_amount_picos":"10"},"usage":[{"accounting_role":"CHARGEABLE","cache_kind":"UNCACHED","direction":"INPUT","measure":"TOKEN","modality":"TEXT","purpose":"STANDARD","quantity":"0","source":"PROVIDER_REPORTED"},{"accounting_role":"CHARGEABLE","cache_kind":"NOT_APPLICABLE","direction":"OUTPUT","measure":"TOKEN","modality":"TEXT","purpose":"STANDARD","quantity":"0","source":"PROVIDER_REPORTED"}]}',NULL
);

INSERT INTO request_record_data(
    request_record_id, first_response_body_after_ms, first_token_after_ms, primary_usage_flags,
    primary_token_lower_bound, primary_input_tokens, primary_output_tokens, primary_uncached_input_tokens,
    primary_cache_read_input_tokens, primary_cache_write_input_tokens, primary_input_images,
    primary_output_images, primary_pricing_currency_code, wallet_currency_code, primary_amount_picos,
    primary_wallet_amount_picos, primary_usd_amount_picos, primary_pricing_status, primary_cost_status,
    primary_wallet_settlement_status, accounting_flags, pricing_flags, rate_card_version_id,
    pricing_adjustment_id, request_transform_status, response_transform_status, detail_json, billing_json,
    diagnostic_json
) VALUES (
    9002,0,NULL,484415,5,0,5,0,0,0,0,0,'USD',NULL,10,0,10,'PARTIALLY_RATED','PARTIALLY_RATED','NOT_REQUIRED',1,1,101,NULL,'UNKNOWN','UNKNOWN',
    '{"actual_upstream_method":"POST","actual_upstream_url":"https://synthetic.invalid/chat","producer_profile":"OPEN_AI_CONVERSATION","request_contract":"CHAT_COMPLETIONS","terminal_stage":"DOWNSTREAM_DELIVERY","upstream_request_sent_at":100}',
    '{"billing_profile_version_id":"32","pricing_at":100,"request_charge":{"amount_picos":"10","unit_amount_picos":"10"},"usage":[{"accounting_role":"CHARGEABLE","cache_kind":"UNCACHED","direction":"INPUT","measure":"TOKEN","modality":"TEXT","purpose":"STANDARD","quantity":"0","source":"PROVIDER_REPORTED"},{"accounting_role":"CHARGEABLE","cache_kind":"NOT_APPLICABLE","direction":"OUTPUT","issues":[{"code":"MISSING_PRICE"}],"measure":"TOKEN","modality":"TEXT","purpose":"STANDARD","quantity":"5","source":"PROVIDER_REPORTED"}]}',NULL
);

INSERT INTO request_record_data(
    request_record_id, first_response_body_after_ms, first_token_after_ms, primary_usage_flags,
    primary_token_lower_bound, primary_input_tokens, primary_output_tokens, primary_uncached_input_tokens,
    primary_cache_read_input_tokens, primary_cache_write_input_tokens, primary_input_images,
    primary_output_images, primary_pricing_currency_code, wallet_currency_code, primary_amount_picos,
    primary_wallet_amount_picos, primary_usd_amount_picos, primary_pricing_status, primary_cost_status,
    primary_wallet_settlement_status, accounting_flags, pricing_flags, rate_card_version_id,
    pricing_adjustment_id, request_transform_status, response_transform_status, detail_json, billing_json,
    diagnostic_json
) VALUES (
    9003,0,NULL,484415,5,0,5,0,0,0,0,0,'USD',NULL,10,0,10,'PARTIALLY_RATED','PARTIALLY_RATED','NOT_REQUIRED',1,1,101,NULL,'UNKNOWN','UNKNOWN',
    '{"actual_upstream_method":"POST","actual_upstream_url":"https://synthetic.invalid/chat","producer_profile":"OPEN_AI_CONVERSATION","request_contract":"CHAT_COMPLETIONS","terminal_stage":"DOWNSTREAM_DELIVERY","upstream_request_sent_at":100}',
    '{"billing_profile_version_id":"32","pricing_at":100,"request_charge":{"amount_picos":"10","unit_amount_picos":"10"},"usage":[{"accounting_role":"CHARGEABLE","cache_kind":"UNCACHED","direction":"INPUT","measure":"TOKEN","modality":"TEXT","purpose":"STANDARD","quantity":"0","source":"PROVIDER_REPORTED"},{"accounting_role":"CHARGEABLE","cache_kind":"NOT_APPLICABLE","direction":"OUTPUT","issues":[{"code":"MISSING_PRICE"}],"measure":"TOKEN","modality":"TEXT","purpose":"STANDARD","quantity":"5","source":"PROVIDER_REPORTED"}]}',NULL
);

INSERT INTO request_record_tool(
    request_record_id, tool_ordinal, tool_kind, model_version_id, upstream_reported_model, call_count,
    usage_flags, token_lower_bound, input_tokens, output_tokens, uncached_input_tokens,
    cache_read_input_tokens, cache_write_input_tokens, input_images, output_images, pricing_currency_code,
    amount_picos, wallet_amount_picos, usd_amount_picos, pricing_status, cost_status,
    wallet_settlement_status, accounting_flags, pricing_flags, rate_card_version_id, pricing_adjustment_id,
    detail_json, billing_json
) VALUES (
    9001,0,'IMAGE_MODEL',21,NULL,0,519,0,0,0,0,0,0,0,1,'CNY',7,1,1,'RATED','RATED','SETTLED',7,0,201,NULL,
    '{"producer_profile":"HOSTED_IMAGE_TOOL"}',
    '{"billing_profile_version_id":"41","usage":[{"measure":"IMAGE","direction":"OUTPUT","modality":"IMAGE","cache_kind":"NOT_APPLICABLE","purpose":"FINAL_IMAGE","accounting_role":"CHARGEABLE","quantity":"1","source":"PROVIDER_REPORTED","price":{"unit_amount_picos":"7","amount_picos":"7"}}],"images":[{"result_id":"17:owned-native-toolimage-1","result_class":"FINAL","source":"PROVIDER_RESPONSE","downstream_materialized":true}]}'
);

INSERT INTO request_artifact(
    request_record_id, artifact_kind, storage_backend, object_state, object_state_updated_at, captured_at,
    partial_reason, failure_code, content_type, content_encoding, original_size_bytes, stored_size_bytes,
    content_sha256, object_sha256
) VALUES (
    9001,'DOWNSTREAM_RESPONSE','LOCAL','PRESENT',110,109,NULL,NULL,'JSON','IDENTITY',2,2,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb'
);

INSERT INTO request_artifact(
    request_record_id, artifact_kind, storage_backend, object_state, object_state_updated_at, captured_at,
    partial_reason, failure_code, content_type, content_encoding, original_size_bytes, stored_size_bytes,
    content_sha256, object_sha256
) VALUES (
    9002,'DOWNSTREAM_RESPONSE','LOCAL','PRESENT',110,109,NULL,NULL,'JSON','IDENTITY',2,2,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb'
);

INSERT INTO request_artifact(
    request_record_id, artifact_kind, storage_backend, object_state, object_state_updated_at, captured_at,
    partial_reason, failure_code, content_type, content_encoding, original_size_bytes, stored_size_bytes,
    content_sha256, object_sha256
) VALUES (
    9003,'DOWNSTREAM_RESPONSE','LOCAL','PRESENT',110,109,NULL,NULL,'JSON','IDENTITY',2,2,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb'
);

INSERT INTO request_sensitive_content_summary(
    request_record_id, summary_payload
) VALUES (
    9001,
    '{"candidates":1,"failure_reason":null,"mappings":1,"policy_revision":0,"provider_id":1,"replacements":1,"request_id":"00000000-0000-0000-0000-000000002329","restorations":0,"rules":[{"action":"REPLACE","candidates":1,"replacements":1,"rule_id":{"id":"private_key","kind":"PRESET"}}],"status":"EVALUATED","user_id":7}'
);

INSERT INTO credit_transaction(
    id, user_id, kind, amount_picos, adjustment_operation_id, request_record_id, replenishment_cycle_id,
    created_at
) VALUES (
    501,7,'OPENING_GRANT',100,NULL,NULL,NULL,1
);

INSERT INTO credit_transaction(
    id, user_id, kind, amount_picos, adjustment_operation_id, request_record_id, replenishment_cycle_id,
    created_at
) VALUES (
    163760552972288,7,'COST_DEBIT',-11,NULL,9001,NULL,1796219027509
);

INSERT INTO operation_audit(
    id, occurred_at, actor_user_id, operation_kind, result, target_kind, target_id, detail_json
) VALUES (
    601,72,8,'DIAGNOSTIC_SETTINGS_UPDATE','SUCCESS','DIAGNOSTIC_SETTINGS',NULL,
    '{"content":{"kind":"APPLIED","changes":{"fields":[{"field":"DIAGNOSTIC_CONSUMER_KEY","change":{"before":null,"after":"50"}}]}}}'
);
