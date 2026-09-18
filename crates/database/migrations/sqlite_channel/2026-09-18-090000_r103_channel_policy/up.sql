-- R10.3 ordered increment. Existing JSON/digests/financial facts are copied unchanged.

CREATE TEMP TABLE _r103_preserve_provider_version AS SELECT * FROM provider_version;

DROP TABLE provider_version;

CREATE TABLE provider_version (
    id INTEGER PRIMARY KEY CHECK (typeof(id) = 'integer' AND id > 0),
    provider_id INTEGER NOT NULL CHECK (typeof(provider_id) = 'integer' AND provider_id > 0),
    version_no INTEGER NOT NULL CHECK (typeof(version_no) = 'integer' AND version_no > 0),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    is_enabled BOOLEAN NOT NULL CHECK (typeof(is_enabled) = 'integer' AND is_enabled IN (0, 1)),
    credential_selection_mode TEXT NOT NULL CHECK (credential_selection_mode IN ('QUEUE', 'RANDOM')),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    channel_type TEXT NOT NULL CHECK (channel_type IN ('OPENAI', 'ANTHROPIC', 'GEMINI', 'VERTEX_AI', 'OPENAI_COMPATIBLE', 'RESPONSES_COMPATIBLE', 'ANTHROPIC_COMPATIBLE', 'GEMINI_COMPATIBLE', 'DEEPSEEK', 'CLINEPASS')),
    config_structure_version INTEGER NOT NULL CHECK (typeof(config_structure_version) = 'integer' AND config_structure_version IN (1, 2)),
    config_json TEXT NOT NULL CHECK (length(CAST(config_json AS BLOB)) <= 8192 AND CASE WHEN json_valid(config_json) THEN json_type(config_json) = 'object' ELSE 0 END),
    UNIQUE (provider_id, version_no),
    UNIQUE (provider_id, id),
    FOREIGN KEY (provider_id) REFERENCES provider(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    UNIQUE (provider_id, id, channel_type),
    CHECK (channel_type NOT IN ('DEEPSEEK', 'CLINEPASS') OR config_structure_version = 2),
    CHECK (config_structure_version <> 2 OR json_type(config_json, '$.generation_api_policy') IS 'object')
);

INSERT INTO provider_version (id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) SELECT id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json FROM _r103_preserve_provider_version;

DROP TABLE _r103_preserve_provider_version;

CREATE TRIGGER trg_immutable_provider_version_update BEFORE UPDATE ON provider_version
BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;

CREATE TRIGGER trg_immutable_provider_version_delete BEFORE DELETE ON provider_version
BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;

CREATE TEMP TABLE _r103_preserve_request_channel_api_snapshot AS SELECT * FROM request_channel_api_snapshot;

DROP TABLE request_channel_api_snapshot;

CREATE TABLE request_channel_api_snapshot (
    request_record_id INTEGER NOT NULL CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0) PRIMARY KEY,
    provider_id INTEGER NOT NULL CHECK (typeof(provider_id) = 'integer' AND provider_id > 0),
    provider_version_id INTEGER NOT NULL CHECK (typeof(provider_version_id) = 'integer' AND provider_version_id > 0),
    model_id INTEGER NOT NULL CHECK (typeof(model_id) = 'integer' AND model_id > 0),
    model_version_id INTEGER NOT NULL CHECK (typeof(model_version_id) = 'integer' AND model_version_id > 0),
    channel_type TEXT NOT NULL CHECK (channel_type IN ('OPENAI', 'ANTHROPIC', 'GEMINI', 'VERTEX_AI', 'OPENAI_COMPATIBLE', 'RESPONSES_COMPATIBLE', 'ANTHROPIC_COMPATIBLE', 'GEMINI_COMPATIBLE', 'DEEPSEEK', 'CLINEPASS')),
    api_id TEXT NOT NULL,
    request_contract TEXT NOT NULL,
    rules_version INTEGER NOT NULL CHECK (typeof(rules_version) = 'integer' AND rules_version IN (1, 2)),
    selection_reason TEXT NOT NULL CHECK (selection_reason IN ('ONLY_LEGAL_API', 'LOWEST_LOSS', 'PROTOCOL_MATCH', 'CHANNEL_DEFAULT', 'INSTANCE_DEFAULT', 'REMAINING_LOWEST_LOSS', 'REMAINING_PRIORITY')),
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
    generation_api_policy_schema_version INTEGER CHECK (generation_api_policy_schema_version IS NULL OR (typeof(generation_api_policy_schema_version) = 'integer' AND generation_api_policy_schema_version = 1)),
    generation_api_policy_payload TEXT CHECK (generation_api_policy_payload IS NULL OR (length(CAST(generation_api_policy_payload AS BLOB)) <= 4096 AND CASE WHEN json_valid(generation_api_policy_payload) THEN json_type(generation_api_policy_payload) = 'object' ELSE 0 END)),
    generation_api_policy_sha256 BLOB CHECK (generation_api_policy_sha256 IS NULL OR (typeof(generation_api_policy_sha256) = 'blob' AND length(generation_api_policy_sha256) = 32)),
    generation_selection_schema_version INTEGER CHECK (generation_selection_schema_version IS NULL OR (typeof(generation_selection_schema_version) = 'integer' AND generation_selection_schema_version = 1)),
    generation_selection_payload TEXT CHECK (generation_selection_payload IS NULL OR (length(CAST(generation_selection_payload AS BLOB)) <= 4096 AND CASE WHEN json_valid(generation_selection_payload) THEN json_type(generation_selection_payload) = 'object' ELSE 0 END)),
    generation_selection_sha256 BLOB CHECK (generation_selection_sha256 IS NULL OR (typeof(generation_selection_sha256) = 'blob' AND length(generation_selection_sha256) = 32)),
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
        (channel_type = 'GEMINI_COMPATIBLE' AND api_id = 'count_tokens' AND request_contract = 'GEMINI_COUNT_TOKENS') OR
        (channel_type = 'DEEPSEEK' AND api_id = 'chat_completions' AND request_contract = 'CHAT_COMPLETIONS') OR
        (channel_type = 'DEEPSEEK' AND api_id = 'responses' AND request_contract = 'RESPONSES') OR
        (channel_type = 'DEEPSEEK' AND api_id = 'messages' AND request_contract = 'ANTHROPIC_MESSAGES') OR
        (channel_type = 'CLINEPASS' AND api_id = 'chat_completions' AND request_contract = 'CHAT_COMPLETIONS')),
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
    CHECK (actual_upstream_url IS NULL OR actual_upstream_url_original_bytes >= length(CAST(actual_upstream_url AS BLOB))),
    CHECK ((generation_api_policy_schema_version IS NULL) = (generation_api_policy_payload IS NULL)),
    CHECK ((generation_api_policy_schema_version IS NULL) = (generation_api_policy_sha256 IS NULL)),
    CHECK ((generation_selection_schema_version IS NULL) = (generation_selection_payload IS NULL)),
    CHECK ((generation_selection_schema_version IS NULL) = (generation_selection_sha256 IS NULL)),
    CHECK (rules_version <> 1 OR (channel_type NOT IN ('DEEPSEEK', 'CLINEPASS') AND generation_api_policy_schema_version IS NULL AND generation_selection_schema_version IS NULL AND selection_reason IN ('ONLY_LEGAL_API', 'LOWEST_LOSS', 'PROTOCOL_MATCH', 'CHANNEL_DEFAULT'))),
    CHECK (rules_version <> 2 OR (generation_api_policy_schema_version IS NOT NULL AND ((request_contract IN ('CHAT_COMPLETIONS', 'RESPONSES', 'ANTHROPIC_MESSAGES', 'GEMINI_GENERATE_CONTENT') AND generation_selection_schema_version IS NOT NULL AND selection_reason IN ('PROTOCOL_MATCH', 'INSTANCE_DEFAULT', 'REMAINING_LOWEST_LOSS', 'REMAINING_PRIORITY')) OR (request_contract NOT IN ('CHAT_COMPLETIONS', 'RESPONSES', 'ANTHROPIC_MESSAGES', 'GEMINI_GENERATE_CONTENT') AND generation_selection_schema_version IS NULL AND selection_reason = 'ONLY_LEGAL_API'))))
);

