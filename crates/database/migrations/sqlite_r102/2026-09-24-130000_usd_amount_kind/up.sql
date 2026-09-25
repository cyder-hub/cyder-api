-- Preserve V2 payloads and digests while widening the immutable USD identity.
-- The bootstrap owner disables FK checks outside the migration transaction and
-- verifies the complete graph before commit, as for the accounting migration.
CREATE TABLE cost_usd_fact_next (
    request_record_id INTEGER NOT NULL,
    schema_version INTEGER NOT NULL CHECK ((schema_version=2 AND amount_kind='VALUATION') OR schema_version=3),
    source_coverage TEXT NOT NULL,
    usd_amount_picos INTEGER,
    input_fingerprint BLOB NOT NULL,
    canonical_sha256 BLOB NOT NULL,
    capture_source TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    amount_kind TEXT NOT NULL CHECK (amount_kind IN ('VALUATION','WALLET_DEBIT')),
    PRIMARY KEY (request_record_id,amount_kind),
    FOREIGN KEY (request_record_id) REFERENCES cost_fact(request_record_id) ON DELETE CASCADE
);
CREATE TABLE cost_usd_component_next (
    request_record_id INTEGER NOT NULL,
    component_ordinal INTEGER NOT NULL,
    source_currency_code TEXT,
    source_amount_picos INTEGER,
    fx_rate_fact_id INTEGER,
    fx_numerator INTEGER,
    fx_denominator INTEGER,
    usd_amount_picos INTEGER,
    missing_reason TEXT,
    amount_kind TEXT NOT NULL CHECK (amount_kind IN ('VALUATION','WALLET_DEBIT')),
    PRIMARY KEY (request_record_id,amount_kind,component_ordinal),
    FOREIGN KEY (request_record_id,amount_kind)
        REFERENCES cost_usd_fact_next(request_record_id,amount_kind) ON DELETE CASCADE
);
INSERT INTO cost_usd_fact_next
SELECT request_record_id,schema_version,source_coverage,usd_amount_picos,
       input_fingerprint,canonical_sha256,capture_source,created_at,'VALUATION'
FROM cost_usd_fact;
INSERT INTO cost_usd_component_next
SELECT request_record_id,component_ordinal,source_currency_code,
       source_amount_picos,fx_rate_fact_id,fx_numerator,fx_denominator,
       usd_amount_picos,missing_reason,'VALUATION'
FROM cost_usd_component;
DROP TABLE cost_usd_component;
DROP TABLE cost_usd_fact;
ALTER TABLE cost_usd_fact_next RENAME TO cost_usd_fact;
ALTER TABLE cost_usd_component_next RENAME TO cost_usd_component;
CREATE TRIGGER trg_immutable_cost_usd_fact_update BEFORE UPDATE ON cost_usd_fact
BEGIN SELECT RAISE(ABORT, 'cost_usd_fact is immutable'); END;
CREATE TRIGGER trg_immutable_cost_usd_fact_delete BEFORE DELETE ON cost_usd_fact
BEGIN SELECT RAISE(ABORT, 'cost_usd_fact is immutable'); END;
CREATE TRIGGER trg_immutable_cost_usd_component_update BEFORE UPDATE ON cost_usd_component
BEGIN SELECT RAISE(ABORT, 'cost_usd_component is immutable'); END;
CREATE TRIGGER trg_immutable_cost_usd_component_delete BEFORE DELETE ON cost_usd_component
BEGIN SELECT RAISE(ABORT, 'cost_usd_component is immutable'); END;
