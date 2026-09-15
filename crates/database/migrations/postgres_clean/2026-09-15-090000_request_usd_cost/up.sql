CREATE TABLE request_record_usd_initial (
    request_record_id BIGINT PRIMARY KEY CHECK (request_record_id > 0),
    payload_schema_version INTEGER NOT NULL CHECK (payload_schema_version > 0),
    payload TEXT NOT NULL CHECK (octet_length(payload) BETWEEN 1 AND 16384),
    payload_sha256 BYTEA NOT NULL CHECK (octet_length(payload_sha256) = 32),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE TABLE cost_usd_backfill_run (
    run_id TEXT PRIMARY KEY CHECK (length(run_id) = 36),
    status TEXT NOT NULL CHECK (status IN ('RUNNING', 'COMPLETED', 'INTERRUPTED', 'FAILED')),
    scan_upper_created_at BIGINT NOT NULL CHECK (scan_upper_created_at >= 0),
    scan_upper_request_record_id BIGINT NOT NULL CHECK (scan_upper_request_record_id > 0),
    cursor_created_at BIGINT CHECK (cursor_created_at IS NULL OR cursor_created_at >= 0),
    cursor_request_record_id BIGINT CHECK (cursor_request_record_id IS NULL OR cursor_request_record_id > 0),
    scanned_count BIGINT NOT NULL CHECK (scanned_count >= 0),
    succeeded_count BIGINT NOT NULL CHECK (succeeded_count >= 0),
    skipped_count BIGINT NOT NULL CHECK (skipped_count >= 0),
    failed_count BIGINT NOT NULL CHECK (failed_count >= 0),
    started_at BIGINT NOT NULL CHECK (started_at >= 0),
    finished_at BIGINT CHECK (finished_at IS NULL OR finished_at >= started_at),
    error_code TEXT CHECK (error_code IS NULL OR length(error_code) BETWEEN 1 AND 128),
    updated_at BIGINT NOT NULL CHECK (updated_at >= started_at),
    CHECK ((cursor_created_at IS NULL) = (cursor_request_record_id IS NULL)),
    CHECK ((status = 'RUNNING' AND finished_at IS NULL) OR (status <> 'RUNNING' AND finished_at IS NOT NULL)),
    CHECK (status = 'FAILED' OR error_code IS NULL)
);
CREATE UNIQUE INDEX idx_cost_usd_backfill_one_running
    ON cost_usd_backfill_run(status) WHERE status = 'RUNNING';
CREATE INDEX idx_cost_usd_backfill_status_updated
    ON cost_usd_backfill_run(status, updated_at, run_id);

CREATE TABLE cost_usd_fact (
    request_record_id BIGINT PRIMARY KEY CHECK (request_record_id > 0),
    schema_version INTEGER NOT NULL CHECK (schema_version = 1),
    source_coverage TEXT NOT NULL CHECK (source_coverage IN ('COMPLETE', 'PARTIAL')),
    source_currency_code TEXT NOT NULL CHECK (source_currency_code IN ('CNY', 'USD', 'JPY', 'EUR', 'GBP')),
    source_amount_picos BIGINT NOT NULL CHECK (source_amount_picos >= 0),
    pricing_at BIGINT NOT NULL CHECK (pricing_at >= 0),
    source_input_fingerprint BYTEA NOT NULL CHECK (octet_length(source_input_fingerprint) = 32),
    source_detail_sha256 BYTEA NOT NULL CHECK (octet_length(source_detail_sha256) = 32),
    fx_rate_fact_id BIGINT CHECK (fx_rate_fact_id IS NULL OR fx_rate_fact_id > 0),
    fx_rate_observation_id BIGINT CHECK (fx_rate_observation_id IS NULL OR fx_rate_observation_id > 0),
    fx_rate_derivation TEXT CHECK (fx_rate_derivation IS NULL OR fx_rate_derivation IN ('DIRECT', 'INVERSE', 'CROSS')),
    fx_rate_provider TEXT CHECK (fx_rate_provider IS NULL OR fx_rate_provider = 'ECB'),
    fx_rate_numerator BIGINT NOT NULL CHECK (fx_rate_numerator > 0),
    fx_rate_denominator BIGINT NOT NULL CHECK (fx_rate_denominator > 0),
    fx_published_at BIGINT CHECK (fx_published_at IS NULL OR fx_published_at >= 0),
    fx_observed_at BIGINT CHECK (fx_observed_at IS NULL OR fx_observed_at >= 0),
    fx_effective_at BIGINT CHECK (fx_effective_at IS NULL OR fx_effective_at >= 0),
    usd_amount_picos BIGINT NOT NULL CHECK (usd_amount_picos >= 0),
    capture_source TEXT NOT NULL CHECK (capture_source IN ('REALTIME', 'HISTORICAL_BACKFILL')),
    created_at BIGINT NOT NULL CHECK (created_at >= 0),
    FOREIGN KEY (request_record_id) REFERENCES cost_fact(request_record_id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (fx_rate_fact_id) REFERENCES fx_rate_fact(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    FOREIGN KEY (fx_rate_observation_id) REFERENCES fx_rate_observation(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    CHECK ((source_currency_code = 'USD'
        AND fx_rate_fact_id IS NULL AND fx_rate_observation_id IS NULL
        AND fx_rate_derivation IS NULL AND fx_rate_provider IS NULL
        AND fx_published_at IS NULL AND fx_observed_at IS NULL AND fx_effective_at IS NULL
        AND fx_rate_numerator = 1 AND fx_rate_denominator = 1)
        OR
        (source_currency_code <> 'USD'
        AND fx_rate_fact_id IS NOT NULL AND fx_rate_observation_id IS NOT NULL
        AND fx_rate_derivation IS NOT NULL
        AND fx_observed_at IS NOT NULL AND fx_effective_at IS NOT NULL
        AND fx_effective_at <= pricing_at AND fx_observed_at <= pricing_at
        AND (fx_published_at IS NULL OR fx_published_at <= fx_observed_at))),
    CHECK ((fx_rate_fact_id IS NULL) = (fx_rate_observation_id IS NULL)),
    CHECK ((fx_rate_derivation IS NULL) = (fx_rate_fact_id IS NULL)),
    CHECK ((fx_rate_provider IS NULL OR fx_rate_observation_id IS NOT NULL))
);
CREATE INDEX idx_cost_usd_fact_source_time
    ON cost_usd_fact(source_currency_code, pricing_at, request_record_id);
CREATE INDEX idx_cost_usd_fact_created
    ON cost_usd_fact(created_at, request_record_id);
CREATE INDEX idx_cost_fact_created_request
    ON cost_fact(created_at, request_record_id);

CREATE FUNCTION enforce_cost_usd_fact_source_matches() RETURNS trigger AS $$
BEGIN
    IF NOT EXISTS (
        SELECT 1
        FROM cost_fact AS cost
        WHERE cost.request_record_id = NEW.request_record_id
          AND cost.input_fingerprint = NEW.source_input_fingerprint
          AND cost.detail_sha256 = NEW.source_detail_sha256
          AND cost.pricing_at = NEW.pricing_at
          AND cost.currency_code = NEW.source_currency_code
          AND ((NEW.source_coverage = 'COMPLETE'
                AND cost.rating_status = 'RATED'
                AND cost.calculated_amount_picos = NEW.source_amount_picos
                AND cost.known_subtotal_amount_picos IS NULL)
            OR (NEW.source_coverage = 'PARTIAL'
                AND cost.rating_status = 'PARTIALLY_RATED'
                AND cost.calculated_amount_picos IS NULL
                AND cost.known_subtotal_amount_picos = NEW.source_amount_picos))
    ) THEN
        RAISE EXCEPTION 'USD fact source does not match CostFact';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER trg_cost_usd_fact_source_matches
BEFORE INSERT ON cost_usd_fact
FOR EACH ROW EXECUTE FUNCTION enforce_cost_usd_fact_source_matches();

CREATE FUNCTION enforce_cost_usd_fact_fx_matches() RETURNS trigger AS $$
BEGIN
    IF NEW.source_currency_code <> 'USD' AND NOT EXISTS (
        SELECT 1
        FROM fx_rate_fact AS fact
        JOIN fx_rate_observation AS observation ON observation.id = fact.observation_id
        WHERE fact.id = NEW.fx_rate_fact_id
          AND fact.observation_id = NEW.fx_rate_observation_id
          AND fact.base_currency = NEW.source_currency_code
          AND fact.quote_currency = 'USD'
          AND fact.rate_numerator = NEW.fx_rate_numerator
          AND fact.rate_denominator = NEW.fx_rate_denominator
          AND fact.derivation = NEW.fx_rate_derivation
          AND fact.effective_at = NEW.fx_effective_at
          AND observation.observed_at = NEW.fx_observed_at
          AND observation.provider IS NOT DISTINCT FROM NEW.fx_rate_provider
          AND observation.published_at IS NOT DISTINCT FROM NEW.fx_published_at
    ) THEN
        RAISE EXCEPTION 'USD fact FX snapshot does not match FX fact';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER trg_cost_usd_fact_fx_matches
BEFORE INSERT ON cost_usd_fact
FOR EACH ROW EXECUTE FUNCTION enforce_cost_usd_fact_fx_matches();

CREATE FUNCTION enforce_cost_usd_fact_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'cost_usd_fact is immutable';
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER trg_immutable_cost_usd_fact
BEFORE UPDATE OR DELETE ON cost_usd_fact
FOR EACH ROW EXECUTE FUNCTION enforce_cost_usd_fact_immutable();

CREATE FUNCTION enforce_request_usd_initial_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'request_record_usd_initial is immutable';
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER trg_immutable_request_usd_initial
BEFORE UPDATE OR DELETE ON request_record_usd_initial
FOR EACH ROW EXECUTE FUNCTION enforce_request_usd_initial_immutable();
