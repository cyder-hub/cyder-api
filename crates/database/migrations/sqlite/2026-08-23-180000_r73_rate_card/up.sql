CREATE TABLE rate_card (
    id BIGINT PRIMARY KEY NOT NULL
        CONSTRAINT chk_rate_card_id CHECK (id > 0),
    name TEXT NOT NULL
        CONSTRAINT chk_rate_card_name CHECK (
            length(trim(name)) BETWEEN 1 AND 120
        ),
    name_key TEXT NOT NULL UNIQUE
        CONSTRAINT chk_rate_card_name_key CHECK (
            length(name_key) >= 1
        ),
    description TEXT
        CONSTRAINT chk_rate_card_description CHECK (
            description IS NULL OR length(description) <= 1000
        ),
    model_kind TEXT NOT NULL
        CONSTRAINT chk_rate_card_model_kind CHECK (
            model_kind IN ('CHAT', 'EMBEDDING', 'RERANK')
        ),
    currency_code TEXT NOT NULL
        CONSTRAINT chk_rate_card_currency CHECK (
            length(currency_code) = 3
            AND currency_code = upper(currency_code)
            AND currency_code NOT GLOB '*[^A-Z]*'
            AND currency_code NOT IN ('XTS', 'XXX')
        ),
    state TEXT NOT NULL
        CONSTRAINT chk_rate_card_state CHECK (state IN ('ACTIVE', 'ARCHIVED')),
    revision BIGINT NOT NULL
        CONSTRAINT chk_rate_card_revision CHECK (revision >= 0),
    created_at BIGINT NOT NULL
        CONSTRAINT chk_rate_card_created_at CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL
        CONSTRAINT chk_rate_card_updated_at CHECK (
            updated_at >= 0 AND updated_at >= created_at
        )
);

CREATE INDEX idx_rate_card_filter
    ON rate_card (state, model_kind, currency_code);
CREATE INDEX idx_rate_card_updated
    ON rate_card (updated_at DESC, id DESC);

CREATE TABLE rate_card_version (
    id BIGINT PRIMARY KEY NOT NULL
        CONSTRAINT chk_rate_card_version_id CHECK (id > 0),
    rate_card_id BIGINT NOT NULL
        REFERENCES rate_card(id) ON DELETE CASCADE ON UPDATE RESTRICT,
    version_number BIGINT NOT NULL
        CONSTRAINT chk_rate_card_version_number CHECK (version_number > 0),
    state TEXT NOT NULL
        CONSTRAINT chk_rate_card_version_state CHECK (
            state IN ('DRAFT', 'PUBLISHED', 'CANCELLED')
        ),
    revision BIGINT NOT NULL
        CONSTRAINT chk_rate_card_version_revision CHECK (revision >= 0),
    effective_from BIGINT
        CONSTRAINT chk_rate_card_version_effective_from CHECK (
            (effective_from IS NULL OR effective_from >= 0)
            AND (state = 'DRAFT' OR effective_from IS NOT NULL)
        ),
    created_at BIGINT NOT NULL
        CONSTRAINT chk_rate_card_version_created_at CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL
        CONSTRAINT chk_rate_card_version_updated_at CHECK (
            updated_at >= 0 AND updated_at >= created_at
        ),
    CONSTRAINT uq_rate_card_version_number UNIQUE (rate_card_id, version_number)
);

CREATE UNIQUE INDEX uq_rate_card_version_one_draft
    ON rate_card_version (rate_card_id)
    WHERE state = 'DRAFT';
CREATE UNIQUE INDEX uq_rate_card_version_active_effective
    ON rate_card_version (rate_card_id, effective_from)
    WHERE state = 'PUBLISHED';
CREATE INDEX idx_rate_card_version_timeline
    ON rate_card_version (rate_card_id, state, effective_from, id);

CREATE TABLE rate_card_price_band (
    id BIGINT PRIMARY KEY NOT NULL
        CONSTRAINT chk_rate_card_price_band_id CHECK (id > 0),
    version_id BIGINT NOT NULL
        REFERENCES rate_card_version(id) ON DELETE CASCADE ON UPDATE RESTRICT,
    min_total_input_tokens BIGINT NOT NULL
        CONSTRAINT chk_rate_card_price_band_threshold CHECK (
            min_total_input_tokens >= 0
        ),
    created_at BIGINT NOT NULL
        CONSTRAINT chk_rate_card_price_band_created_at CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL
        CONSTRAINT chk_rate_card_price_band_updated_at CHECK (
            updated_at >= 0 AND updated_at >= created_at
        ),
    CONSTRAINT uq_rate_card_price_band_threshold
        UNIQUE (version_id, min_total_input_tokens)
);

