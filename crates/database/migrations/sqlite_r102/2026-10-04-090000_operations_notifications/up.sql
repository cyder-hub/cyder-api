-- Durable operations notifications. No source or financial facts are rewritten.
CREATE TABLE operations_notification_settings (
    id BIGINT PRIMARY KEY NOT NULL CHECK (id = 1),
    revision BIGINT NOT NULL CHECK (revision > 0),
    settings_payload TEXT NOT NULL CHECK (length(settings_payload) <= 262144),
    secrets_payload TEXT NOT NULL CHECK (length(secrets_payload) <= 65536),
    updated_at BIGINT NOT NULL CHECK (updated_at >= 0)
);
INSERT INTO operations_notification_settings VALUES
(1,1,'{"revision":1,"webhook":{"enabled":false,"endpoint_configured":false,"signing_key_configured":false},"smtp":null,"rules":[]}','{}',0);
CREATE TABLE operations_notification_gate (
    id BIGINT PRIMARY KEY NOT NULL CHECK (id = 1),
    pending_count BIGINT NOT NULL CHECK (pending_count BETWEEN 0 AND 10000),
    dispatching_count BIGINT NOT NULL CHECK (dispatching_count BETWEEN 0 AND 4),
    scan_due_at BIGINT NOT NULL DEFAULT 0 CHECK (scan_due_at >= 0),
    scan_id BIGINT NOT NULL DEFAULT 0 CHECK (scan_id >= 0)
);
INSERT INTO operations_notification_gate VALUES (1,0,0,0,0);
CREATE TABLE operations_event (
    id BIGINT PRIMARY KEY NOT NULL CHECK (id > 0),
    event_key TEXT NOT NULL CHECK (length(event_key) <= 2048),
    version BIGINT NOT NULL CHECK (version > 0),
    row_revision BIGINT NOT NULL CHECK (row_revision > 0),
    lifecycle TEXT NOT NULL CHECK (lifecycle IN ('ACTIVE','RECOVERED','CLOSED_BY_CONFIGURATION')),
    observation TEXT NOT NULL CHECK (observation IN ('FRESH','NO_SAMPLES','UNAVAILABLE','BUILDING')),
    occurred_at BIGINT NOT NULL CHECK (occurred_at >= 0),
    last_seen BIGINT NOT NULL CHECK (last_seen >= occurred_at),
    terminal_at BIGINT CHECK (terminal_at >= occurred_at),
    event_payload TEXT NOT NULL CHECK (length(event_payload) <= 16384),
    next_notification_sequence BIGINT NOT NULL DEFAULT 1 CHECK (next_notification_sequence > 0),
    CHECK ((lifecycle='ACTIVE' AND terminal_at IS NULL) OR (lifecycle<>'ACTIVE' AND terminal_at IS NOT NULL))
);
CREATE UNIQUE INDEX operations_event_active_key ON operations_event(event_key) WHERE lifecycle='ACTIVE';
CREATE INDEX operations_event_history ON operations_event(occurred_at DESC,id DESC);
CREATE INDEX operations_event_retention ON operations_event(lifecycle,terminal_at,id);
CREATE TABLE operations_event_stage (
    event_id BIGINT NOT NULL REFERENCES operations_event(id) ON DELETE CASCADE,
    sequence BIGINT NOT NULL CHECK (sequence > 0),
    lifecycle TEXT NOT NULL CHECK (lifecycle IN ('ACTIVE','RECOVERED','CLOSED_BY_CONFIGURATION')),
    occurred_at BIGINT NOT NULL CHECK (occurred_at >= 0),
    PRIMARY KEY(event_id,sequence)
);
CREATE TABLE operations_notification_admission (
    id BIGINT PRIMARY KEY NOT NULL CHECK (id > 0),
    event_id BIGINT REFERENCES operations_event(id) ON DELETE CASCADE,
    event_version BIGINT,
    phase TEXT NOT NULL CHECK (phase IN ('FIRST','REPEAT','RECOVERY','RESEND','TEST')),
    notice_sequence BIGINT NOT NULL CHECK (notice_sequence > 0),
    settings_revision BIGINT NOT NULL CHECK (settings_revision > 0),
    destination_key TEXT NOT NULL CHECK (length(destination_key) <= 1024),
    decision TEXT NOT NULL CHECK (decision IN ('QUEUED','SILENCED','UNCONFIGURED','DISABLED','BACKPRESSURE','RECURSIVE_DELIVERY_FAILURE')),
    occurred_at BIGINT NOT NULL CHECK (occurred_at >= 0),
    CHECK ((event_id IS NULL AND event_version IS NULL AND phase='TEST') OR (event_id IS NOT NULL AND event_version>0 AND phase<>'TEST')),
    UNIQUE(event_id,event_version,phase,notice_sequence,settings_revision,destination_key)
);
CREATE TABLE operations_notification_outbox (
    id BIGINT PRIMARY KEY NOT NULL REFERENCES operations_notification_admission(id) ON DELETE CASCADE,
    event_id BIGINT REFERENCES operations_event(id),
    settings_revision BIGINT NOT NULL CHECK (settings_revision > 0),
    state TEXT NOT NULL CHECK (state IN ('PENDING','DISPATCHING','RETRY_PENDING','ACCEPTED','FAILED','EXPIRED','SUPERSEDED','CANCELLED')),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    expires_at BIGINT NOT NULL CHECK (expires_at = created_at + 86400000),
    next_attempt_at BIGINT NOT NULL CHECK (next_attempt_at >= created_at AND next_attempt_at <= expires_at),
    lease_token BIGINT CHECK (lease_token > 0),
    lease_until BIGINT,
    terminal_at BIGINT CHECK (terminal_at >= created_at),
    job_payload TEXT NOT NULL CHECK (length(job_payload) <= 16384),
    CHECK ((state='DISPATCHING' AND lease_token IS NOT NULL AND lease_until IS NOT NULL) OR (state<>'DISPATCHING' AND lease_token IS NULL AND lease_until IS NULL)),
    CHECK ((state IN ('PENDING','DISPATCHING','RETRY_PENDING') AND terminal_at IS NULL) OR (state NOT IN ('PENDING','DISPATCHING','RETRY_PENDING') AND terminal_at IS NOT NULL))
);
CREATE INDEX operations_notification_due ON operations_notification_outbox(state,next_attempt_at,id);
CREATE INDEX operations_notification_lease ON operations_notification_outbox(state,lease_until,id);
CREATE INDEX operations_notification_event ON operations_notification_outbox(event_id,state,id);
CREATE INDEX operations_notification_terminal ON operations_notification_outbox(terminal_at,id);
CREATE TABLE operations_notification_attempt (
    id BIGINT PRIMARY KEY NOT NULL CHECK (id > 0),
    notification_id BIGINT NOT NULL REFERENCES operations_notification_outbox(id) ON DELETE CASCADE,
    attempt_number BIGINT NOT NULL CHECK (attempt_number BETWEEN 1 AND 5),
    started_at BIGINT NOT NULL CHECK (started_at >= 0),
    finished_at BIGINT CHECK (finished_at >= started_at),
    outcome TEXT CHECK (outcome IN ('ACCEPTED','RETRYABLE','PERMANENT_FAILURE','UNKNOWN')),
    result_payload TEXT CHECK (length(result_payload) <= 1024),
    CHECK ((finished_at IS NULL AND outcome IS NULL) OR (finished_at IS NOT NULL AND outcome IS NOT NULL)),
    UNIQUE(notification_id,attempt_number)
);
