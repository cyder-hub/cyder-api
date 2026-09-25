-- Accounting transition candidate. Register only with the V19 writer switch.
-- The owner disables SQLite FK checks before the outer transaction and checks
-- the complete graph before committing. No retained fact is rewritten.
DROP TRIGGER trg_cost_fact_matches_evidence;
DROP TRIGGER trg_cost_component_schedule_ref_v5;

-- Model billing profiles bind a Rate Card root. The effective immutable
-- version is resolved at request dispatch and retained in CostFact evidence.
CREATE TABLE model_billing_profile_version_next (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    profile_id INTEGER NOT NULL,
    model_id INTEGER NOT NULL,
    version_no INTEGER NOT NULL CHECK (version_no > 0),
    billing_mode TEXT NOT NULL CHECK (billing_mode IN ('FREE','METERED','VALUATION_ONLY','WALLET_ONLY','COST_ONLY','WALLET_AND_COST')),
    rate_card_id INTEGER,
    created_at INTEGER NOT NULL,
    UNIQUE (profile_id,version_no),
    UNIQUE (profile_id,id),
    FOREIGN KEY (model_id,profile_id) REFERENCES model_billing_profile(model_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT
);

INSERT INTO model_billing_profile_version_next (
    id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at
)
SELECT id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at
FROM model_billing_profile_version;

DROP TABLE model_billing_profile_version;
ALTER TABLE model_billing_profile_version_next RENAME TO model_billing_profile_version;

CREATE TRIGGER trg_immutable_billing_version_update
BEFORE UPDATE ON model_billing_profile_version
BEGIN
    SELECT RAISE(ABORT, 'model_billing_profile_version is immutable');
END;

CREATE TRIGGER trg_immutable_billing_version_delete
BEFORE DELETE ON model_billing_profile_version
BEGIN
    SELECT RAISE(ABORT, 'model_billing_profile_version is immutable');
END;

CREATE TRIGGER trg_billing_binding_scene
BEFORE INSERT ON model_billing_profile_version
WHEN NEW.rate_card_id IS NOT NULL AND NOT EXISTS (
    SELECT 1
    FROM model_billing_profile p
    JOIN rate_card c ON c.id=NEW.rate_card_id AND c.billing_scene=p.billing_scene
    WHERE p.id=NEW.profile_id AND p.model_id=NEW.model_id
)
BEGIN
    SELECT RAISE(ABORT, 'billing profile binding owner or scene mismatch');
END;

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
    evidence_schema_version INTEGER NOT NULL CHECK (evidence_schema_version IN (17,18,19)),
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
    schema_version INTEGER NOT NULL CHECK (schema_version IN (4,5,6)),
    status TEXT NOT NULL CHECK (status IN ('RATED','PARTIALLY_RATED','UNRATED','NOT_BILLABLE','RATING_FAILED')),
    pricing_at INTEGER, input_fingerprint BLOB NOT NULL, canonical_sha256 BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE
);
INSERT INTO cost_fact_next SELECT * FROM cost_fact;
DROP TABLE cost_fact;
ALTER TABLE cost_fact_next RENAME TO cost_fact;

CREATE TABLE cost_component_next (
request_record_id INTEGER NOT NULL, component_ordinal INTEGER NOT NULL, status TEXT NOT NULL, billing_mode TEXT NOT NULL CHECK (billing_mode IN ('FREE','METERED','VALUATION_ONLY','WALLET_ONLY','COST_ONLY','WALLET_AND_COST')),
    billing_scene TEXT NOT NULL, currency_code TEXT, known_subtotal_picos INTEGER, adjusted_subtotal_picos INTEGER, rate_card_id INTEGER, rate_card_version_id INTEGER,
    price_profile TEXT, pricing_adjustment_id INTEGER, adjustment_factor_ppm INTEGER,
    PRIMARY KEY (request_record_id,component_ordinal), FOREIGN KEY (request_record_id,component_ordinal) REFERENCES request_execution_component(request_record_id,component_ordinal) ON DELETE CASCADE
);
INSERT INTO cost_component_next SELECT * FROM cost_component;
DROP TABLE cost_component;
ALTER TABLE cost_component_next RENAME TO cost_component;

CREATE TABLE credit_settlement_next (
request_record_id INTEGER PRIMARY KEY, schema_version INTEGER NOT NULL CHECK (schema_version IN (2,3)), api_key_id INTEGER NOT NULL, credit_account_id INTEGER,
    status TEXT NOT NULL CHECK (status IN ('SETTLED','PARTIALLY_SETTLED','UNSETTLED')), account_currency_code TEXT,
    converted_amount_picos INTEGER, unknown_exposure_added BOOLEAN NOT NULL, failure_reason TEXT, created_at INTEGER NOT NULL,
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE,
    FOREIGN KEY (credit_account_id) REFERENCES credit_account(id) ON DELETE RESTRICT
);
INSERT INTO credit_settlement_next SELECT * FROM credit_settlement;
DROP TABLE credit_settlement;
ALTER TABLE credit_settlement_next RENAME TO credit_settlement;

