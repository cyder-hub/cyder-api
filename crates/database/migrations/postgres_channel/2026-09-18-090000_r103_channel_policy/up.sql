-- R10.3 ordered increment. Existing JSON/digests/financial facts are copied unchanged.

SET CONSTRAINTS ALL IMMEDIATE;

DO $r103$ DECLARE constraint_name TEXT; BEGIN FOR constraint_name IN SELECT conname FROM pg_catalog.pg_constraint WHERE conrelid = 'provider_version'::regclass AND contype = 'c' LOOP EXECUTE format('ALTER TABLE provider_version DROP CONSTRAINT %I', constraint_name); END LOOP; END $r103$;

ALTER TABLE provider_version ADD CONSTRAINT r103_provider_version_check_0 CHECK (id > 0);

ALTER TABLE provider_version ADD CONSTRAINT r103_provider_version_check_1 CHECK (provider_id > 0);

ALTER TABLE provider_version ADD CONSTRAINT r103_provider_version_check_2 CHECK (version_no > 0);

ALTER TABLE provider_version ADD CONSTRAINT r103_provider_version_check_3 CHECK (length(name) BETWEEN 1 AND 120);

ALTER TABLE provider_version ADD CONSTRAINT r103_provider_version_check_4 CHECK (credential_selection_mode IN ('QUEUE', 'RANDOM'));

ALTER TABLE provider_version ADD CONSTRAINT r103_provider_version_check_5 CHECK (created_at >= 0);

ALTER TABLE provider_version ADD CONSTRAINT r103_provider_version_check_6 CHECK (channel_type IN ('OPENAI', 'ANTHROPIC', 'GEMINI', 'VERTEX_AI', 'OPENAI_COMPATIBLE', 'RESPONSES_COMPATIBLE', 'ANTHROPIC_COMPATIBLE', 'GEMINI_COMPATIBLE', 'DEEPSEEK', 'CLINEPASS'));

ALTER TABLE provider_version ADD CONSTRAINT r103_provider_version_check_7 CHECK (config_structure_version IN (1, 2));

ALTER TABLE provider_version ADD CONSTRAINT r103_provider_version_check_8 CHECK (octet_length(config_json) <= 8192 AND jsonb_typeof(config_json::jsonb) = 'object');

ALTER TABLE provider_version ADD CONSTRAINT r103_provider_version_check_9 CHECK (channel_type NOT IN ('DEEPSEEK', 'CLINEPASS') OR config_structure_version = 2);

ALTER TABLE provider_version ADD CONSTRAINT r103_provider_version_check_10 CHECK (config_structure_version <> 2 OR jsonb_typeof(config_json::jsonb -> 'generation_api_policy') IS NOT DISTINCT FROM 'object');

ALTER TABLE request_channel_api_snapshot ADD COLUMN generation_api_policy_schema_version INTEGER;

ALTER TABLE request_channel_api_snapshot ADD COLUMN generation_api_policy_payload TEXT;

ALTER TABLE request_channel_api_snapshot ADD COLUMN generation_api_policy_sha256 BYTEA;

ALTER TABLE request_channel_api_snapshot ADD COLUMN generation_selection_schema_version INTEGER;

ALTER TABLE request_channel_api_snapshot ADD COLUMN generation_selection_payload TEXT;

ALTER TABLE request_channel_api_snapshot ADD COLUMN generation_selection_sha256 BYTEA;

