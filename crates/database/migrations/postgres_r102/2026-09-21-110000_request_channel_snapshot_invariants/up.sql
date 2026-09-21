-- R10.2 replaced the request evidence tables after dropping the R10.1 trigger
-- functions. Restore the snapshot ownership and immutability constraints for
-- the current V17 graph.
CREATE FUNCTION r10407_channel_snapshot_matches_record() RETURNS trigger AS $$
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
          AND (NEW.selection_reason <> 'PROTOCOL_MATCH' OR r.downstream_protocol = CASE NEW.request_contract WHEN 'RESPONSES' THEN 'RESPONSES' WHEN 'ANTHROPIC_MESSAGES' THEN 'ANTHROPIC' WHEN 'GEMINI_GENERATE_CONTENT' THEN 'GEMINI' WHEN 'GEMINI_COUNT_TOKENS' THEN 'GEMINI' ELSE 'OPENAI' END)) THEN
        RAISE EXCEPTION 'channel API snapshot does not match immutable request record';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE FUNCTION r10407_reject_channel_snapshot_mutation() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'request_channel_api_snapshot is immutable';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_request_channel_snapshot_matches_record
BEFORE INSERT ON request_channel_api_snapshot
FOR EACH ROW EXECUTE FUNCTION r10407_channel_snapshot_matches_record();

CREATE TRIGGER trg_immutable_channel_snapshot
BEFORE UPDATE OR DELETE ON request_channel_api_snapshot
FOR EACH ROW EXECUTE FUNCTION r10407_reject_channel_snapshot_mutation();