CREATE UNIQUE INDEX uq_cost_component_rate_card_identity
ON cost_component(request_record_id,component_ordinal,rate_card_id,rate_card_version_id);

CREATE TRIGGER trg_cost_fact_matches_evidence BEFORE INSERT ON cost_fact
WHEN NOT EXISTS (SELECT 1 FROM request_record r WHERE r.record_id=NEW.request_record_id
                 AND ((r.evidence_schema_version=17 AND NEW.schema_version=4) OR
                      (r.evidence_schema_version=18 AND NEW.schema_version=5) OR
                      (r.evidence_schema_version=19 AND NEW.schema_version=6)))
BEGIN SELECT RAISE(ABORT,'CostFact schema does not match Evidence'); END;
CREATE TRIGGER trg_cost_component_schedule_ref_v5 BEFORE INSERT ON cost_component_schedule_ref
WHEN NOT EXISTS (SELECT 1 FROM cost_fact f JOIN rate_card_version v ON v.id=NEW.rate_card_version_id
                 WHERE f.request_record_id=NEW.request_record_id AND f.schema_version IN (5,6)
                   AND v.pricing_schema_version=3)
BEGIN SELECT RAISE(ABORT,'schedule cost reference requires CostFact V5/V6 and Rate Card V3'); END;

CREATE TRIGGER trg_accounting_cost_component_graph BEFORE INSERT ON cost_component
WHEN EXISTS (SELECT 1 FROM cost_fact f WHERE f.request_record_id=NEW.request_record_id AND f.schema_version=6)
AND NOT EXISTS (
    SELECT 1 FROM request_execution_component e
    JOIN model_billing_profile p ON p.id=e.billing_profile_id
    JOIN model_billing_profile_version v ON v.id=e.billing_profile_version_id AND v.profile_id=p.id
    WHERE e.request_record_id=NEW.request_record_id AND e.component_ordinal=NEW.component_ordinal
      AND e.model_id=v.model_id AND e.billing_scene=p.billing_scene AND NEW.billing_scene=p.billing_scene
      AND NEW.billing_mode=v.billing_mode
      AND NEW.billing_mode IN ('VALUATION_ONLY','WALLET_ONLY','COST_ONLY','WALLET_AND_COST')
      AND NEW.status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED')
      AND ((NEW.rate_card_id IS NULL AND NEW.rate_card_version_id IS NULL AND NEW.currency_code IS NULL AND NEW.price_profile IS NULL)
           OR EXISTS (SELECT 1 FROM rate_card r JOIN rate_card_version rv ON rv.rate_card_id=r.id
                      WHERE r.id=NEW.rate_card_id AND rv.id=NEW.rate_card_version_id
                        AND r.id=v.rate_card_id AND r.billing_scene=NEW.billing_scene
                        AND r.currency_code=NEW.currency_code))
)
BEGIN SELECT RAISE(ABORT,'accounting component or schema mismatch'); END;

CREATE TRIGGER trg_accounting_credit_settlement_graph BEFORE INSERT ON credit_settlement
WHEN NOT EXISTS (SELECT 1 FROM cost_fact f WHERE f.request_record_id=NEW.request_record_id
    AND ((NEW.schema_version=2 AND f.schema_version IN (4,5)) OR
         (NEW.schema_version=3 AND f.schema_version=6
          AND EXISTS (SELECT 1 FROM request_record r JOIN credit_account a ON a.api_key_id=r.api_key_id
                      WHERE r.record_id=NEW.request_record_id AND r.api_key_id=NEW.api_key_id
                        AND a.id=NEW.credit_account_id AND a.currency_code=NEW.account_currency_code)
          AND EXISTS (
             SELECT 1 FROM cost_component c WHERE c.request_record_id=f.request_record_id
               AND c.billing_mode IN ('WALLET_ONLY','WALLET_AND_COST')))))
BEGIN SELECT RAISE(ABORT,'accounting component or schema mismatch'); END;

CREATE TRIGGER trg_accounting_credit_settlement_component_graph BEFORE INSERT ON credit_settlement_component
WHEN EXISTS (SELECT 1 FROM credit_settlement s WHERE s.request_record_id=NEW.request_record_id AND s.schema_version=3)
AND NOT EXISTS (SELECT 1 FROM cost_component c WHERE c.request_record_id=NEW.request_record_id
    AND c.component_ordinal=NEW.component_ordinal AND c.billing_mode IN ('WALLET_ONLY','WALLET_AND_COST')
    AND (c.currency_code=NEW.source_currency_code OR (c.currency_code IS NULL AND NEW.source_currency_code IS NULL))
    AND (c.adjusted_subtotal_picos=NEW.source_amount_picos OR (c.adjusted_subtotal_picos IS NULL AND NEW.source_amount_picos IS NULL))
    AND EXISTS (SELECT 1 FROM credit_settlement s WHERE s.request_record_id=NEW.request_record_id
                AND s.account_currency_code=NEW.account_currency_code))