DO $r103$ DECLARE constraint_name TEXT; BEGIN FOR constraint_name IN SELECT conname FROM pg_catalog.pg_constraint WHERE conrelid = 'request_channel_api_snapshot'::regclass AND contype = 'c' LOOP EXECUTE format('ALTER TABLE request_channel_api_snapshot DROP CONSTRAINT %I', constraint_name); END LOOP; END $r103$;

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_0 CHECK (request_record_id > 0);

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_1 CHECK (provider_id > 0);

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_2 CHECK (provider_version_id > 0);

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_3 CHECK (model_id > 0);

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_4 CHECK (model_version_id > 0);

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_5 CHECK (channel_type IN ('OPENAI', 'ANTHROPIC', 'GEMINI', 'VERTEX_AI', 'OPENAI_COMPATIBLE', 'RESPONSES_COMPATIBLE', 'ANTHROPIC_COMPATIBLE', 'GEMINI_COMPATIBLE', 'DEEPSEEK', 'CLINEPASS'));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_6 CHECK (rules_version IN (1, 2));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_7 CHECK (selection_reason IN ('ONLY_LEGAL_API', 'LOWEST_LOSS', 'PROTOCOL_MATCH', 'CHANNEL_DEFAULT', 'INSTANCE_DEFAULT', 'REMAINING_LOWEST_LOSS', 'REMAINING_PRIORITY'));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_8 CHECK (provider_credential_id IS NULL OR (provider_credential_id > 0));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_9 CHECK (credential_form IS NULL OR credential_form IN ('API_KEY', 'VERTEX_SERVICE_ACCOUNT'));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_10 CHECK (credential_key_prefix IS NULL OR length(credential_key_prefix) BETWEEN 1 AND 16);

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_11 CHECK (credential_key_last4 IS NULL OR length(credential_key_last4) BETWEEN 1 AND 4);

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_12 CHECK (patch_snapshot_schema_version IS NULL OR (patch_snapshot_schema_version = 1));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_13 CHECK (patch_snapshot_payload IS NULL OR (octet_length(patch_snapshot_payload) <= 4096 AND jsonb_typeof(patch_snapshot_payload::jsonb) = 'object'));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_14 CHECK (patch_snapshot_sha256 IS NULL OR (octet_length(patch_snapshot_sha256) = 32));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_15 CHECK (actual_upstream_method IS NULL OR length(actual_upstream_method) > 0);

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_16 CHECK (actual_upstream_url IS NULL OR octet_length(actual_upstream_url) <= 4096);

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_17 CHECK (actual_upstream_url_original_bytes IS NULL OR (actual_upstream_url_original_bytes >= 0));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_18 CHECK (generation_api_policy_schema_version IS NULL OR generation_api_policy_schema_version = 1);

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_19 CHECK (generation_api_policy_payload IS NULL OR (octet_length(generation_api_policy_payload) <= 4096 AND jsonb_typeof(generation_api_policy_payload::jsonb) = 'object'));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_20 CHECK (generation_api_policy_sha256 IS NULL OR octet_length(generation_api_policy_sha256) = 32);

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_21 CHECK (generation_selection_schema_version IS NULL OR generation_selection_schema_version = 1);

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_22 CHECK (generation_selection_payload IS NULL OR (octet_length(generation_selection_payload) <= 4096 AND jsonb_typeof(generation_selection_payload::jsonb) = 'object'));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_23 CHECK (generation_selection_sha256 IS NULL OR octet_length(generation_selection_sha256) = 32);

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_24 CHECK ((channel_type = 'OPENAI' AND api_id = 'responses' AND request_contract = 'RESPONSES') OR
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
        (channel_type = 'GEMINI_COMPATIBLE' AND api_id = 'count_tokens' AND request_contract = 'GEMINI_COUNT_TOKENS') OR
        (channel_type = 'DEEPSEEK' AND api_id = 'chat_completions' AND request_contract = 'CHAT_COMPLETIONS') OR
        (channel_type = 'DEEPSEEK' AND api_id = 'responses' AND request_contract = 'RESPONSES') OR
        (channel_type = 'DEEPSEEK' AND api_id = 'messages' AND request_contract = 'ANTHROPIC_MESSAGES') OR
        (channel_type = 'CLINEPASS' AND api_id = 'chat_completions' AND request_contract = 'CHAT_COMPLETIONS'));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_25 CHECK (selection_reason <> 'CHANNEL_DEFAULT' OR ((channel_type = 'OPENAI' AND api_id = 'responses') OR (channel_type = 'ANTHROPIC' AND api_id = 'messages') OR (channel_type = 'GEMINI' AND api_id = 'generate_content') OR (channel_type = 'VERTEX_AI' AND api_id = 'generate_content') OR (channel_type = 'OPENAI_COMPATIBLE' AND api_id = 'chat_completions') OR (channel_type = 'RESPONSES_COMPATIBLE' AND api_id = 'responses') OR (channel_type = 'ANTHROPIC_COMPATIBLE' AND api_id = 'messages') OR (channel_type = 'GEMINI_COMPATIBLE' AND api_id = 'generate_content')));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_26 CHECK ((provider_credential_id IS NULL) = (credential_form IS NULL));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_27 CHECK ((provider_credential_id IS NULL) = (credential_key_prefix IS NULL));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_28 CHECK ((provider_credential_id IS NULL) = (credential_key_last4 IS NULL));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_29 CHECK (credential_form IS NULL OR ((channel_type = 'VERTEX_AI' AND credential_form = 'VERTEX_SERVICE_ACCOUNT') OR (channel_type <> 'VERTEX_AI' AND credential_form = 'API_KEY')));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_30 CHECK ((patch_snapshot_schema_version IS NULL) = (patch_snapshot_payload IS NULL));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_31 CHECK ((patch_snapshot_schema_version IS NULL) = (patch_snapshot_sha256 IS NULL));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_32 CHECK (patch_snapshot_payload IS NULL OR request_contract IN ('CHAT_COMPLETIONS', 'RESPONSES', 'ANTHROPIC_MESSAGES', 'GEMINI_GENERATE_CONTENT'));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_33 CHECK ((actual_upstream_url IS NULL) = (actual_upstream_url_truncated IS NULL));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_34 CHECK ((actual_upstream_url IS NULL) = (actual_upstream_url_original_bytes IS NULL));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_35 CHECK (actual_upstream_url IS NULL OR actual_upstream_url_original_bytes >= octet_length(actual_upstream_url));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_36 CHECK ((generation_api_policy_schema_version IS NULL) = (generation_api_policy_payload IS NULL));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_37 CHECK ((generation_api_policy_schema_version IS NULL) = (generation_api_policy_sha256 IS NULL));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_38 CHECK ((generation_selection_schema_version IS NULL) = (generation_selection_payload IS NULL));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_39 CHECK ((generation_selection_schema_version IS NULL) = (generation_selection_sha256 IS NULL));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_40 CHECK (rules_version <> 1 OR (channel_type NOT IN ('DEEPSEEK', 'CLINEPASS') AND generation_api_policy_schema_version IS NULL AND generation_selection_schema_version IS NULL AND selection_reason IN ('ONLY_LEGAL_API', 'LOWEST_LOSS', 'PROTOCOL_MATCH', 'CHANNEL_DEFAULT')));

