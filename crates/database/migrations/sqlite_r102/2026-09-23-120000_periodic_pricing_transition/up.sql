-- Periodic pricing transition. Legacy V2 Rate Cards, V17 requests and V4
-- CostFacts remain byte-for-byte retained. Startup disables SQLite FK checks
-- around the outer migration transaction and validates the complete graph.

CREATE TABLE rate_card_version_next (
    id INTEGER PRIMARY KEY CHECK (id > 0), rate_card_id INTEGER NOT NULL,
    version_no INTEGER NOT NULL CHECK (version_no > 0), effective_from INTEGER NOT NULL,
    pricing_schema_version INTEGER NOT NULL CHECK (pricing_schema_version IN (2,3)),
    canonical_sha256 BLOB NOT NULL CHECK (length(canonical_sha256)=32),
    cancelled_at INTEGER, cancellation_reason TEXT, created_at INTEGER NOT NULL,
    UNIQUE (rate_card_id,version_no), UNIQUE (rate_card_id,id),
    FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT,
    CHECK ((cancelled_at IS NULL) = (cancellation_reason IS NULL))
);
INSERT INTO rate_card_version_next SELECT * FROM rate_card_version;
DROP TABLE rate_card_version;
ALTER TABLE rate_card_version_next RENAME TO rate_card_version;

DROP TRIGGER trg_request_channel_snapshot_matches_record;
DROP TRIGGER trg_request_diagnostic_context_matches_record;

