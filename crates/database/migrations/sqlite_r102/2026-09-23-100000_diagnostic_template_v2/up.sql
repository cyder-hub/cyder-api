-- Preserve immutable V1 facts while allowing the V2 diagnostic templates.
CREATE TABLE request_diagnostic_context_replacement (
    request_record_id INTEGER PRIMARY KEY,
    schema_version INTEGER NOT NULL CHECK (schema_version = 1),
    source TEXT NOT NULL CHECK (source = 'ADMIN_DIAGNOSTIC'),
    entry_kind TEXT NOT NULL CHECK (entry_kind IN ('MODEL_QUICK','ALL_MODELS','CREDENTIAL_QUICK','ALL_CREDENTIALS','MODEL_ADVANCED')),
    case_id TEXT NOT NULL CHECK (case_id IN ('CONVERSATION_TEXT_NON_STREAMING','CONVERSATION_TEXT_STREAMING','CONVERSATION_TOOL_NON_STREAMING','CONVERSATION_TOOL_STREAMING','CONVERSATION_MULTI_TURN','CONVERSATION_VISION','CONVERSATION_REASONING','EMBEDDING_BASIC','RERANK_BASIC','COUNT_TOKENS_BASIC','IMAGE_GENERATION','IMAGE_EDIT','CONVERSATION_IMAGE_OUTPUT','HOSTED_IMAGE_TOOL')),
    template_version INTEGER NOT NULL CHECK (template_version IN (1, 2)),
    step_ordinal INTEGER NOT NULL CHECK (step_ordinal BETWEEN 1 AND 2),
    provider_id INTEGER NOT NULL,
    provider_version_id INTEGER NOT NULL,
    model_id INTEGER NOT NULL,
    model_version_id INTEGER NOT NULL,
    channel_type TEXT NOT NULL,
    api_id TEXT NOT NULL CHECK (length(api_id) BETWEEN 1 AND 64),
    request_contract TEXT NOT NULL,
    operation TEXT NOT NULL CHECK (operation IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS')),
    is_stream BOOLEAN NOT NULL,
    provider_credential_id INTEGER NOT NULL,
    credential_form TEXT NOT NULL CHECK (credential_form IN ('API_KEY','VERTEX_SERVICE_ACCOUNT')),
    context_payload TEXT NOT NULL CHECK (
        length(CAST(context_payload AS BLOB)) <= 8192 AND json_valid(context_payload) AND
        json_extract(context_payload, '$.schema_version') = schema_version AND
        json_extract(context_payload, '$.entry_kind') = entry_kind AND
        json_extract(context_payload, '$.case_id') = case_id AND
        json_extract(context_payload, '$.template_version') = template_version AND
        json_extract(context_payload, '$.step_ordinal') = step_ordinal AND
        json_extract(context_payload, '$.selection.identity.provider_id') = provider_id AND
        json_extract(context_payload, '$.selection.identity.provider_version_id') = provider_version_id AND
        json_extract(context_payload, '$.selection.identity.model_id') = model_id AND
        json_extract(context_payload, '$.selection.identity.model_version_id') = model_version_id AND
        json_extract(context_payload, '$.selection.identity.api.channel_type') = channel_type AND
        json_extract(context_payload, '$.selection.identity.api.api_id') = api_id AND
        json_extract(context_payload, '$.selection.identity.request_contract') = request_contract AND
        json_extract(context_payload, '$.selection.operation') = operation AND
        json_type(context_payload, '$.selection.is_stream') IN ('true','false') AND
        json_extract(context_payload, '$.selection.is_stream') = is_stream AND
        json_extract(context_payload, '$.selection.credential_id') = provider_credential_id
    ),
    context_sha256 BLOB NOT NULL CHECK (length(context_sha256) = 32),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    FOREIGN KEY (provider_id,provider_version_id,channel_type) REFERENCES provider_version(provider_id,id,channel_type),
    FOREIGN KEY (model_id,model_version_id) REFERENCES model_version(model_id,id),
    FOREIGN KEY (provider_id,provider_credential_id,credential_form) REFERENCES provider_credential(provider_id,id,credential_form)
);

INSERT INTO request_diagnostic_context_replacement SELECT * FROM request_diagnostic_context;
DROP TRIGGER IF EXISTS trg_request_diagnostic_context_matches_record;
DROP TRIGGER IF EXISTS trg_request_channel_snapshot_matches_record;
DROP TRIGGER IF EXISTS trg_request_diagnostic_component_matches_context;
DROP TRIGGER IF EXISTS trg_immutable_request_diagnostic_context_update;
DROP TABLE request_diagnostic_context;
ALTER TABLE request_diagnostic_context_replacement RENAME TO request_diagnostic_context;

CREATE TRIGGER trg_request_diagnostic_context_matches_record BEFORE INSERT ON request_diagnostic_context
WHEN NOT EXISTS (
    SELECT 1 FROM request_record AS r
    WHERE r.record_id = NEW.request_record_id
      AND json_extract(NEW.context_payload, '$.request_id') = r.request_id
      AND NEW.operation = r.operation
      AND NOT EXISTS (
          SELECT 1 FROM request_channel_api_snapshot AS c
          WHERE c.request_record_id = r.record_id
            AND c.selection_reason <> 'ADMIN_DIAGNOSTIC'
      )
)
BEGIN SELECT RAISE(ABORT, 'diagnostic context does not match immutable request record'); END;

DROP TRIGGER IF EXISTS trg_request_channel_snapshot_matches_record;
CREATE TRIGGER trg_request_channel_snapshot_matches_record BEFORE INSERT ON request_channel_api_snapshot
WHEN NOT EXISTS (SELECT 1 FROM request_record AS r
        WHERE r.record_id = NEW.request_record_id
          AND (NEW.patch_snapshot_payload IS NULL OR (
              json_type(NEW.patch_snapshot_payload, '$.provider_id') = 'integer' AND
              json_extract(NEW.patch_snapshot_payload, '$.provider_id') = NEW.provider_id AND
              json_extract(NEW.patch_snapshot_payload, '$.request_contract') = NEW.request_contract AND
              json_type(NEW.patch_snapshot_payload, '$.executable') IN ('true', 'false') AND
              json_type(NEW.patch_snapshot_payload, '$.has_conflicts') IN ('true', 'false') AND
              (json_extract(NEW.patch_snapshot_payload, '$.executable') = 0 OR
               json_extract(NEW.patch_snapshot_payload, '$.has_conflicts') = 0)))
          AND (NEW.selection_reason <> 'PROTOCOL_MATCH' OR r.downstream_protocol = CASE NEW.request_contract WHEN 'RESPONSES' THEN 'RESPONSES' WHEN 'ANTHROPIC_MESSAGES' THEN 'ANTHROPIC' WHEN 'GEMINI_GENERATE_CONTENT' THEN 'GEMINI' WHEN 'GEMINI_COUNT_TOKENS' THEN 'GEMINI' ELSE 'OPENAI' END)
          AND ((NEW.selection_reason = 'ADMIN_DIAGNOSTIC' AND EXISTS (
                SELECT 1 FROM request_diagnostic_context AS d
                WHERE d.request_record_id = NEW.request_record_id
                  AND d.provider_id = NEW.provider_id
                  AND d.provider_version_id = NEW.provider_version_id
                  AND d.channel_type = NEW.channel_type
                  AND d.api_id = NEW.api_id
                  AND d.request_contract = NEW.request_contract
                  AND d.provider_credential_id = NEW.provider_credential_id
                  AND d.credential_form = NEW.credential_form
              )) OR (NEW.selection_reason <> 'ADMIN_DIAGNOSTIC' AND NOT EXISTS (
                SELECT 1 FROM request_diagnostic_context AS d WHERE d.request_record_id = NEW.request_record_id
              ))))
BEGIN SELECT RAISE(ABORT, 'channel API snapshot does not match immutable request record'); END;

CREATE TRIGGER trg_request_diagnostic_component_matches_context BEFORE INSERT ON request_execution_component
WHEN NEW.component_role = 'PRIMARY' AND EXISTS (
    SELECT 1 FROM request_diagnostic_context AS d
    WHERE d.request_record_id = NEW.request_record_id
      AND (d.provider_id <> NEW.provider_id OR d.provider_version_id <> NEW.provider_version_id OR
           d.model_id <> NEW.model_id OR d.model_version_id <> NEW.model_version_id)
)
BEGIN SELECT RAISE(ABORT, 'diagnostic primary component does not match context'); END;

CREATE TRIGGER trg_immutable_request_diagnostic_context_update BEFORE UPDATE ON request_diagnostic_context
BEGIN SELECT RAISE(ABORT, 'request_diagnostic_context is immutable'); END;
