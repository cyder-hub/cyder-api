-- Model billing profiles bind a Rate Card root. The effective immutable
-- version is resolved at request dispatch and retained in CostFact evidence.
DROP TRIGGER trg_billing_binding_scene ON model_billing_profile_version;
DROP FUNCTION r102_validate_billing_binding_scene();

ALTER TABLE model_billing_profile_version
    DROP COLUMN rate_card_version_id;

ALTER TABLE model_billing_profile_version
    ADD CONSTRAINT fk_model_billing_profile_rate_card
    FOREIGN KEY (rate_card_id) REFERENCES rate_card(id) ON DELETE RESTRICT;

CREATE FUNCTION r102_validate_billing_binding_scene() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.rate_card_id IS NOT NULL AND NOT EXISTS (
        SELECT 1
        FROM model_billing_profile p
        JOIN rate_card c ON c.id=NEW.rate_card_id AND c.billing_scene=p.billing_scene
        WHERE p.id=NEW.profile_id AND p.model_id=NEW.model_id
    ) THEN
        RAISE EXCEPTION 'billing profile binding owner or scene mismatch' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END
$$;

CREATE TRIGGER trg_billing_binding_scene
BEFORE INSERT ON model_billing_profile_version
FOR EACH ROW EXECUTE FUNCTION r102_validate_billing_binding_scene();