CREATE INDEX idx_rate_card_price_band_version_threshold
    ON rate_card_price_band (version_id, min_total_input_tokens, id);

CREATE TABLE rate_card_price_item (
    id BIGINT PRIMARY KEY NOT NULL
        CONSTRAINT chk_rate_card_price_item_id CHECK (id > 0),
    price_band_id BIGINT NOT NULL
        REFERENCES rate_card_price_band(id) ON DELETE CASCADE ON UPDATE RESTRICT,
    meter TEXT NOT NULL
        CONSTRAINT chk_rate_card_price_item_meter CHECK (
            meter IN (
                'token.uncached_input', 'token.cache_write', 'token.cache_read',
                'token.output', 'request.count', 'image.input_count',
                'image.output_count'
            )
        ),
    amount_picos BIGINT NOT NULL
        CONSTRAINT chk_rate_card_price_item_amount CHECK (amount_picos >= 0),
    pricing_quantity BIGINT NOT NULL
        CONSTRAINT chk_rate_card_price_item_quantity CHECK (pricing_quantity > 0),
    charge_trigger TEXT,
    created_at BIGINT NOT NULL
        CONSTRAINT chk_rate_card_price_item_created_at CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL
        CONSTRAINT chk_rate_card_price_item_updated_at CHECK (
            updated_at >= 0 AND updated_at >= created_at
        ),
    CONSTRAINT chk_rate_card_price_item_trigger CHECK (
        (
            meter = 'request.count'
            AND charge_trigger IN ('UPSTREAM_SUCCESS', 'UPSTREAM_DISPATCHED')
        )
        OR (meter <> 'request.count' AND charge_trigger IS NULL)
    ),
    CONSTRAINT uq_rate_card_price_item_meter UNIQUE (price_band_id, meter)
);

CREATE TABLE rate_card_tou_window (
    id BIGINT PRIMARY KEY NOT NULL
        CONSTRAINT chk_rate_card_tou_window_id CHECK (id > 0),
    version_id BIGINT NOT NULL
        REFERENCES rate_card_version(id) ON DELETE CASCADE ON UPDATE RESTRICT,
    weekday SMALLINT NOT NULL
        CONSTRAINT chk_rate_card_tou_window_weekday CHECK (weekday BETWEEN 1 AND 7),
    start_minute SMALLINT NOT NULL,
    end_minute SMALLINT NOT NULL,
    multiplier_ppm BIGINT NOT NULL
        CONSTRAINT chk_rate_card_tou_window_multiplier CHECK (
            multiplier_ppm BETWEEN 0 AND 10000000
        ),
    created_at BIGINT NOT NULL
        CONSTRAINT chk_rate_card_tou_window_created_at CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL
        CONSTRAINT chk_rate_card_tou_window_updated_at CHECK (
            updated_at >= 0 AND updated_at >= created_at
        ),
    CONSTRAINT chk_rate_card_tou_window_range CHECK (
        start_minute >= 0 AND start_minute < end_minute AND end_minute <= 1440
    )
);

CREATE INDEX idx_rate_card_tou_window_version_time
    ON rate_card_tou_window (version_id, weekday, start_minute, end_minute, id);

CREATE TABLE model_rate_card_binding (
    model_id BIGINT PRIMARY KEY NOT NULL
        REFERENCES model(id) ON DELETE CASCADE ON UPDATE RESTRICT,
    rate_card_id BIGINT NOT NULL
        REFERENCES rate_card(id) ON DELETE RESTRICT ON UPDATE RESTRICT,
    revision BIGINT NOT NULL
        CONSTRAINT chk_model_rate_card_binding_revision CHECK (revision >= 0),
    created_at BIGINT NOT NULL
        CONSTRAINT chk_model_rate_card_binding_created_at CHECK (created_at >= 0),
    updated_at BIGINT NOT NULL
        CONSTRAINT chk_model_rate_card_binding_updated_at CHECK (
            updated_at >= 0 AND updated_at >= created_at
        )
);

CREATE INDEX idx_model_rate_card_binding_card
    ON model_rate_card_binding (rate_card_id, model_id);
