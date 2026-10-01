-- User-owned encrypted policy and an independent immutable request adjunct.
-- No existing evidence, cost, credential, or Artifact bytes are changed.
CREATE TABLE user_sensitive_content_policy (
    user_id INTEGER PRIMARY KEY CHECK (user_id > 0) REFERENCES users(id) ON DELETE RESTRICT,
    policy_revision INTEGER NOT NULL CHECK (policy_revision > 0),
    payload_format_version INTEGER NOT NULL CHECK (payload_format_version = 1),
    ciphertext BLOB NOT NULL CHECK (typeof(ciphertext) = 'blob' AND length(ciphertext) >= 16),
    nonce BLOB NOT NULL CHECK (typeof(nonce) = 'blob' AND length(nonce) = 24),
    secret_format_version INTEGER NOT NULL CHECK (secret_format_version = 1),
    key_fingerprint TEXT NOT NULL CHECK (length(key_fingerprint) = 64 AND key_fingerprint = lower(key_fingerprint) AND key_fingerprint NOT GLOB '*[^0-9a-f]*'),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= created_at)
);
CREATE TRIGGER trg_sensitive_policy_identity BEFORE UPDATE ON user_sensitive_content_policy
WHEN NEW.user_id <> OLD.user_id OR NEW.created_at <> OLD.created_at
     OR NEW.policy_revision < OLD.policy_revision OR NEW.policy_revision > OLD.policy_revision + 1
BEGIN SELECT RAISE(ABORT, 'sensitive policy identity or revision is invalid'); END;

CREATE TABLE request_sensitive_content_summary (
    request_record_id INTEGER PRIMARY KEY REFERENCES request_record(record_id) ON DELETE CASCADE,
    schema_version INTEGER NOT NULL CHECK (schema_version = 1),
    summary_payload TEXT NOT NULL CHECK (length(CAST(summary_payload AS BLOB)) BETWEEN 1 AND 65536 AND json_valid(summary_payload) AND COALESCE(json_extract(summary_payload, '$.schema_version'), 0) = 1),
    summary_sha256 BLOB NOT NULL CHECK (typeof(summary_sha256) = 'blob' AND length(summary_sha256) = 32)
);
CREATE TRIGGER trg_sensitive_summary_matches_record BEFORE INSERT ON request_sensitive_content_summary
WHEN NOT EXISTS (
    SELECT 1 FROM request_record r WHERE r.record_id = NEW.request_record_id
    AND r.request_id = json_extract(NEW.summary_payload, '$.request_id')
    AND r.user_id = json_extract(NEW.summary_payload, '$.user_id')
)
BEGIN SELECT RAISE(ABORT, 'sensitive summary does not match request ownership'); END;
CREATE TRIGGER trg_immutable_sensitive_summary_update BEFORE UPDATE ON request_sensitive_content_summary
BEGIN SELECT RAISE(ABORT, 'sensitive summary is immutable'); END;