BEGIN SELECT RAISE(ABORT,'accounting component or schema mismatch'); END;

CREATE TRIGGER trg_accounting_immutable_request_record_update BEFORE UPDATE ON request_record
WHEN OLD.evidence_schema_version=19
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_request_record_delete BEFORE DELETE ON request_record
WHEN OLD.evidence_schema_version=19
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_cost_fact_update BEFORE UPDATE ON cost_fact
WHEN OLD.schema_version=6
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_cost_fact_delete BEFORE DELETE ON cost_fact
WHEN OLD.schema_version=6
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_cost_component_update BEFORE UPDATE ON cost_component
WHEN EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=6)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_cost_component_delete BEFORE DELETE ON cost_component
WHEN EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=6)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_cost_line_update BEFORE UPDATE ON cost_line
WHEN EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=6)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_cost_line_delete BEFORE DELETE ON cost_line
WHEN EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=6)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_cost_issue_update BEFORE UPDATE ON cost_issue
WHEN EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=6)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_cost_issue_delete BEFORE DELETE ON cost_issue
WHEN EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=6)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_credit_settlement_update BEFORE UPDATE ON credit_settlement
WHEN OLD.schema_version=3
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_credit_settlement_delete BEFORE DELETE ON credit_settlement
WHEN OLD.schema_version=3
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_credit_settlement_component_update BEFORE UPDATE ON credit_settlement_component
WHEN EXISTS (SELECT 1 FROM credit_settlement WHERE request_record_id=OLD.request_record_id AND schema_version=3)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TRIGGER trg_accounting_immutable_credit_settlement_component_delete BEFORE DELETE ON credit_settlement_component
WHEN EXISTS (SELECT 1 FROM credit_settlement WHERE request_record_id=OLD.request_record_id AND schema_version=3)
BEGIN SELECT RAISE(ABORT,'accounting evidence is immutable'); END;

CREATE TEMP TABLE accounting_upgrade_guard(value INTEGER NOT NULL CHECK(value=1));
INSERT INTO accounting_upgrade_guard(value)
SELECT CASE WHEN
    (SELECT COUNT(*) FROM model_billing_profile p JOIN model_billing_profile_version v ON v.id=p.current_version_id WHERE v.billing_mode IN ('FREE','METERED'))
        > 9223372036854775807 - (SELECT COALESCE(MAX(id),0) FROM model_billing_profile_version)
    OR EXISTS (SELECT 1 FROM model_billing_profile p JOIN model_billing_profile_version v ON v.id=p.current_version_id
               WHERE v.billing_mode IN ('FREE','METERED') AND (p.revision=9223372036854775807 OR v.version_no=9223372036854775807))
THEN 0 ELSE 1 END;
DROP TABLE accounting_upgrade_guard;

CREATE TEMP TABLE accounting_profile_upgrade AS
SELECT p.id AS profile_id,p.model_id,
       (SELECT COALESCE(MAX(id),0) FROM model_billing_profile_version)+ROW_NUMBER() OVER (ORDER BY p.id) AS version_id,
       v.version_no+1 AS version_no,p.revision+1 AS revision,
       CASE v.billing_mode WHEN 'FREE' THEN 'COST_ONLY' ELSE 'WALLET_AND_COST' END AS accounting_mode,
       v.rate_card_id,
       CASE WHEN p.updated_at>v.created_at THEN p.updated_at ELSE v.created_at END AS created_at
FROM model_billing_profile p JOIN model_billing_profile_version v ON v.id=p.current_version_id
WHERE v.billing_mode IN ('FREE','METERED');

UPDATE accounting_profile_upgrade SET created_at=CASE WHEN created_at>CAST(strftime('%s','now') AS INTEGER)*1000 THEN created_at ELSE CAST(strftime('%s','now') AS INTEGER)*1000 END;

INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at)
SELECT version_id,profile_id,model_id,version_no,accounting_mode,rate_card_id,created_at
FROM accounting_profile_upgrade ORDER BY profile_id;
UPDATE model_billing_profile
SET current_version_id=(SELECT version_id FROM accounting_profile_upgrade u WHERE u.profile_id=model_billing_profile.id),
    revision=(SELECT revision FROM accounting_profile_upgrade u WHERE u.profile_id=model_billing_profile.id),
    updated_at=(SELECT created_at FROM accounting_profile_upgrade u WHERE u.profile_id=model_billing_profile.id)
WHERE id IN (SELECT profile_id FROM accounting_profile_upgrade);
DROP TABLE accounting_profile_upgrade;