ALTER TABLE request_channel_api_snapshot ADD CONSTRAINT r103_request_channel_api_snapshot_check_41 CHECK (rules_version <> 2 OR (generation_api_policy_schema_version IS NOT NULL AND ((request_contract IN ('CHAT_COMPLETIONS', 'RESPONSES', 'ANTHROPIC_MESSAGES', 'GEMINI_GENERATE_CONTENT') AND generation_selection_schema_version IS NOT NULL AND selection_reason IN ('PROTOCOL_MATCH', 'INSTANCE_DEFAULT', 'REMAINING_LOWEST_LOSS', 'REMAINING_PRIORITY')) OR (request_contract NOT IN ('CHAT_COMPLETIONS', 'RESPONSES', 'ANTHROPIC_MESSAGES', 'GEMINI_GENERATE_CONTENT') AND generation_selection_schema_version IS NULL AND selection_reason = 'ONLY_LEGAL_API'))));

DO $r103$ DECLARE constraint_name TEXT; BEGIN FOR constraint_name IN SELECT conname FROM pg_catalog.pg_constraint WHERE conrelid = 'request_record_detail'::regclass AND contype = 'c' LOOP EXECUTE format('ALTER TABLE request_record_detail DROP CONSTRAINT %I', constraint_name); END LOOP; END $r103$;

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_0 CHECK (request_record_id > 0);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_1 CHECK (evidence_schema_version IN (15, 16));

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_2 CHECK (octet_length(evidence_content_sha256) = 32);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_3 CHECK (client_ip IS NULL OR length(client_ip) BETWEEN 1 AND 45);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_4 CHECK (downstream_route_id IN ('OPENAI_CHAT_COMPLETIONS', 'OPENAI_EMBEDDINGS', 'OPENAI_RERANK', 'OPENAI_MODELS', 'RESPONSES_CREATE', 'RESPONSES_MODELS', 'ANTHROPIC_MESSAGES', 'ANTHROPIC_COUNT_TOKENS', 'ANTHROPIC_MODELS', 'GEMINI_GENERATE_CONTENT', 'GEMINI_STREAM_GENERATE_CONTENT', 'GEMINI_EMBED_CONTENT', 'GEMINI_BATCH_EMBED_CONTENT', 'GEMINI_COUNT_TOKENS', 'GEMINI_MODELS'));

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_5 CHECK (base_requested_model_name IS NULL OR length(base_requested_model_name) BETWEEN 1 AND 1024);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_6 CHECK (resolved_patch_suffix IS NULL OR length(resolved_patch_suffix) BETWEEN 1 AND 64);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_7 CHECK (upstream_outcome IN ('NOT_DISPATCHED', 'SUCCEEDED', 'FAILED', 'INDETERMINATE'));

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_8 CHECK (actual_response_mode IN ('NOT_FORMED', 'NON_STREAMING', 'STREAMING'));

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_9 CHECK (upstream_http_status IS NULL OR upstream_http_status BETWEEN 100 AND 599);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_10 CHECK (downstream_http_status IS NULL OR downstream_http_status BETWEEN 100 AND 599);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_11 CHECK (error_http_status IS NULL OR error_http_status BETWEEN 100 AND 599);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_12 CHECK (timeout_phase IS NULL OR timeout_phase IN ('connect', 'request_send', 'first_byte', 'response_idle', 'total'));

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_13 CHECK (retry_after_seconds IS NULL OR retry_after_seconds >= 0);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_14 CHECK (error_summary IS NULL OR octet_length(error_summary) <= 1024);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_15 CHECK (error_summary_original_bytes IS NULL OR error_summary_original_bytes >= 0);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_16 CHECK (upstream_request_sent_at IS NULL OR upstream_request_sent_at >= 0);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_17 CHECK (upstream_response_headers_after_ms IS NULL OR upstream_response_headers_after_ms >= 0);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_18 CHECK (upstream_first_body_chunk_after_ms IS NULL OR upstream_first_body_chunk_after_ms >= 0);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_19 CHECK (max_upstream_response_idle_ms IS NULL OR max_upstream_response_idle_ms >= 0);

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_20 CHECK ((error_summary IS NULL) = (error_summary_truncated IS NULL));

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_21 CHECK ((error_summary IS NULL) = (error_summary_original_bytes IS NULL));

