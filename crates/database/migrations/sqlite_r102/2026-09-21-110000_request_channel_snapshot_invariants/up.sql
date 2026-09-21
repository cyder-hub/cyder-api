-- R10.4 rebuilt request_channel_api_snapshot to widen the channel enum. SQLite
-- does not retain triggers across that table replacement, so restore the
-- ownership and immutability constraints explicitly.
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
          AND (NEW.selection_reason <> 'PROTOCOL_MATCH' OR r.downstream_protocol = CASE NEW.request_contract WHEN 'RESPONSES' THEN 'RESPONSES' WHEN 'ANTHROPIC_MESSAGES' THEN 'ANTHROPIC' WHEN 'GEMINI_GENERATE_CONTENT' THEN 'GEMINI' WHEN 'GEMINI_COUNT_TOKENS' THEN 'GEMINI' ELSE 'OPENAI' END))
BEGIN SELECT RAISE(ABORT, 'channel API snapshot does not match immutable request record'); END;

CREATE TRIGGER trg_immutable_channel_snapshot_update BEFORE UPDATE ON request_channel_api_snapshot
BEGIN SELECT RAISE(ABORT, 'request_channel_api_snapshot is immutable'); END;

CREATE TRIGGER trg_immutable_channel_snapshot_delete BEFORE DELETE ON request_channel_api_snapshot
BEGIN SELECT RAISE(ABORT, 'request_channel_api_snapshot is immutable'); END;
