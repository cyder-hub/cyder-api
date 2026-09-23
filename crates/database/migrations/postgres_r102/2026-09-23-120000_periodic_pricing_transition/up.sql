-- Add V3/V18/V5 alongside immutable V2/V17/V4 history.
ALTER TABLE rate_card_version DROP CONSTRAINT rate_card_version_pricing_schema_version_check;
ALTER TABLE rate_card_version ADD CONSTRAINT rate_card_version_pricing_schema_version_check
    CHECK (pricing_schema_version IN (2,3));
ALTER TABLE rate_card_version ADD CONSTRAINT rate_card_version_digest_length_check
    CHECK (octet_length(canonical_sha256)=32);
ALTER TABLE request_record DROP CONSTRAINT request_record_evidence_schema_version_check;
ALTER TABLE request_record ADD CONSTRAINT request_record_evidence_schema_version_check
    CHECK (evidence_schema_version IN (17,18));
ALTER TABLE cost_fact DROP CONSTRAINT cost_fact_schema_version_check;
ALTER TABLE cost_fact ADD CONSTRAINT cost_fact_schema_version_check
    CHECK (schema_version IN (4,5));

CREATE TABLE pricing_schedule (
    id BIGINT PRIMARY KEY CHECK (id > 0), name_key TEXT NOT NULL UNIQUE, name TEXT NOT NULL,
    description TEXT, current_version_id BIGINT, revision BIGINT NOT NULL CHECK (revision >= 0),
    created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL, archived_at BIGINT,
    UNIQUE (id,current_version_id),
    CHECK (length(name_key) BETWEEN 1 AND 64), CHECK (length(name) BETWEEN 1 AND 120),
    CHECK (updated_at >= created_at), CHECK (archived_at IS NULL OR archived_at BETWEEN created_at AND updated_at)
);
CREATE TABLE pricing_schedule_version (
    id BIGINT PRIMARY KEY CHECK (id > 0), schedule_id BIGINT NOT NULL,
    version_no BIGINT NOT NULL CHECK (version_no > 0), effective_from BIGINT NOT NULL CHECK (effective_from >= 0),
    timezone TEXT NOT NULL CHECK (length(timezone) BETWEEN 1 AND 128),
    canonical_sha256 BYTEA NOT NULL CHECK (octet_length(canonical_sha256)=32),
    cancelled_at BIGINT, cancellation_reason TEXT, created_at BIGINT NOT NULL CHECK (created_at >= 0),
    UNIQUE (schedule_id,version_no), UNIQUE (schedule_id,id), UNIQUE (schedule_id,id,canonical_sha256),
    FOREIGN KEY (schedule_id) REFERENCES pricing_schedule(id) ON DELETE RESTRICT,
    CHECK (created_at <= effective_from),
    CHECK ((cancelled_at IS NULL AND cancellation_reason IS NULL) OR
           (cancelled_at IS NOT NULL AND cancellation_reason IS NOT NULL AND
            cancelled_at >= created_at AND cancelled_at < effective_from AND length(cancellation_reason) BETWEEN 1 AND 500))
);
ALTER TABLE pricing_schedule ADD CONSTRAINT fk_pricing_schedule_current_version
    FOREIGN KEY (id,current_version_id) REFERENCES pricing_schedule_version(schedule_id,id)
    DEFERRABLE INITIALLY DEFERRED;
CREATE INDEX idx_pricing_schedule_version_effective ON pricing_schedule_version(schedule_id,effective_from);