ALTER TABLE request_record_detail ADD CONSTRAINT r103_request_record_detail_check_22 CHECK (error_summary IS NULL OR error_summary_original_bytes >= octet_length(error_summary));

DO $r103$ DECLARE constraint_name TEXT; BEGIN FOR constraint_name IN SELECT conname FROM pg_catalog.pg_constraint WHERE conrelid = 'request_diagnostic'::regclass AND contype = 'c' LOOP EXECUTE format('ALTER TABLE request_diagnostic DROP CONSTRAINT %I', constraint_name); END LOOP; END $r103$;

ALTER TABLE request_diagnostic ADD CONSTRAINT r103_request_diagnostic_check_0 CHECK (request_record_id > 0);

ALTER TABLE request_diagnostic ADD CONSTRAINT r103_request_diagnostic_check_1 CHECK (payload_schema_version IN (2, 3));

ALTER TABLE request_diagnostic ADD CONSTRAINT r103_request_diagnostic_check_2 CHECK (octet_length(timeline_payload) <= 262144);

CREATE FUNCTION r103_validate_provider_generation_policy() RETURNS trigger AS $$
DECLARE policy jsonb; allowed jsonb;
BEGIN
 IF NEW.config_structure_version = 2 THEN
  policy := NEW.config_json::jsonb -> 'generation_api_policy';
  allowed := CASE NEW.channel_type WHEN 'OPENAI' THEN '["responses","chat_completions"]'::jsonb WHEN 'ANTHROPIC' THEN '["messages"]'::jsonb WHEN 'GEMINI' THEN '["generate_content","openai_chat"]'::jsonb WHEN 'VERTEX_AI' THEN '["generate_content"]'::jsonb WHEN 'OPENAI_COMPATIBLE' THEN '["chat_completions"]'::jsonb WHEN 'RESPONSES_COMPATIBLE' THEN '["responses"]'::jsonb WHEN 'ANTHROPIC_COMPATIBLE' THEN '["messages"]'::jsonb WHEN 'GEMINI_COMPATIBLE' THEN '["generate_content"]'::jsonb WHEN 'DEEPSEEK' THEN '["chat_completions","responses","messages"]'::jsonb WHEN 'CLINEPASS' THEN '["chat_completions"]'::jsonb END;
  IF NOT COALESCE(jsonb_typeof(policy -> 'default_api') = 'string' AND jsonb_typeof(policy -> 'disabled_apis') = 'array', FALSE) THEN
   RAISE EXCEPTION 'invalid generation API policy shape for Provider Version';
  END IF;
  IF NOT EXISTS (SELECT 1 FROM jsonb_array_elements_text(allowed) AS a(value) WHERE value = policy ->> 'default_api')
   OR EXISTS (SELECT 1 FROM jsonb_array_elements(policy -> 'disabled_apis') AS d(value) WHERE jsonb_typeof(value) <> 'string' OR NOT allowed @> jsonb_build_array(value))
   OR EXISTS (SELECT 1 FROM jsonb_array_elements_text(policy -> 'disabled_apis') AS d(value) WHERE value = policy ->> 'default_api')
   OR (SELECT count(*) FROM jsonb_array_elements_text(policy -> 'disabled_apis')) <> (SELECT count(DISTINCT value) FROM jsonb_array_elements_text(policy -> 'disabled_apis') AS d(value)) THEN
   RAISE EXCEPTION 'invalid generation API policy for Provider Version';
  END IF;
 END IF;
 RETURN NEW;
