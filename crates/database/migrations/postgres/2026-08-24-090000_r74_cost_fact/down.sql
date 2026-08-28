-- The R7.4 evidence epoch reset is irreversible. This down migration removes
-- only the new schema; it cannot recreate deleted request-derived rows.
DROP TRIGGER reported_cost_evidence_reject_mutation ON reported_cost_evidence;
DROP TRIGGER cost_fact_issue_reject_mutation ON cost_fact_issue;
DROP TRIGGER cost_fact_line_reject_mutation ON cost_fact_line;
DROP TRIGGER cost_fact_reject_mutation ON cost_fact;
DROP FUNCTION reject_r74_append_only_mutation();

DROP TABLE reported_cost_evidence;
DROP TABLE cost_fact_issue;
DROP TABLE cost_fact_line;
DROP TABLE cost_fact;
DROP TABLE promotion;

ALTER TABLE upstream_source DROP COLUMN reported_cost_profile;
DROP TYPE reported_cost_profile_enum;

DELETE FROM request_evidence_envelope_receipt;
ALTER TABLE request_evidence_envelope_receipt
    DROP CONSTRAINT chk_request_evidence_receipt_schema_version,
    ADD CONSTRAINT chk_request_evidence_receipt_schema_version CHECK (
        schema_version = 9
    );
