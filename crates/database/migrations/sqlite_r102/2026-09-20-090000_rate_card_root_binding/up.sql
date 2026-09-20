-- Model billing profiles bind a Rate Card root. The effective immutable
-- version is resolved at request dispatch and retained in CostFact evidence.
CREATE TABLE model_billing_profile_version_next (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    profile_id INTEGER NOT NULL,
    model_id INTEGER NOT NULL,
    version_no INTEGER NOT NULL CHECK (version_no > 0),
    billing_mode TEXT NOT NULL CHECK (billing_mode IN ('FREE','METERED')),
    rate_card_id INTEGER,
    created_at INTEGER NOT NULL,
    UNIQUE (profile_id,version_no),
    UNIQUE (profile_id,id),
    FOREIGN KEY (model_id,profile_id) REFERENCES model_billing_profile(model_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT
);

INSERT INTO model_billing_profile_version_next (
    id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at
)
SELECT id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at
FROM model_billing_profile_version;

DROP TABLE model_billing_profile_version;
ALTER TABLE model_billing_profile_version_next RENAME TO model_billing_profile_version;

CREATE TRIGGER trg_immutable_billing_version_update
BEFORE UPDATE ON model_billing_profile_version
BEGIN
    SELECT RAISE(ABORT, 'model_billing_profile_version is immutable');
END;

CREATE TRIGGER trg_immutable_billing_version_delete
BEFORE DELETE ON model_billing_profile_version
BEGIN
    SELECT RAISE(ABORT, 'model_billing_profile_version is immutable');
END;

CREATE TRIGGER trg_billing_binding_scene
BEFORE INSERT ON model_billing_profile_version
WHEN NEW.rate_card_id IS NOT NULL AND NOT EXISTS (
    SELECT 1
    FROM model_billing_profile p
    JOIN rate_card c ON c.id=NEW.rate_card_id AND c.billing_scene=p.billing_scene
    WHERE p.id=NEW.profile_id AND p.model_id=NEW.model_id
)
BEGIN
    SELECT RAISE(ABORT, 'billing profile binding owner or scene mismatch');
END;