END; $$ LANGUAGE plpgsql;
CREATE TRIGGER trg_r103_provider_generation_policy BEFORE INSERT ON provider_version
FOR EACH ROW EXECUTE FUNCTION r103_validate_provider_generation_policy();

CREATE FUNCTION r103_validate_generation_snapshot_source() RETURNS trigger AS $$
DECLARE policy jsonb; proof jsonb; p provider_version%ROWTYPE; r request_record%ROWTYPE; source_policy jsonb;
BEGIN
 IF NEW.rules_version = 2 THEN
  policy := NEW.generation_api_policy_payload::jsonb;
  proof := NEW.generation_selection_payload::jsonb;
  SELECT * INTO STRICT p FROM provider_version WHERE id = NEW.provider_version_id AND provider_id = NEW.provider_id AND channel_type = NEW.channel_type;
  SELECT * INTO STRICT r FROM request_record WHERE record_id = NEW.request_record_id;
  source_policy := CASE WHEN p.config_structure_version = 1 THEN jsonb_build_object('default_api', CASE p.channel_type WHEN 'OPENAI' THEN 'responses' WHEN 'ANTHROPIC' THEN 'messages' WHEN 'GEMINI' THEN 'generate_content' WHEN 'VERTEX_AI' THEN 'generate_content' WHEN 'OPENAI_COMPATIBLE' THEN 'chat_completions' WHEN 'RESPONSES_COMPATIBLE' THEN 'responses' WHEN 'ANTHROPIC_COMPATIBLE' THEN 'messages' WHEN 'GEMINI_COMPATIBLE' THEN 'generate_content' WHEN 'DEEPSEEK' THEN 'chat_completions' WHEN 'CLINEPASS' THEN 'chat_completions' END, 'disabled_apis', '[]'::jsonb) ELSE p.config_json::jsonb -> 'generation_api_policy' END;
  IF NOT COALESCE(
   jsonb_typeof(policy -> 'schema_version') = 'number' AND policy ->> 'schema_version' = '1' AND
   jsonb_typeof(policy -> 'provider_id') = 'number' AND policy ->> 'provider_id' = NEW.provider_id::text AND
   jsonb_typeof(policy -> 'provider_version_id') = 'number' AND policy ->> 'provider_version_id' = NEW.provider_version_id::text AND
   jsonb_typeof(policy -> 'rules_version') = 'number' AND policy ->> 'rules_version' = '2' AND
   policy ->> 'channel_type' = NEW.channel_type AND
   policy -> 'policy' ->> 'default_api' = source_policy ->> 'default_api' AND
   jsonb_typeof(policy -> 'policy' -> 'disabled_apis') = 'array', FALSE) THEN
   RAISE EXCEPTION 'generation policy differs from immutable Provider Version';
  END IF;
  IF EXISTS (SELECT 1 FROM jsonb_array_elements(policy -> 'policy' -> 'disabled_apis') AS d(value) WHERE jsonb_typeof(value) <> 'string')
   OR (SELECT count(*) FROM jsonb_array_elements_text(policy -> 'policy' -> 'disabled_apis')) <> (SELECT count(DISTINCT value) FROM jsonb_array_elements_text(policy -> 'policy' -> 'disabled_apis') AS d(value)) THEN
   RAISE EXCEPTION 'generation policy disabled set is malformed';
  END IF;
  IF EXISTS (SELECT value FROM jsonb_array_elements_text(policy -> 'policy' -> 'disabled_apis') AS d(value) EXCEPT SELECT value FROM jsonb_array_elements_text(source_policy -> 'disabled_apis') AS s(value))
   OR EXISTS (SELECT value FROM jsonb_array_elements_text(source_policy -> 'disabled_apis') AS s(value) EXCEPT SELECT value FROM jsonb_array_elements_text(policy -> 'policy' -> 'disabled_apis') AS d(value))
   OR EXISTS (SELECT 1 FROM jsonb_array_elements_text(policy -> 'policy' -> 'disabled_apis') AS d(value) WHERE value = NEW.api_id)
   OR NOT EXISTS (SELECT 1 FROM request_record_detail WHERE request_record_id = NEW.request_record_id AND evidence_schema_version = 16) THEN
   RAISE EXCEPTION 'generation policy/source/selection is inconsistent';
  END IF;
  IF proof IS NOT NULL AND NOT COALESCE(
   jsonb_typeof(proof -> 'model_id') = 'number' AND proof ->> 'model_id' = NEW.model_id::text AND
   jsonb_typeof(proof -> 'model_version_id') = 'number' AND proof ->> 'model_version_id' = NEW.model_version_id::text AND
   proof ->> 'selected_api' = NEW.api_id AND proof ->> 'selection_reason' = NEW.selection_reason AND
   proof ->> 'downstream_protocol' = r.downstream_protocol AND proof -> 'policy' = policy AND
   (NEW.selection_reason <> 'INSTANCE_DEFAULT' OR NEW.api_id = policy -> 'policy' ->> 'default_api'), FALSE) THEN
   RAISE EXCEPTION 'generation selection differs from frozen policy/request/model';
  END IF;
 END IF;
 RETURN NEW;
