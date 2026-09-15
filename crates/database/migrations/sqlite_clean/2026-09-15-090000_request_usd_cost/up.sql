CREATE TABLE request_record_usd_initial (
    request_record_id INTEGER PRIMARY KEY CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    payload_schema_version INTEGER NOT NULL CHECK (typeof(payload_schema_version) = 'integer' AND payload_schema_version > 0),
    payload TEXT NOT NULL CHECK (length(CAST(payload AS BLOB)) BETWEEN 1 AND 16384),
    payload_sha256 BLOB NOT NULL CHECK (typeof(payload_sha256) = 'blob' AND length(payload_sha256) = 32),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
    FOREIGN KEY (request_record_id) REFERENCES request_record(record_id) ON DELETE CASCADE ON UPDATE RESTRICT
);

CREATE TABLE cost_usd_backfill_run (
    run_id TEXT PRIMARY KEY CHECK (length(run_id) = 36),
    status TEXT NOT NULL CHECK (status IN ('RUNNING', 'COMPLETED', 'INTERRUPTED', 'FAILED')),
    scan_upper_created_at INTEGER NOT NULL CHECK (typeof(scan_upper_created_at) = 'integer' AND scan_upper_created_at >= 0),
    scan_upper_request_record_id INTEGER NOT NULL CHECK (typeof(scan_upper_request_record_id) = 'integer' AND scan_upper_request_record_id > 0),
    cursor_created_at INTEGER CHECK (cursor_created_at IS NULL OR (typeof(cursor_created_at) = 'integer' AND cursor_created_at >= 0)),
    cursor_request_record_id INTEGER CHECK (cursor_request_record_id IS NULL OR (typeof(cursor_request_record_id) = 'integer' AND cursor_request_record_id > 0)),
    scanned_count INTEGER NOT NULL CHECK (typeof(scanned_count) = 'integer' AND scanned_count >= 0),
    succeeded_count INTEGER NOT NULL CHECK (typeof(succeeded_count) = 'integer' AND succeeded_count >= 0),
    skipped_count INTEGER NOT NULL CHECK (typeof(skipped_count) = 'integer' AND skipped_count >= 0),
    failed_count INTEGER NOT NULL CHECK (typeof(failed_count) = 'integer' AND failed_count >= 0),
    started_at INTEGER NOT NULL CHECK (typeof(started_at) = 'integer' AND started_at >= 0),
    finished_at INTEGER CHECK (finished_at IS NULL OR (typeof(finished_at) = 'integer' AND finished_at >= started_at)),
    error_code TEXT CHECK (error_code IS NULL OR length(error_code) BETWEEN 1 AND 128),
    updated_at INTEGER NOT NULL CHECK (typeof(updated_at) = 'integer' AND updated_at >= started_at),
    CHECK ((cursor_created_at IS NULL) = (cursor_request_record_id IS NULL)),
    CHECK ((status = 'RUNNING' AND finished_at IS NULL) OR (status <> 'RUNNING' AND finished_at IS NOT NULL)),
    CHECK (status = 'FAILED' OR error_code IS NULL)
);
CREATE UNIQUE INDEX idx_cost_usd_backfill_one_running
    ON cost_usd_backfill_run(status) WHERE status = 'RUNNING';
CREATE INDEX idx_cost_usd_backfill_status_updated
    ON cost_usd_backfill_run(status, updated_at, run_id);

