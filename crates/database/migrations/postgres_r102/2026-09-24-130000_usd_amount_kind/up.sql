-- ALTER TABLE does not invoke immutable row triggers. V2 payloads and digests
-- remain byte-for-byte unchanged; only their new identity is VALUATION.
ALTER TABLE cost_usd_component DROP CONSTRAINT cost_usd_component_request_record_id_fkey;
ALTER TABLE cost_usd_component DROP CONSTRAINT cost_usd_component_pkey;
ALTER TABLE cost_usd_fact DROP CONSTRAINT cost_usd_fact_pkey;
ALTER TABLE cost_usd_fact ADD COLUMN amount_kind TEXT NOT NULL DEFAULT 'VALUATION';
ALTER TABLE cost_usd_component ADD COLUMN amount_kind TEXT NOT NULL DEFAULT 'VALUATION';
ALTER TABLE cost_usd_fact ALTER COLUMN amount_kind DROP DEFAULT;
ALTER TABLE cost_usd_component ALTER COLUMN amount_kind DROP DEFAULT;
ALTER TABLE cost_usd_fact DROP CONSTRAINT cost_usd_fact_schema_version_check;
ALTER TABLE cost_usd_fact ADD CONSTRAINT cost_usd_fact_schema_version_check
    CHECK ((schema_version=2 AND amount_kind='VALUATION') OR schema_version=3);
ALTER TABLE cost_usd_fact ADD CONSTRAINT cost_usd_fact_amount_kind_check
    CHECK (amount_kind IN ('VALUATION','WALLET_DEBIT'));
ALTER TABLE cost_usd_component ADD CONSTRAINT cost_usd_component_amount_kind_check
    CHECK (amount_kind IN ('VALUATION','WALLET_DEBIT'));
ALTER TABLE cost_usd_fact ADD PRIMARY KEY (request_record_id,amount_kind);
ALTER TABLE cost_usd_component ADD PRIMARY KEY (request_record_id,amount_kind,component_ordinal);
ALTER TABLE cost_usd_component ADD CONSTRAINT cost_usd_component_kind_fkey
    FOREIGN KEY (request_record_id,amount_kind)
    REFERENCES cost_usd_fact(request_record_id,amount_kind) ON DELETE CASCADE;