END; $$ LANGUAGE plpgsql;
CREATE TRIGGER trg_r103_generation_snapshot_source BEFORE INSERT ON request_channel_api_snapshot
FOR EACH ROW EXECUTE FUNCTION r103_validate_generation_snapshot_source();

CREATE FUNCTION r103_validate_diagnostic_version_shape() RETURNS trigger AS $$
DECLARE version INTEGER; request_uuid TEXT; payload jsonb;
BEGIN
 SELECT d.evidence_schema_version, r.request_id INTO version, request_uuid FROM request_record r LEFT JOIN request_record_detail d ON r.record_id = d.request_record_id WHERE r.record_id = NEW.request_record_id;
 IF (NEW.payload_schema_version = 3 AND version IS DISTINCT FROM 16) OR (NEW.payload_schema_version = 2 AND version IS NOT NULL AND version <> 15) THEN
  RAISE EXCEPTION 'diagnostic version differs from evidence version';
 END IF;
 IF NEW.payload_schema_version = 3 THEN
  payload := NEW.timeline_payload::jsonb;
  IF NOT COALESCE(payload ->> 'schema_version' = '3' AND jsonb_typeof(payload -> 'schema_version') = 'number' AND payload ->> 'request_id' = request_uuid AND jsonb_typeof(payload -> 'events') = 'array', FALSE) THEN
   RAISE EXCEPTION 'current diagnostic schema/request/event shape is invalid';
  END IF;
  IF jsonb_array_length(payload -> 'events') > 128 OR EXISTS (SELECT 1 FROM jsonb_array_elements(payload -> 'events') AS e(value) WHERE NOT COALESCE(value ->> 'event_schema_version' = '5' AND jsonb_typeof(value -> 'event_schema_version') = 'number' AND value ->> 'request_id' = request_uuid, FALSE)) THEN
   RAISE EXCEPTION 'current diagnostic event schema/identity/count is invalid';
  END IF;
 END IF;
 RETURN NEW;
END; $$ LANGUAGE plpgsql;
CREATE TRIGGER trg_r103_diagnostic_version_shape BEFORE INSERT ON request_diagnostic
FOR EACH ROW EXECUTE FUNCTION r103_validate_diagnostic_version_shape();

-- Preserve initially-deferred ownership semantics for the rest of this transaction.
SET CONSTRAINTS ALL DEFERRED;

-- Preserve projection rows and all unrelated checks/FKs/indexes.
ALTER TABLE cost_analysis_request_projection DROP CONSTRAINT cost_analysis_request_projection_channel_type_check;
ALTER TABLE cost_analysis_request_projection ADD CONSTRAINT r103_cost_analysis_channel_type_check
CHECK (channel_type IS NULL OR channel_type IN ('OPENAI', 'ANTHROPIC', 'GEMINI', 'VERTEX_AI', 'OPENAI_COMPATIBLE', 'RESPONSES_COMPATIBLE', 'ANTHROPIC_COMPATIBLE', 'GEMINI_COMPATIBLE', 'DEEPSEEK', 'CLINEPASS'));