CREATE TABLE pricing_schedule_rule (
    schedule_version_id BIGINT NOT NULL, rule_key TEXT NOT NULL, name TEXT NOT NULL,
    day_kind TEXT NOT NULL CHECK (day_kind IN ('EVERY_DAY','MONDAY_TO_FRIDAY','SATURDAY_AND_SUNDAY')),
    PRIMARY KEY (schedule_version_id,rule_key),
    FOREIGN KEY (schedule_version_id) REFERENCES pricing_schedule_version(id) ON DELETE RESTRICT,
    CHECK (length(rule_key) BETWEEN 1 AND 64), CHECK (length(name) BETWEEN 1 AND 120)
);
CREATE TABLE pricing_schedule_interval (
    schedule_version_id BIGINT NOT NULL, rule_key TEXT NOT NULL,
    start_minute BIGINT NOT NULL CHECK (start_minute BETWEEN 0 AND 1439),
    end_minute BIGINT NOT NULL CHECK (end_minute BETWEEN 1 AND 1440),
    PRIMARY KEY (schedule_version_id,rule_key,start_minute,end_minute),
    FOREIGN KEY (schedule_version_id,rule_key) REFERENCES pricing_schedule_rule(schedule_version_id,rule_key) ON DELETE RESTRICT,
    CHECK (start_minute < end_minute)
);
CREATE TABLE pricing_schedule_include_date (
    schedule_version_id BIGINT NOT NULL, date TEXT NOT NULL, rule_key TEXT NOT NULL,
    PRIMARY KEY (schedule_version_id,date),
    FOREIGN KEY (schedule_version_id,rule_key) REFERENCES pricing_schedule_rule(schedule_version_id,rule_key) ON DELETE RESTRICT,
    CHECK (date ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$')
);
CREATE TABLE pricing_schedule_exclude_date (
    schedule_version_id BIGINT NOT NULL, date TEXT NOT NULL,
    PRIMARY KEY (schedule_version_id,date),
    FOREIGN KEY (schedule_version_id) REFERENCES pricing_schedule_version(id) ON DELETE RESTRICT,
    CHECK (date ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$')
);

CREATE TABLE rate_card_schedule_ref (
    rate_card_version_id BIGINT PRIMARY KEY, rate_card_id BIGINT NOT NULL,
    schedule_id BIGINT NOT NULL,
    UNIQUE (rate_card_version_id,schedule_id),
    FOREIGN KEY (rate_card_id,rate_card_version_id) REFERENCES rate_card_version(rate_card_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (schedule_id) REFERENCES pricing_schedule(id) ON DELETE RESTRICT
);
CREATE UNIQUE INDEX uq_cost_component_rate_card_identity
ON cost_component(request_record_id,component_ordinal,rate_card_id,rate_card_version_id);
CREATE TABLE cost_component_schedule_ref (
    request_record_id BIGINT NOT NULL, component_ordinal BIGINT NOT NULL,
    rate_card_id BIGINT NOT NULL, rate_card_version_id BIGINT NOT NULL,
    schedule_id BIGINT NOT NULL, schedule_version_id BIGINT NOT NULL,
    schedule_sha256 BYTEA NOT NULL CHECK (octet_length(schedule_sha256)=32),
    matched BOOLEAN NOT NULL,
    PRIMARY KEY (request_record_id,component_ordinal),
    FOREIGN KEY (request_record_id,component_ordinal,rate_card_id,rate_card_version_id)
        REFERENCES cost_component(request_record_id,component_ordinal,rate_card_id,rate_card_version_id) ON DELETE RESTRICT,
    FOREIGN KEY (rate_card_version_id,schedule_id) REFERENCES rate_card_schedule_ref(rate_card_version_id,schedule_id) ON DELETE RESTRICT,
    FOREIGN KEY (schedule_id,schedule_version_id,schedule_sha256)
        REFERENCES pricing_schedule_version(schedule_id,id,canonical_sha256) ON DELETE RESTRICT
);

CREATE FUNCTION guard_pricing_schedule_version_mutation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN RAISE EXCEPTION 'pricing_schedule_version is immutable'; END IF;
    IF OLD.cancelled_at IS NOT NULL OR NEW.id IS DISTINCT FROM OLD.id
       OR NEW.schedule_id IS DISTINCT FROM OLD.schedule_id OR NEW.version_no IS DISTINCT FROM OLD.version_no
       OR NEW.effective_from IS DISTINCT FROM OLD.effective_from OR NEW.timezone IS DISTINCT FROM OLD.timezone
       OR NEW.canonical_sha256 IS DISTINCT FROM OLD.canonical_sha256 OR NEW.created_at IS DISTINCT FROM OLD.created_at
       OR NEW.cancelled_at IS NULL OR NEW.cancellation_reason IS NULL THEN
        RAISE EXCEPTION 'pricing_schedule_version content is immutable';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_pricing_schedule_version_immutable BEFORE UPDATE OR DELETE ON pricing_schedule_version
FOR EACH ROW EXECUTE FUNCTION guard_pricing_schedule_version_mutation();

CREATE FUNCTION guard_immutable_pricing_schedule_child() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION 'published pricing schedule content is immutable'; END $$;
CREATE TRIGGER trg_pricing_schedule_rule_immutable BEFORE UPDATE OR DELETE ON pricing_schedule_rule
FOR EACH ROW EXECUTE FUNCTION guard_immutable_pricing_schedule_child();
CREATE TRIGGER trg_pricing_schedule_interval_immutable BEFORE UPDATE OR DELETE ON pricing_schedule_interval
FOR EACH ROW EXECUTE FUNCTION guard_immutable_pricing_schedule_child();
CREATE TRIGGER trg_pricing_schedule_include_immutable BEFORE UPDATE OR DELETE ON pricing_schedule_include_date
FOR EACH ROW EXECUTE FUNCTION guard_immutable_pricing_schedule_child();
CREATE TRIGGER trg_pricing_schedule_exclude_immutable BEFORE UPDATE OR DELETE ON pricing_schedule_exclude_date
FOR EACH ROW EXECUTE FUNCTION guard_immutable_pricing_schedule_child();

CREATE FUNCTION guard_sealed_pricing_schedule_insert() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM pricing_schedule_version v JOIN pricing_schedule s ON s.id=v.schedule_id
               JOIN pricing_schedule_version current ON current.id=s.current_version_id
               WHERE v.id=NEW.schedule_version_id AND current.version_no >= v.version_no) THEN
        RAISE EXCEPTION 'pricing_schedule_version is already published';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_pricing_schedule_rule_sealed_insert BEFORE INSERT ON pricing_schedule_rule
FOR EACH ROW EXECUTE FUNCTION guard_sealed_pricing_schedule_insert();
CREATE TRIGGER trg_pricing_schedule_interval_sealed_insert BEFORE INSERT ON pricing_schedule_interval
FOR EACH ROW EXECUTE FUNCTION guard_sealed_pricing_schedule_insert();
CREATE TRIGGER trg_pricing_schedule_include_sealed_insert BEFORE INSERT ON pricing_schedule_include_date
FOR EACH ROW EXECUTE FUNCTION guard_sealed_pricing_schedule_insert();
CREATE TRIGGER trg_pricing_schedule_exclude_sealed_insert BEFORE INSERT ON pricing_schedule_exclude_date
FOR EACH ROW EXECUTE FUNCTION guard_sealed_pricing_schedule_insert();

CREATE FUNCTION guard_rate_card_schedule_ref_insert() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM rate_card_version WHERE id=NEW.rate_card_version_id
                   AND rate_card_id=NEW.rate_card_id AND pricing_schema_version=3) THEN
        RAISE EXCEPTION 'schedule reference requires Rate Card V3';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_rate_card_schedule_ref_v3 BEFORE INSERT ON rate_card_schedule_ref
FOR EACH ROW EXECUTE FUNCTION guard_rate_card_schedule_ref_insert();
CREATE TRIGGER trg_rate_card_schedule_ref_immutable BEFORE UPDATE OR DELETE ON rate_card_schedule_ref
FOR EACH ROW EXECUTE FUNCTION guard_immutable_pricing_schedule_child();
CREATE FUNCTION guard_v3_price_profile() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.timezone IS NOT NULL AND EXISTS (SELECT 1 FROM rate_card_version WHERE id=NEW.rate_card_version_id AND pricing_schema_version=3) THEN
        RAISE EXCEPTION 'Rate Card V3 profile cannot carry a timezone';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_v3_profile_no_timezone BEFORE INSERT ON rate_price_profile
FOR EACH ROW EXECUTE FUNCTION guard_v3_price_profile();
CREATE FUNCTION guard_v3_legacy_window() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM rate_price_profile p JOIN rate_card_version v ON v.id=p.rate_card_version_id
               WHERE p.id=NEW.price_profile_id AND v.pricing_schema_version=3) THEN
        RAISE EXCEPTION 'Rate Card V3 cannot carry legacy windows';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_v3_no_legacy_window BEFORE INSERT ON rate_schedule_window
