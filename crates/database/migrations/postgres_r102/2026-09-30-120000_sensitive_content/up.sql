-- User-owned encrypted policy and an independent immutable request adjunct.
-- No existing evidence, cost, credential, or Artifact bytes are changed.
CREATE TABLE user_sensitive_content_policy (
    user_id BIGINT PRIMARY KEY CHECK (user_id > 0) REFERENCES users(id) ON DELETE RESTRICT,
    policy_revision BIGINT NOT NULL CHECK (policy_revision > 0),
    payload_format_version INTEGER NOT NULL CHECK (payload_format_version = 1),
    ciphertext BYTEA NOT NULL CHECK (octet_length(ciphertext) >= 16),
    nonce BYTEA NOT NULL CHECK (octet_length(nonce) = 24),
    secret_format_version INTEGER NOT NULL CHECK (secret_format_version = 1),
    key_fingerprint TEXT NOT NULL CHECK (key_fingerprint ~ '^[0-9a-f]{64}$'),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= created_at)
);
CREATE FUNCTION check_sensitive_policy_identity() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.user_id <> OLD.user_id OR NEW.created_at <> OLD.created_at
       OR NEW.policy_revision < OLD.policy_revision OR NEW.policy_revision::numeric > OLD.policy_revision::numeric + 1 THEN
        RAISE EXCEPTION 'sensitive policy identity or revision is invalid';
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER trg_sensitive_policy_identity BEFORE UPDATE ON user_sensitive_content_policy
FOR EACH ROW EXECUTE FUNCTION check_sensitive_policy_identity();

CREATE TABLE request_sensitive_content_summary (
    request_record_id BIGINT PRIMARY KEY REFERENCES request_record(record_id) ON DELETE CASCADE,
    schema_version INTEGER NOT NULL CHECK (schema_version = 1),
    summary_payload TEXT NOT NULL CHECK (octet_length(summary_payload) BETWEEN 1 AND 65536 AND COALESCE((summary_payload::jsonb->>'schema_version')::integer, 0) = 1),
    summary_sha256 BYTEA NOT NULL CHECK (octet_length(summary_sha256) = 32)
);
CREATE FUNCTION check_sensitive_summary_matches_record() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM request_record r WHERE r.record_id = NEW.request_record_id
        AND r.request_id = NEW.summary_payload::jsonb->>'request_id'
        AND r.user_id = (NEW.summary_payload::jsonb->>'user_id')::bigint
    ) THEN
        RAISE EXCEPTION 'sensitive summary does not match request ownership';
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER trg_sensitive_summary_matches_record BEFORE INSERT ON request_sensitive_content_summary
FOR EACH ROW EXECUTE FUNCTION check_sensitive_summary_matches_record();
CREATE FUNCTION reject_sensitive_summary_update() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION 'sensitive summary is immutable'; END;
$$;
CREATE TRIGGER trg_immutable_sensitive_summary_update BEFORE UPDATE ON request_sensitive_content_summary
FOR EACH ROW EXECUTE FUNCTION reject_sensitive_summary_update();
