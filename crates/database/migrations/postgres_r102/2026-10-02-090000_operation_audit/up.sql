-- Durable, append-only operations; never a rebuildable statistics projection.
CREATE TABLE operation_audit (
    id BIGINT PRIMARY KEY NOT NULL CHECK (id > 0),
    actor_user_id BIGINT NOT NULL CHECK (actor_user_id > 0),
    actor_role TEXT NOT NULL CHECK (actor_role IN ('admin','manager')),
    actor_username TEXT NOT NULL CHECK (length(actor_username) BETWEEN 1 AND 64),
    operation_kind TEXT NOT NULL,
    permission TEXT NOT NULL,
    boundary TEXT NOT NULL CHECK (boundary IN ('DATABASE_MUTATION','SENSITIVE_ACCESS','EXTERNAL_COMMAND')),
    target_kind TEXT NOT NULL,
    target_key TEXT NOT NULL CHECK (length(target_key) <= 4096),
    occurred_at BIGINT NOT NULL CHECK (occurred_at >= 0),
    revision BIGINT CHECK (revision >= 0),
    parent_operation_id BIGINT REFERENCES operation_audit(id),
    request_id TEXT,
    schema_version BIGINT NOT NULL CHECK (schema_version = 1),
    denied BOOLEAN NOT NULL,
    root_payload TEXT NOT NULL CHECK (length(root_payload) <= 16384),
    first_stage_sequence BIGINT NOT NULL DEFAULT 0 CHECK (first_stage_sequence = 0),
    CHECK (parent_operation_id IS NULL OR parent_operation_id <> id)
);
CREATE TABLE operation_audit_stage (
    operation_id BIGINT NOT NULL REFERENCES operation_audit(id),
    sequence BIGINT NOT NULL CHECK (sequence BETWEEN 0 AND 4294967295),
    phase TEXT NOT NULL CHECK (phase IN ('STARTED','COMMITTED','RUNTIME_SYNCHRONIZED','COMMITTED_SYNC_FAILED','ACCESS_AUTHORIZED','READ_STARTED','READ_COMPLETED','READ_INTERRUPTED','SUCCEEDED','FAILED','DENIED','UNKNOWN')),
    result TEXT NOT NULL CHECK (result IN ('ACCEPTED','COMMITTED','COMPLETED','AUTHORIZED','INTERRUPTED','CONFLICT','INVALID_INPUT','NOT_FOUND','FORBIDDEN','STORAGE_UNAVAILABLE','RUNTIME_SYNC_FAILED','TRANSPORT_FAILED','TIMED_OUT','CANCELLED','UNKNOWN')),
    occurred_at BIGINT NOT NULL CHECK (occurred_at >= 0),
    request_id TEXT,
    stage_payload TEXT NOT NULL CHECK (length(stage_payload) <= 4096),
    PRIMARY KEY (operation_id, sequence)
);
CREATE INDEX operation_audit_time ON operation_audit(occurred_at DESC, id DESC);
CREATE INDEX operation_audit_actor_time ON operation_audit(actor_user_id, occurred_at DESC, id DESC);
CREATE INDEX operation_audit_permission_time ON operation_audit(permission, occurred_at DESC, id DESC);
CREATE INDEX operation_audit_target_time ON operation_audit(target_kind, target_key, occurred_at DESC, id DESC);
CREATE INDEX operation_audit_parent ON operation_audit(parent_operation_id);
CREATE INDEX operation_audit_request ON operation_audit(request_id);
CREATE INDEX operation_audit_stage_result ON operation_audit_stage(result, occurred_at DESC, operation_id DESC);
ALTER TABLE operation_audit ADD CONSTRAINT operation_audit_first_stage
    FOREIGN KEY (id, first_stage_sequence) REFERENCES operation_audit_stage(operation_id, sequence) DEFERRABLE INITIALLY DEFERRED;
CREATE FUNCTION reject_operation_audit_mutation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION 'operation audit is append-only'; END $$;
CREATE TRIGGER operation_audit_immutable BEFORE UPDATE OR DELETE ON operation_audit
    FOR EACH ROW EXECUTE FUNCTION reject_operation_audit_mutation();
CREATE TRIGGER operation_audit_stage_immutable BEFORE UPDATE OR DELETE ON operation_audit_stage
    FOR EACH ROW EXECUTE FUNCTION reject_operation_audit_mutation();