FOR EACH ROW EXECUTE FUNCTION guard_v3_legacy_window();

CREATE FUNCTION guard_cost_fact_evidence_version() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM request_record r WHERE r.record_id=NEW.request_record_id
                   AND ((r.evidence_schema_version=17 AND NEW.schema_version=4) OR
                        (r.evidence_schema_version=18 AND NEW.schema_version=5))) THEN
        RAISE EXCEPTION 'CostFact schema does not match Evidence';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_cost_fact_matches_evidence BEFORE INSERT ON cost_fact
FOR EACH ROW EXECUTE FUNCTION guard_cost_fact_evidence_version();
CREATE FUNCTION guard_cost_component_schedule_ref_v5() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM cost_fact f JOIN rate_card_version v ON v.id=NEW.rate_card_version_id
                   WHERE f.request_record_id=NEW.request_record_id AND f.schema_version=5
                     AND v.pricing_schema_version=3) THEN
        RAISE EXCEPTION 'schedule cost reference requires CostFact V5 and Rate Card V3';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_cost_component_schedule_ref_v5 BEFORE INSERT ON cost_component_schedule_ref
FOR EACH ROW EXECUTE FUNCTION guard_cost_component_schedule_ref_v5();
CREATE TRIGGER trg_cost_component_schedule_ref_immutable BEFORE UPDATE OR DELETE ON cost_component_schedule_ref
FOR EACH ROW EXECUTE FUNCTION guard_immutable_pricing_schedule_child();