CREATE TABLE request_record_next (
    record_id INTEGER PRIMARY KEY CHECK (record_id > 0), request_id TEXT NOT NULL UNIQUE, client_request_id TEXT,
    api_key_id INTEGER NOT NULL, api_key_version_id INTEGER NOT NULL, api_key_credential_id INTEGER NOT NULL,
    logical_model_id INTEGER, logical_model_version_id INTEGER,
    operation TEXT NOT NULL CHECK (operation IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS')),
    downstream_protocol TEXT NOT NULL CHECK (downstream_protocol IN ('OPENAI','RESPONSES','ANTHROPIC','GEMINI')),
    requested_model_name TEXT NOT NULL, requested_model_namespace TEXT NOT NULL CHECK (requested_model_namespace IN ('PHYSICAL','LOGICAL')),
    requested_model_variant TEXT NOT NULL CHECK (requested_model_variant IN ('BASE','SUFFIX')),
    status TEXT NOT NULL CHECK (status IN ('SUCCESS','ERROR','CANCELLED')),
    terminal_stage TEXT NOT NULL CHECK (terminal_stage IN ('PRE_DISPATCH','UPSTREAM','DOWNSTREAM_DELIVERY')),
    visibility TEXT NOT NULL CHECK (visibility IN ('not_visible','headers_committed','body_started','unknown')),
    error_code TEXT, received_at INTEGER NOT NULL, persisted_at INTEGER NOT NULL, total_duration_ms INTEGER NOT NULL,
    upstream_request_sent_after_ms INTEGER, first_response_body_after_ms INTEGER, first_token_after_ms INTEGER,
    evidence_schema_version INTEGER NOT NULL CHECK (evidence_schema_version IN (17,18)),
    evidence_content_sha256 BLOB NOT NULL, canonical_request_sha256 BLOB NOT NULL UNIQUE,
    FOREIGN KEY (api_key_id,api_key_version_id) REFERENCES api_key_version(api_key_id,id),
    FOREIGN KEY (api_key_id,api_key_credential_id) REFERENCES api_key_credential(api_key_id,id),
    FOREIGN KEY (logical_model_id,logical_model_version_id) REFERENCES logical_model_version(logical_model_id,id)
);
INSERT INTO request_record_next SELECT * FROM request_record;
DROP TABLE request_record;
ALTER TABLE request_record_next RENAME TO request_record;
CREATE INDEX idx_request_record_received ON request_record(received_at DESC,record_id DESC);
CREATE INDEX idx_request_record_api_key ON request_record(api_key_id,received_at DESC,record_id DESC);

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

CREATE TABLE cost_fact_next (
    request_record_id INTEGER PRIMARY KEY,
    schema_version INTEGER NOT NULL CHECK (schema_version IN (4,5)),
    status TEXT NOT NULL CHECK (status IN ('RATED','PARTIALLY_RATED','UNRATED','NOT_BILLABLE','RATING_FAILED')),
    pricing_at INTEGER, input_fingerprint BLOB NOT NULL, canonical_sha256 BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);
INSERT INTO cost_fact_next SELECT * FROM cost_fact;
DROP TABLE cost_fact;
ALTER TABLE cost_fact_next RENAME TO cost_fact;

CREATE TABLE pricing_schedule (
    id INTEGER PRIMARY KEY CHECK (id > 0), name_key TEXT NOT NULL UNIQUE, name TEXT NOT NULL,
    description TEXT, current_version_id INTEGER, revision INTEGER NOT NULL CHECK (revision >= 0),
    created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER,
    UNIQUE (id,current_version_id),
    FOREIGN KEY (id,current_version_id) REFERENCES pricing_schedule_version(schedule_id,id) DEFERRABLE INITIALLY DEFERRED,
    CHECK (length(name_key) BETWEEN 1 AND 64), CHECK (length(name) BETWEEN 1 AND 120),
    CHECK (updated_at >= created_at), CHECK (archived_at IS NULL OR archived_at BETWEEN created_at AND updated_at)
);

CREATE TABLE pricing_schedule_version (
    id INTEGER PRIMARY KEY CHECK (id > 0), schedule_id INTEGER NOT NULL,
    version_no INTEGER NOT NULL CHECK (version_no > 0), effective_from INTEGER NOT NULL CHECK (effective_from >= 0),
    timezone TEXT NOT NULL CHECK (length(timezone) BETWEEN 1 AND 128),
    canonical_sha256 BLOB NOT NULL CHECK (length(canonical_sha256)=32),
    cancelled_at INTEGER, cancellation_reason TEXT, created_at INTEGER NOT NULL CHECK (created_at >= 0),
    UNIQUE (schedule_id,version_no), UNIQUE (schedule_id,id), UNIQUE (schedule_id,id,canonical_sha256),
    FOREIGN KEY (schedule_id) REFERENCES pricing_schedule(id) ON DELETE RESTRICT,
    CHECK (created_at <= effective_from),
    CHECK ((cancelled_at IS NULL AND cancellation_reason IS NULL) OR
           (cancelled_at IS NOT NULL AND cancellation_reason IS NOT NULL AND
            cancelled_at >= created_at AND cancelled_at < effective_from AND length(cancellation_reason) BETWEEN 1 AND 500))
);
CREATE INDEX idx_pricing_schedule_version_effective ON pricing_schedule_version(schedule_id,effective_from);

CREATE TABLE pricing_schedule_rule (
    schedule_version_id INTEGER NOT NULL, rule_key TEXT NOT NULL, name TEXT NOT NULL,
    day_kind TEXT NOT NULL CHECK (day_kind IN ('EVERY_DAY','MONDAY_TO_FRIDAY','SATURDAY_AND_SUNDAY')),
    PRIMARY KEY (schedule_version_id,rule_key),
    FOREIGN KEY (schedule_version_id) REFERENCES pricing_schedule_version(id) ON DELETE RESTRICT,
    CHECK (length(rule_key) BETWEEN 1 AND 64), CHECK (length(name) BETWEEN 1 AND 120)
);
CREATE TABLE pricing_schedule_interval (
    schedule_version_id INTEGER NOT NULL, rule_key TEXT NOT NULL,
    start_minute INTEGER NOT NULL CHECK (start_minute BETWEEN 0 AND 1439),
    end_minute INTEGER NOT NULL CHECK (end_minute BETWEEN 1 AND 1440),
    PRIMARY KEY (schedule_version_id,rule_key,start_minute,end_minute),
    FOREIGN KEY (schedule_version_id,rule_key) REFERENCES pricing_schedule_rule(schedule_version_id,rule_key) ON DELETE RESTRICT,
    CHECK (start_minute < end_minute)
);
CREATE TABLE pricing_schedule_include_date (
    schedule_version_id INTEGER NOT NULL, date TEXT NOT NULL, rule_key TEXT NOT NULL,
    PRIMARY KEY (schedule_version_id,date),
    FOREIGN KEY (schedule_version_id,rule_key) REFERENCES pricing_schedule_rule(schedule_version_id,rule_key) ON DELETE RESTRICT,
    CHECK (date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]')
);
CREATE TABLE pricing_schedule_exclude_date (
    schedule_version_id INTEGER NOT NULL, date TEXT NOT NULL,
    PRIMARY KEY (schedule_version_id,date),
    FOREIGN KEY (schedule_version_id) REFERENCES pricing_schedule_version(id) ON DELETE RESTRICT,
    CHECK (date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]')
);

CREATE TABLE rate_card_schedule_ref (
    rate_card_version_id INTEGER PRIMARY KEY, rate_card_id INTEGER NOT NULL,
    schedule_id INTEGER NOT NULL,
    UNIQUE (rate_card_version_id,schedule_id),
    FOREIGN KEY (rate_card_id,rate_card_version_id) REFERENCES rate_card_version(rate_card_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (schedule_id) REFERENCES pricing_schedule(id) ON DELETE RESTRICT
);
CREATE UNIQUE INDEX uq_cost_component_rate_card_identity
ON cost_component(request_record_id,component_ordinal,rate_card_id,rate_card_version_id);
CREATE TABLE cost_component_schedule_ref (
    request_record_id INTEGER NOT NULL, component_ordinal INTEGER NOT NULL,
    rate_card_id INTEGER NOT NULL, rate_card_version_id INTEGER NOT NULL,
    schedule_id INTEGER NOT NULL, schedule_version_id INTEGER NOT NULL,
    schedule_sha256 BLOB NOT NULL CHECK (length(schedule_sha256)=32),
    matched BOOLEAN NOT NULL CHECK (matched IN (0,1)),
    PRIMARY KEY (request_record_id,component_ordinal),
    FOREIGN KEY (request_record_id,component_ordinal,rate_card_id,rate_card_version_id)
        REFERENCES cost_component(request_record_id,component_ordinal,rate_card_id,rate_card_version_id) ON DELETE RESTRICT,
    FOREIGN KEY (rate_card_version_id,schedule_id) REFERENCES rate_card_schedule_ref(rate_card_version_id,schedule_id) ON DELETE RESTRICT,
    FOREIGN KEY (schedule_id,schedule_version_id,schedule_sha256)
        REFERENCES pricing_schedule_version(schedule_id,id,canonical_sha256) ON DELETE RESTRICT
);

CREATE TRIGGER trg_pricing_schedule_version_immutable_update BEFORE UPDATE ON pricing_schedule_version
WHEN NEW.id IS NOT OLD.id OR NEW.schedule_id IS NOT OLD.schedule_id OR NEW.version_no IS NOT OLD.version_no
  OR NEW.effective_from IS NOT OLD.effective_from OR NEW.timezone IS NOT OLD.timezone
  OR NEW.canonical_sha256 IS NOT OLD.canonical_sha256 OR NEW.created_at IS NOT OLD.created_at
  OR OLD.cancelled_at IS NOT NULL OR NEW.cancelled_at IS NULL OR NEW.cancellation_reason IS NULL
BEGIN SELECT RAISE(ABORT,'pricing_schedule_version content is immutable'); END;
CREATE TRIGGER trg_pricing_schedule_version_immutable_delete BEFORE DELETE ON pricing_schedule_version
BEGIN SELECT RAISE(ABORT,'pricing_schedule_version is immutable'); END;

CREATE TRIGGER trg_pricing_schedule_rule_immutable_update BEFORE UPDATE ON pricing_schedule_rule
BEGIN SELECT RAISE(ABORT,'pricing_schedule_rule is immutable'); END;
CREATE TRIGGER trg_pricing_schedule_rule_immutable_delete BEFORE DELETE ON pricing_schedule_rule
BEGIN SELECT RAISE(ABORT,'pricing_schedule_rule is immutable'); END;
CREATE TRIGGER trg_pricing_schedule_interval_immutable_update BEFORE UPDATE ON pricing_schedule_interval
BEGIN SELECT RAISE(ABORT,'pricing_schedule_interval is immutable'); END;
CREATE TRIGGER trg_pricing_schedule_interval_immutable_delete BEFORE DELETE ON pricing_schedule_interval
BEGIN SELECT RAISE(ABORT,'pricing_schedule_interval is immutable'); END;
CREATE TRIGGER trg_pricing_schedule_include_immutable_update BEFORE UPDATE ON pricing_schedule_include_date
BEGIN SELECT RAISE(ABORT,'pricing_schedule_include_date is immutable'); END;
CREATE TRIGGER trg_pricing_schedule_include_immutable_delete BEFORE DELETE ON pricing_schedule_include_date
BEGIN SELECT RAISE(ABORT,'pricing_schedule_include_date is immutable'); END;
CREATE TRIGGER trg_pricing_schedule_exclude_immutable_update BEFORE UPDATE ON pricing_schedule_exclude_date
BEGIN SELECT RAISE(ABORT,'pricing_schedule_exclude_date is immutable'); END;
CREATE TRIGGER trg_pricing_schedule_exclude_immutable_delete BEFORE DELETE ON pricing_schedule_exclude_date
BEGIN SELECT RAISE(ABORT,'pricing_schedule_exclude_date is immutable'); END;

CREATE TRIGGER trg_pricing_schedule_rule_sealed_insert BEFORE INSERT ON pricing_schedule_rule
WHEN EXISTS (SELECT 1 FROM pricing_schedule_version v JOIN pricing_schedule s ON s.id=v.schedule_id
             JOIN pricing_schedule_version current ON current.id=s.current_version_id
             WHERE v.id=NEW.schedule_version_id AND current.version_no >= v.version_no)
BEGIN SELECT RAISE(ABORT,'pricing_schedule_version is already published'); END;
CREATE TRIGGER trg_pricing_schedule_interval_sealed_insert BEFORE INSERT ON pricing_schedule_interval
WHEN EXISTS (SELECT 1 FROM pricing_schedule_version v JOIN pricing_schedule s ON s.id=v.schedule_id
             JOIN pricing_schedule_version current ON current.id=s.current_version_id
             WHERE v.id=NEW.schedule_version_id AND current.version_no >= v.version_no)
BEGIN SELECT RAISE(ABORT,'pricing_schedule_version is already published'); END;
CREATE TRIGGER trg_pricing_schedule_include_sealed_insert BEFORE INSERT ON pricing_schedule_include_date
WHEN EXISTS (SELECT 1 FROM pricing_schedule_version v JOIN pricing_schedule s ON s.id=v.schedule_id
             JOIN pricing_schedule_version current ON current.id=s.current_version_id
             WHERE v.id=NEW.schedule_version_id AND current.version_no >= v.version_no)
BEGIN SELECT RAISE(ABORT,'pricing_schedule_version is already published'); END;
CREATE TRIGGER trg_pricing_schedule_exclude_sealed_insert BEFORE INSERT ON pricing_schedule_exclude_date
WHEN EXISTS (SELECT 1 FROM pricing_schedule_version v JOIN pricing_schedule s ON s.id=v.schedule_id
             JOIN pricing_schedule_version current ON current.id=s.current_version_id
             WHERE v.id=NEW.schedule_version_id AND current.version_no >= v.version_no)
BEGIN SELECT RAISE(ABORT,'pricing_schedule_version is already published'); END;

CREATE TRIGGER trg_rate_card_schedule_ref_v3 BEFORE INSERT ON rate_card_schedule_ref
WHEN NOT EXISTS (SELECT 1 FROM rate_card_version WHERE id=NEW.rate_card_version_id
                 AND rate_card_id=NEW.rate_card_id AND pricing_schema_version=3)
BEGIN SELECT RAISE(ABORT,'schedule reference requires Rate Card V3'); END;
CREATE TRIGGER trg_rate_card_schedule_ref_immutable_update BEFORE UPDATE ON rate_card_schedule_ref
BEGIN SELECT RAISE(ABORT,'rate_card_schedule_ref is immutable'); END;
CREATE TRIGGER trg_rate_card_schedule_ref_immutable_delete BEFORE DELETE ON rate_card_schedule_ref
BEGIN SELECT RAISE(ABORT,'rate_card_schedule_ref is immutable'); END;
CREATE TRIGGER trg_v3_profile_no_timezone BEFORE INSERT ON rate_price_profile
WHEN NEW.timezone IS NOT NULL AND EXISTS (SELECT 1 FROM rate_card_version WHERE id=NEW.rate_card_version_id AND pricing_schema_version=3)
BEGIN SELECT RAISE(ABORT,'Rate Card V3 profile cannot carry a timezone'); END;
CREATE TRIGGER trg_v3_no_legacy_window BEFORE INSERT ON rate_schedule_window
WHEN EXISTS (SELECT 1 FROM rate_price_profile p JOIN rate_card_version v ON v.id=p.rate_card_version_id
             WHERE p.id=NEW.price_profile_id AND v.pricing_schema_version=3)
BEGIN SELECT RAISE(ABORT,'Rate Card V3 cannot carry legacy windows'); END;

CREATE TRIGGER trg_cost_fact_matches_evidence BEFORE INSERT ON cost_fact
WHEN NOT EXISTS (SELECT 1 FROM request_record r WHERE r.record_id=NEW.request_record_id
                 AND ((r.evidence_schema_version=17 AND NEW.schema_version=4) OR
                      (r.evidence_schema_version=18 AND NEW.schema_version=5)))
BEGIN SELECT RAISE(ABORT,'CostFact schema does not match Evidence'); END;
CREATE TRIGGER trg_cost_component_schedule_ref_v5 BEFORE INSERT ON cost_component_schedule_ref
WHEN NOT EXISTS (SELECT 1 FROM cost_fact f JOIN rate_card_version v ON v.id=NEW.rate_card_version_id
                 WHERE f.request_record_id=NEW.request_record_id AND f.schema_version=5
                   AND v.pricing_schema_version=3)
BEGIN SELECT RAISE(ABORT,'schedule cost reference requires CostFact V5 and Rate Card V3'); END;
CREATE TRIGGER trg_cost_component_schedule_ref_immutable_update BEFORE UPDATE ON cost_component_schedule_ref
BEGIN SELECT RAISE(ABORT,'cost_component_schedule_ref is immutable'); END;
CREATE TRIGGER trg_cost_component_schedule_ref_immutable_delete BEFORE DELETE ON cost_component_schedule_ref
BEGIN SELECT RAISE(ABORT,'cost_component_schedule_ref is immutable'); END;