INSERT INTO request_channel_api_snapshot (request_record_id,provider_id,provider_version_id,model_id,model_version_id,channel_type,api_id,request_contract,rules_version,selection_reason,provider_credential_id,credential_form,credential_key_prefix,credential_key_last4,patch_snapshot_schema_version,patch_snapshot_payload,patch_snapshot_sha256,actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes) SELECT request_record_id,provider_id,provider_version_id,model_id,model_version_id,channel_type,api_id,request_contract,rules_version,selection_reason,provider_credential_id,credential_form,credential_key_prefix,credential_key_last4,patch_snapshot_schema_version,patch_snapshot_payload,patch_snapshot_sha256,actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes FROM _r103_preserve_request_channel_api_snapshot;

DROP TABLE _r103_preserve_request_channel_api_snapshot;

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

CREATE TEMP TABLE _r103_preserve_request_record_detail AS SELECT * FROM request_record_detail;

DROP TABLE request_record_detail;

CREATE TABLE request_record_detail (
    request_record_id INTEGER PRIMARY KEY CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    evidence_schema_version INTEGER NOT NULL CHECK (typeof(evidence_schema_version) = 'integer' AND evidence_schema_version IN (15, 16)),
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

INSERT INTO request_record_detail (request_record_id,evidence_schema_version,evidence_content_sha256,client_ip,downstream_route_id,base_requested_model_name,resolved_patch_suffix,upstream_outcome,actual_response_mode,upstream_http_status,downstream_http_status,error_http_status,timeout_phase,retry_after_seconds,error_summary,error_summary_truncated,error_summary_original_bytes,upstream_request_sent_at,upstream_response_headers_after_ms,upstream_first_body_chunk_after_ms,max_upstream_response_idle_ms) SELECT request_record_id,evidence_schema_version,evidence_content_sha256,client_ip,downstream_route_id,base_requested_model_name,resolved_patch_suffix,upstream_outcome,actual_response_mode,upstream_http_status,downstream_http_status,error_http_status,timeout_phase,retry_after_seconds,error_summary,error_summary_truncated,error_summary_original_bytes,upstream_request_sent_at,upstream_response_headers_after_ms,upstream_first_body_chunk_after_ms,max_upstream_response_idle_ms FROM _r103_preserve_request_record_detail;

DROP TABLE _r103_preserve_request_record_detail;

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

CREATE TRIGGER trg_immutable_request_detail_update BEFORE UPDATE ON request_record_detail
BEGIN SELECT RAISE(ABORT, 'request_record_detail is immutable'); END;

CREATE TRIGGER trg_immutable_request_detail_delete BEFORE DELETE ON request_record_detail
BEGIN SELECT RAISE(ABORT, 'request_record_detail is immutable'); END;

CREATE TEMP TABLE _r103_preserve_request_diagnostic AS SELECT * FROM request_diagnostic;

DROP TABLE request_diagnostic;

CREATE TABLE request_diagnostic (
    request_record_id INTEGER PRIMARY KEY CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    payload_schema_version INTEGER NOT NULL CHECK (typeof(payload_schema_version) = 'integer' AND payload_schema_version IN (2, 3)),
    timeline_payload TEXT NOT NULL CHECK (length(CAST(timeline_payload AS BLOB)) <= 262144),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

INSERT INTO request_diagnostic (request_record_id,payload_schema_version,timeline_payload) SELECT request_record_id,payload_schema_version,timeline_payload FROM _r103_preserve_request_diagnostic;

DROP TABLE _r103_preserve_request_diagnostic;

CREATE TRIGGER trg_immutable_diagnostic_update BEFORE UPDATE ON request_diagnostic
BEGIN SELECT RAISE(ABORT, 'request_diagnostic is immutable'); END;

CREATE TRIGGER trg_immutable_diagnostic_delete BEFORE DELETE ON request_diagnostic
BEGIN SELECT RAISE(ABORT, 'request_diagnostic is immutable'); END;

-- Config V2 is a closed set policy: order does not confer precedence.
CREATE TRIGGER trg_r103_provider_generation_policy BEFORE INSERT ON provider_version
WHEN NEW.config_structure_version = 2 AND NOT EXISTS (
 SELECT 1 WHERE
 json_type(NEW.config_json, '$.generation_api_policy.default_api') = 'text' AND
 json_type(NEW.config_json, '$.generation_api_policy.disabled_apis') = 'array' AND
 json_extract(NEW.config_json, '$.generation_api_policy.default_api') IN (SELECT value FROM json_each(CASE NEW.channel_type WHEN 'OPENAI' THEN '["responses","chat_completions"]' WHEN 'ANTHROPIC' THEN '["messages"]' WHEN 'GEMINI' THEN '["generate_content","openai_chat"]' WHEN 'VERTEX_AI' THEN '["generate_content"]' WHEN 'OPENAI_COMPATIBLE' THEN '["chat_completions"]' WHEN 'RESPONSES_COMPATIBLE' THEN '["responses"]' WHEN 'ANTHROPIC_COMPATIBLE' THEN '["messages"]' WHEN 'GEMINI_COMPATIBLE' THEN '["generate_content"]' WHEN 'DEEPSEEK' THEN '["chat_completions","responses","messages"]' WHEN 'CLINEPASS' THEN '["chat_completions"]' END)) AND
 NOT EXISTS (SELECT 1 FROM json_each(NEW.config_json, '$.generation_api_policy.disabled_apis') WHERE type <> 'text' OR value NOT IN (SELECT value FROM json_each(CASE NEW.channel_type WHEN 'OPENAI' THEN '["responses","chat_completions"]' WHEN 'ANTHROPIC' THEN '["messages"]' WHEN 'GEMINI' THEN '["generate_content","openai_chat"]' WHEN 'VERTEX_AI' THEN '["generate_content"]' WHEN 'OPENAI_COMPATIBLE' THEN '["chat_completions"]' WHEN 'RESPONSES_COMPATIBLE' THEN '["responses"]' WHEN 'ANTHROPIC_COMPATIBLE' THEN '["messages"]' WHEN 'GEMINI_COMPATIBLE' THEN '["generate_content"]' WHEN 'DEEPSEEK' THEN '["chat_completions","responses","messages"]' WHEN 'CLINEPASS' THEN '["chat_completions"]' END))) AND
 NOT EXISTS (SELECT 1 FROM json_each(NEW.config_json, '$.generation_api_policy.disabled_apis') WHERE value = json_extract(NEW.config_json, '$.generation_api_policy.default_api')) AND
 (SELECT count(*) FROM json_each(NEW.config_json, '$.generation_api_policy.disabled_apis')) = (SELECT count(DISTINCT value) FROM json_each(NEW.config_json, '$.generation_api_policy.disabled_apis'))
) BEGIN SELECT RAISE(ABORT, 'invalid generation API policy for Provider Version'); END;

CREATE TRIGGER trg_r103_generation_snapshot_source BEFORE INSERT ON request_channel_api_snapshot
WHEN NEW.rules_version = 2 AND NOT EXISTS (SELECT 1 FROM provider_version p JOIN request_record r ON r.record_id = NEW.request_record_id WHERE p.id = NEW.provider_version_id AND p.provider_id = NEW.provider_id AND p.channel_type = NEW.channel_type AND
 json_type(NEW.generation_api_policy_payload, '$.schema_version') = 'integer' AND
 json_extract(NEW.generation_api_policy_payload, '$.schema_version') = 1 AND
 json_type(NEW.generation_api_policy_payload, '$.provider_id') = 'integer' AND
 json_extract(NEW.generation_api_policy_payload, '$.provider_id') = NEW.provider_id AND
 json_type(NEW.generation_api_policy_payload, '$.provider_version_id') = 'integer' AND
 json_extract(NEW.generation_api_policy_payload, '$.provider_version_id') = NEW.provider_version_id AND
 json_type(NEW.generation_api_policy_payload, '$.rules_version') = 'integer' AND
 json_extract(NEW.generation_api_policy_payload, '$.rules_version') = 2 AND
 json_extract(NEW.generation_api_policy_payload, '$.channel_type') = NEW.channel_type AND
 json_type(NEW.generation_api_policy_payload, '$.policy.default_api') = 'text' AND
 json_type(NEW.generation_api_policy_payload, '$.policy.disabled_apis') = 'array' AND
 NOT EXISTS (SELECT 1 FROM json_each(NEW.generation_api_policy_payload, '$.policy.disabled_apis') WHERE type <> 'text') AND
 (SELECT count(*) FROM json_each(NEW.generation_api_policy_payload, '$.policy.disabled_apis')) = (SELECT count(DISTINCT value) FROM json_each(NEW.generation_api_policy_payload, '$.policy.disabled_apis')) AND
 (p.config_structure_version = 1 AND json_extract(NEW.generation_api_policy_payload, '$.policy.default_api') = CASE p.channel_type WHEN 'OPENAI' THEN 'responses' WHEN 'ANTHROPIC' THEN 'messages' WHEN 'GEMINI' THEN 'generate_content' WHEN 'VERTEX_AI' THEN 'generate_content' WHEN 'OPENAI_COMPATIBLE' THEN 'chat_completions' WHEN 'RESPONSES_COMPATIBLE' THEN 'responses' WHEN 'ANTHROPIC_COMPATIBLE' THEN 'messages' WHEN 'GEMINI_COMPATIBLE' THEN 'generate_content' WHEN 'DEEPSEEK' THEN 'chat_completions' WHEN 'CLINEPASS' THEN 'chat_completions' END AND json_array_length(NEW.generation_api_policy_payload, '$.policy.disabled_apis') = 0 OR p.config_structure_version = 2 AND json_extract(NEW.generation_api_policy_payload, '$.policy.default_api') = json_extract(p.config_json, '$.generation_api_policy.default_api') AND NOT EXISTS (SELECT value FROM json_each(NEW.generation_api_policy_payload, '$.policy.disabled_apis') EXCEPT SELECT value FROM json_each(p.config_json, '$.generation_api_policy.disabled_apis')) AND NOT EXISTS (SELECT value FROM json_each(p.config_json, '$.generation_api_policy.disabled_apis') EXCEPT SELECT value FROM json_each(NEW.generation_api_policy_payload, '$.policy.disabled_apis'))) AND
 NOT EXISTS (SELECT 1 FROM json_each(NEW.generation_api_policy_payload, '$.policy.disabled_apis') WHERE value = NEW.api_id) AND
 EXISTS (SELECT 1 FROM request_record_detail d WHERE d.request_record_id = NEW.request_record_id AND d.evidence_schema_version = 16) AND
 (NEW.generation_selection_payload IS NULL OR (json_type(NEW.generation_selection_payload, '$.model_id') = 'integer' AND json_extract(NEW.generation_selection_payload, '$.model_id') = NEW.model_id AND json_type(NEW.generation_selection_payload, '$.model_version_id') = 'integer' AND json_extract(NEW.generation_selection_payload, '$.model_version_id') = NEW.model_version_id AND json_extract(NEW.generation_selection_payload, '$.selected_api') = NEW.api_id AND json_extract(NEW.generation_selection_payload, '$.selection_reason') = NEW.selection_reason AND json_extract(NEW.generation_selection_payload, '$.downstream_protocol') = r.downstream_protocol AND json_extract(NEW.generation_selection_payload, '$.policy') = json(NEW.generation_api_policy_payload) AND (NEW.selection_reason <> 'INSTANCE_DEFAULT' OR NEW.api_id = json_extract(NEW.generation_api_policy_payload, '$.policy.default_api')))))
BEGIN SELECT RAISE(ABORT, 'generation snapshot differs from frozen request/Provider Version'); END;

-- Version association is checked after the writer's request/detail insert.
CREATE TRIGGER trg_r103_diagnostic_version BEFORE INSERT ON request_diagnostic
WHEN (NEW.payload_schema_version = 3 AND NOT EXISTS (SELECT 1 FROM request_record_detail d WHERE d.request_record_id = NEW.request_record_id AND d.evidence_schema_version = 16)) OR
 (NEW.payload_schema_version = 2 AND EXISTS (SELECT 1 FROM request_record_detail d WHERE d.request_record_id = NEW.request_record_id AND d.evidence_schema_version <> 15))
BEGIN SELECT RAISE(ABORT, 'diagnostic version differs from evidence version'); END;
CREATE TRIGGER trg_r103_diagnostic_current_shape BEFORE INSERT ON request_diagnostic
WHEN NEW.payload_schema_version = 3 AND NOT EXISTS (
 SELECT 1 FROM request_record r WHERE r.record_id = NEW.request_record_id AND
 CASE WHEN json_valid(NEW.timeline_payload) THEN
  json_type(NEW.timeline_payload, '$.schema_version') = 'integer' AND json_extract(NEW.timeline_payload, '$.schema_version') = 3 AND
  json_extract(NEW.timeline_payload, '$.request_id') = r.request_id AND json_type(NEW.timeline_payload, '$.events') = 'array' AND
  json_array_length(NEW.timeline_payload, '$.events') <= 128 AND
  NOT EXISTS (SELECT 1 FROM json_each(NEW.timeline_payload, '$.events') e WHERE
    json_type(e.value, '$.event_schema_version') IS NOT 'integer' OR json_extract(e.value, '$.event_schema_version') <> 5 OR
    json_extract(e.value, '$.request_id') IS NOT r.request_id)
 ELSE 0 END
) BEGIN SELECT RAISE(ABORT, 'current diagnostic schema/request/event shape is invalid'); END;

-- Expand only the channel constraint; keep existing projection and measure bytes.
CREATE TEMP TABLE _r103_preserve_cost_analysis_request_projection AS SELECT * FROM cost_analysis_request_projection;
DROP TABLE cost_analysis_request_projection;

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
    channel_type TEXT CHECK (channel_type IS NULL OR channel_type IN ('OPENAI', 'ANTHROPIC', 'GEMINI', 'VERTEX_AI', 'OPENAI_COMPATIBLE', 'RESPONSES_COMPATIBLE', 'ANTHROPIC_COMPATIBLE', 'GEMINI_COMPATIBLE', 'DEEPSEEK', 'CLINEPASS')),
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

INSERT INTO cost_analysis_request_projection SELECT * FROM _r103_preserve_cost_analysis_request_projection;
DROP TABLE _r103_preserve_cost_analysis_request_projection;
