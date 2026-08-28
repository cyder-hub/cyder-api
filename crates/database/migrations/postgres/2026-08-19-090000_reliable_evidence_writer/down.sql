-- Dropping R4.2 discards receipts. A later re-upgrade must not infer receipts
-- for the surviving RequestRecord rows.
DROP TABLE IF EXISTS request_evidence_envelope_receipt;
DROP INDEX IF EXISTS uq_request_record_request_id_record_id;