CREATE TABLE cost_usd_fact (
    request_record_id INTEGER PRIMARY KEY CHECK (typeof(request_record_id) = 'integer' AND request_record_id > 0),
    schema_version INTEGER NOT NULL CHECK (typeof(schema_version) = 'integer' AND schema_version = 1),
    source_coverage TEXT NOT NULL CHECK (source_coverage IN ('COMPLETE', 'PARTIAL')),
    source_currency_code TEXT NOT NULL CHECK (source_currency_code IN ('CNY', 'USD', 'JPY', 'EUR', 'GBP')),
    source_amount_picos INTEGER NOT NULL CHECK (typeof(source_amount_picos) = 'integer' AND source_amount_picos >= 0),
    pricing_at INTEGER NOT NULL CHECK (typeof(pricing_at) = 'integer' AND pricing_at >= 0),
    source_input_fingerprint BLOB NOT NULL CHECK (typeof(source_input_fingerprint) = 'blob' AND length(source_input_fingerprint) = 32),
    source_detail_sha256 BLOB NOT NULL CHECK (typeof(source_detail_sha256) = 'blob' AND length(source_detail_sha256) = 32),
    fx_rate_fact_id INTEGER CHECK (fx_rate_fact_id IS NULL OR (typeof(fx_rate_fact_id) = 'integer' AND fx_rate_fact_id > 0)),
    fx_rate_observation_id INTEGER CHECK (fx_rate_observation_id IS NULL OR (typeof(fx_rate_observation_id) = 'integer' AND fx_rate_observation_id > 0)),
    fx_rate_derivation TEXT CHECK (fx_rate_derivation IS NULL OR fx_rate_derivation IN ('DIRECT', 'INVERSE', 'CROSS')),
    fx_rate_provider TEXT CHECK (fx_rate_provider IS NULL OR fx_rate_provider = 'ECB'),
    fx_rate_numerator INTEGER NOT NULL CHECK (typeof(fx_rate_numerator) = 'integer' AND fx_rate_numerator > 0),
    fx_rate_denominator INTEGER NOT NULL CHECK (typeof(fx_rate_denominator) = 'integer' AND fx_rate_denominator > 0),
    fx_published_at INTEGER CHECK (fx_published_at IS NULL OR (typeof(fx_published_at) = 'integer' AND fx_published_at >= 0)),
    fx_observed_at INTEGER CHECK (fx_observed_at IS NULL OR (typeof(fx_observed_at) = 'integer' AND fx_observed_at >= 0)),
    fx_effective_at INTEGER CHECK (fx_effective_at IS NULL OR (typeof(fx_effective_at) = 'integer' AND fx_effective_at >= 0)),
    usd_amount_picos INTEGER NOT NULL CHECK (typeof(usd_amount_picos) = 'integer' AND usd_amount_picos >= 0),
    capture_source TEXT NOT NULL CHECK (capture_source IN ('REALTIME', 'HISTORICAL_BACKFILL')),
    created_at INTEGER NOT NULL CHECK (typeof(created_at) = 'integer' AND created_at >= 0),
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

CREATE TRIGGER trg_cost_usd_fact_source_matches
BEFORE INSERT ON cost_usd_fact
FOR EACH ROW
WHEN NOT EXISTS (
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
)
BEGIN
    SELECT RAISE(ABORT, 'USD fact source does not match CostFact');
END;

CREATE TRIGGER trg_cost_usd_fact_fx_matches
BEFORE INSERT ON cost_usd_fact
FOR EACH ROW
WHEN NEW.source_currency_code <> 'USD'
 AND NOT EXISTS (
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
      AND ((NEW.fx_rate_provider IS NULL AND observation.provider IS NULL)
        OR NEW.fx_rate_provider = observation.provider)
      AND ((NEW.fx_published_at IS NULL AND observation.published_at IS NULL)
        OR NEW.fx_published_at = observation.published_at)
)
BEGIN
    SELECT RAISE(ABORT, 'USD fact FX snapshot does not match FX fact');
END;

CREATE TRIGGER trg_immutable_request_usd_initial_update
BEFORE UPDATE ON request_record_usd_initial
BEGIN SELECT RAISE(ABORT, 'request_record_usd_initial is immutable'); END;
CREATE TRIGGER trg_immutable_request_usd_initial_delete
BEFORE DELETE ON request_record_usd_initial
BEGIN SELECT RAISE(ABORT, 'request_record_usd_initial is immutable'); END;
CREATE TRIGGER trg_immutable_cost_usd_fact_update
BEFORE UPDATE ON cost_usd_fact
BEGIN SELECT RAISE(ABORT, 'cost_usd_fact is immutable'); END;
CREATE TRIGGER trg_immutable_cost_usd_fact_delete
BEFORE DELETE ON cost_usd_fact
BEGIN SELECT RAISE(ABORT, 'cost_usd_fact is immutable'); END;
