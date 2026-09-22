CREATE TABLE request_diagnostic_context (
    request_record_id BIGINT PRIMARY KEY,
    schema_version BIGINT NOT NULL CHECK (schema_version = 1),
    source TEXT NOT NULL CHECK (source = 'ADMIN_DIAGNOSTIC'),
    entry_kind TEXT NOT NULL CHECK (entry_kind IN ('MODEL_QUICK','ALL_MODELS','CREDENTIAL_QUICK','ALL_CREDENTIALS','MODEL_ADVANCED')),
    case_id TEXT NOT NULL CHECK (case_id IN ('CONVERSATION_TEXT_NON_STREAMING','CONVERSATION_TEXT_STREAMING','CONVERSATION_TOOL_NON_STREAMING','CONVERSATION_TOOL_STREAMING','CONVERSATION_MULTI_TURN','CONVERSATION_VISION','CONVERSATION_REASONING','EMBEDDING_BASIC','RERANK_BASIC','COUNT_TOKENS_BASIC','IMAGE_GENERATION','IMAGE_EDIT','CONVERSATION_IMAGE_OUTPUT','HOSTED_IMAGE_TOOL')),
    template_version BIGINT NOT NULL CHECK (template_version = 1),
    step_ordinal BIGINT NOT NULL CHECK (step_ordinal BETWEEN 1 AND 2),
    provider_id BIGINT NOT NULL,
    provider_version_id BIGINT NOT NULL,
    model_id BIGINT NOT NULL,
    model_version_id BIGINT NOT NULL,
    channel_type TEXT NOT NULL,
    api_id TEXT NOT NULL CHECK (char_length(api_id) BETWEEN 1 AND 64),
    request_contract TEXT NOT NULL,
    operation TEXT NOT NULL CHECK (operation IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS')),
    is_stream BOOLEAN NOT NULL,
    provider_credential_id BIGINT NOT NULL,
    credential_form TEXT NOT NULL CHECK (credential_form IN ('API_KEY','VERTEX_SERVICE_ACCOUNT')),
    context_payload TEXT NOT NULL CHECK (
        octet_length(context_payload) <= 8192 AND
        (context_payload::jsonb ->> 'schema_version')::bigint = schema_version AND
        context_payload::jsonb ->> 'entry_kind' = entry_kind AND
        context_payload::jsonb ->> 'case_id' = case_id AND
        (context_payload::jsonb ->> 'template_version')::bigint = template_version AND
        (context_payload::jsonb ->> 'step_ordinal')::bigint = step_ordinal AND
        (context_payload::jsonb #>> '{selection,identity,provider_id}')::bigint = provider_id AND
        (context_payload::jsonb #>> '{selection,identity,provider_version_id}')::bigint = provider_version_id AND
        (context_payload::jsonb #>> '{selection,identity,model_id}')::bigint = model_id AND
        (context_payload::jsonb #>> '{selection,identity,model_version_id}')::bigint = model_version_id AND
        context_payload::jsonb #>> '{selection,identity,api,channel_type}' = channel_type AND
        context_payload::jsonb #>> '{selection,identity,api,api_id}' = api_id AND
        context_payload::jsonb #>> '{selection,identity,request_contract}' = request_contract AND
        context_payload::jsonb #>> '{selection,operation}' = operation AND
        jsonb_typeof(context_payload::jsonb #> '{selection,is_stream}') = 'boolean' AND
        (context_payload::jsonb #>> '{selection,is_stream}')::boolean = is_stream AND
        (context_payload::jsonb #>> '{selection,credential_id}')::bigint = provider_credential_id
    ),
    context_sha256 BYTEA NOT NULL CHECK (octet_length(context_sha256) = 32),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    FOREIGN KEY (provider_id,provider_version_id,channel_type) REFERENCES provider_version(provider_id,id,channel_type),
    FOREIGN KEY (model_id,model_version_id) REFERENCES model_version(model_id,id),
    FOREIGN KEY (provider_id,provider_credential_id,credential_form) REFERENCES provider_credential(provider_id,id,credential_form)
);

CREATE FUNCTION r109_diagnostic_context_matches_record() RETURNS trigger AS $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM request_record AS r
        WHERE r.record_id = NEW.request_record_id
          AND NEW.context_payload::jsonb ->> 'request_id' = r.request_id
          AND NEW.operation = r.operation
          AND NOT EXISTS (
              SELECT 1 FROM request_channel_api_snapshot AS c
              WHERE c.request_record_id = r.record_id
                AND c.selection_reason <> 'ADMIN_DIAGNOSTIC'
          )
    ) THEN
        RAISE EXCEPTION 'diagnostic context does not match immutable request record';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_request_diagnostic_context_matches_record
BEFORE INSERT ON request_diagnostic_context
FOR EACH ROW EXECUTE FUNCTION r109_diagnostic_context_matches_record();

CREATE OR REPLACE FUNCTION r10407_channel_snapshot_matches_record() RETURNS trigger AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM request_record AS r
        WHERE r.record_id = NEW.request_record_id
          AND (NEW.patch_snapshot_payload IS NULL OR (
              jsonb_typeof(NEW.patch_snapshot_payload::jsonb -> 'provider_id') = 'number' AND
              (NEW.patch_snapshot_payload::jsonb ->> 'provider_id')::bigint = NEW.provider_id AND
              NEW.patch_snapshot_payload::jsonb ->> 'request_contract' = NEW.request_contract AND
              jsonb_typeof(NEW.patch_snapshot_payload::jsonb -> 'executable') = 'boolean' AND
              jsonb_typeof(NEW.patch_snapshot_payload::jsonb -> 'has_conflicts') = 'boolean' AND
              (NEW.patch_snapshot_payload::jsonb ->> 'executable' = 'false' OR
               NEW.patch_snapshot_payload::jsonb ->> 'has_conflicts' = 'false')))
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
              )))) THEN
        RAISE EXCEPTION 'channel API snapshot does not match immutable request record';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE FUNCTION r109_diagnostic_component_matches_context() RETURNS trigger AS $$
BEGIN
    IF NEW.component_role = 'PRIMARY' AND EXISTS (
        SELECT 1 FROM request_diagnostic_context AS d
        WHERE d.request_record_id = NEW.request_record_id
          AND (d.provider_id <> NEW.provider_id OR d.provider_version_id <> NEW.provider_version_id OR
               d.model_id <> NEW.model_id OR d.model_version_id <> NEW.model_version_id)
    ) THEN
        RAISE EXCEPTION 'diagnostic primary component does not match context';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_request_diagnostic_component_matches_context
BEFORE INSERT ON request_execution_component
FOR EACH ROW EXECUTE FUNCTION r109_diagnostic_component_matches_context();

CREATE FUNCTION r109_reject_diagnostic_context_mutation() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'request_diagnostic_context is immutable';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_immutable_request_diagnostic_context
BEFORE UPDATE ON request_diagnostic_context
FOR EACH ROW EXECUTE FUNCTION r109_reject_diagnostic_context_mutation();
