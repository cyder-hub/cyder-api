-- Accounting transition candidate. Register only with the V19 writer switch.
-- All ALTERs and appended profile versions belong to one migration transaction.
ALTER TABLE model_billing_profile_version DROP CONSTRAINT model_billing_profile_version_billing_mode_check;
ALTER TABLE model_billing_profile_version ADD CONSTRAINT model_billing_profile_version_billing_mode_check CHECK (billing_mode IN ('FREE','METERED','VALUATION_ONLY','WALLET_ONLY','COST_ONLY','WALLET_AND_COST'));
ALTER TABLE cost_component DROP CONSTRAINT cost_component_billing_mode_check;
ALTER TABLE cost_component ADD CONSTRAINT cost_component_billing_mode_check CHECK (billing_mode IN ('FREE','METERED','VALUATION_ONLY','WALLET_ONLY','COST_ONLY','WALLET_AND_COST'));
ALTER TABLE request_record DROP CONSTRAINT request_record_evidence_schema_version_check;
ALTER TABLE request_record ADD CONSTRAINT request_record_evidence_schema_version_check CHECK (evidence_schema_version IN (17,18,19));
ALTER TABLE cost_fact DROP CONSTRAINT cost_fact_schema_version_check;
ALTER TABLE cost_fact ADD CONSTRAINT cost_fact_schema_version_check CHECK (schema_version IN (4,5,6));
ALTER TABLE credit_settlement DROP CONSTRAINT credit_settlement_schema_version_check;
ALTER TABLE credit_settlement ADD CONSTRAINT credit_settlement_schema_version_check CHECK (schema_version IN (2,3));
CREATE OR REPLACE FUNCTION guard_cost_fact_evidence_version() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM request_record r WHERE r.record_id=NEW.request_record_id
                   AND ((r.evidence_schema_version=17 AND NEW.schema_version=4) OR
                        (r.evidence_schema_version=18 AND NEW.schema_version=5) OR
                        (r.evidence_schema_version=19 AND NEW.schema_version=6))) THEN
        RAISE EXCEPTION 'CostFact schema does not match Evidence';
    END IF;
    RETURN NEW;
END $$;
CREATE OR REPLACE FUNCTION guard_cost_component_schedule_ref_v5() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM cost_fact f JOIN rate_card_version v ON v.id=NEW.rate_card_version_id
                   WHERE f.request_record_id=NEW.request_record_id AND f.schema_version IN (5,6)
                     AND v.pricing_schema_version=3) THEN
        RAISE EXCEPTION 'schedule cost reference requires CostFact V5/V6 and Rate Card V3';
    END IF;
    RETURN NEW;
END $$;

CREATE FUNCTION guard_accounting_cost_component_graph() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM cost_fact f WHERE f.request_record_id=NEW.request_record_id AND f.schema_version=6)
AND NOT EXISTS (
    SELECT 1 FROM request_execution_component e
    JOIN model_billing_profile p ON p.id=e.billing_profile_id
    JOIN model_billing_profile_version v ON v.id=e.billing_profile_version_id AND v.profile_id=p.id
    WHERE e.request_record_id=NEW.request_record_id AND e.component_ordinal=NEW.component_ordinal
      AND e.model_id=v.model_id AND e.billing_scene=p.billing_scene AND NEW.billing_scene=p.billing_scene
      AND NEW.billing_mode=v.billing_mode
      AND NEW.billing_mode IN ('VALUATION_ONLY','WALLET_ONLY','COST_ONLY','WALLET_AND_COST')
      AND NEW.status IN ('RATED','PARTIALLY_RATED','UNRATED','RATING_FAILED')
      AND ((NEW.rate_card_id IS NULL AND NEW.rate_card_version_id IS NULL AND NEW.currency_code IS NULL AND NEW.price_profile IS NULL)
           OR EXISTS (SELECT 1 FROM rate_card r JOIN rate_card_version rv ON rv.rate_card_id=r.id
                      WHERE r.id=NEW.rate_card_id AND rv.id=NEW.rate_card_version_id
                        AND r.id=v.rate_card_id AND r.billing_scene=NEW.billing_scene
                        AND r.currency_code=NEW.currency_code))
) THEN RAISE EXCEPTION 'accounting component or schema mismatch'; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_accounting_cost_component_graph BEFORE INSERT ON cost_component
FOR EACH ROW EXECUTE FUNCTION guard_accounting_cost_component_graph();

CREATE FUNCTION guard_accounting_credit_settlement_graph() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM cost_fact f WHERE f.request_record_id=NEW.request_record_id
    AND ((NEW.schema_version=2 AND f.schema_version IN (4,5)) OR
         (NEW.schema_version=3 AND f.schema_version=6
          AND EXISTS (SELECT 1 FROM request_record r JOIN credit_account a ON a.api_key_id=r.api_key_id
                      WHERE r.record_id=NEW.request_record_id AND r.api_key_id=NEW.api_key_id
                        AND a.id=NEW.credit_account_id AND a.currency_code=NEW.account_currency_code)
          AND EXISTS (
             SELECT 1 FROM cost_component c WHERE c.request_record_id=f.request_record_id
               AND c.billing_mode IN ('WALLET_ONLY','WALLET_AND_COST'))))) THEN RAISE EXCEPTION 'accounting component or schema mismatch'; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_accounting_credit_settlement_graph BEFORE INSERT ON credit_settlement
FOR EACH ROW EXECUTE FUNCTION guard_accounting_credit_settlement_graph();

CREATE FUNCTION guard_accounting_credit_settlement_component_graph() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM credit_settlement s WHERE s.request_record_id=NEW.request_record_id AND s.schema_version=3)
AND NOT EXISTS (SELECT 1 FROM cost_component c WHERE c.request_record_id=NEW.request_record_id
    AND c.component_ordinal=NEW.component_ordinal AND c.billing_mode IN ('WALLET_ONLY','WALLET_AND_COST')
    AND (c.currency_code=NEW.source_currency_code OR (c.currency_code IS NULL AND NEW.source_currency_code IS NULL))
    AND (c.adjusted_subtotal_picos=NEW.source_amount_picos OR (c.adjusted_subtotal_picos IS NULL AND NEW.source_amount_picos IS NULL))
    AND EXISTS (SELECT 1 FROM credit_settlement s WHERE s.request_record_id=NEW.request_record_id
                AND s.account_currency_code=NEW.account_currency_code)) THEN RAISE EXCEPTION 'accounting component or schema mismatch'; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_accounting_credit_settlement_component_graph BEFORE INSERT ON credit_settlement_component
FOR EACH ROW EXECUTE FUNCTION guard_accounting_credit_settlement_component_graph();

CREATE FUNCTION guard_accounting_immutable_request_record() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.evidence_schema_version=19 THEN RAISE EXCEPTION 'accounting evidence is immutable'; END IF;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_accounting_immutable_request_record BEFORE UPDATE OR DELETE ON request_record
FOR EACH ROW EXECUTE FUNCTION guard_accounting_immutable_request_record();

CREATE FUNCTION guard_accounting_immutable_cost_fact() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.schema_version=6 THEN RAISE EXCEPTION 'accounting evidence is immutable'; END IF;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_accounting_immutable_cost_fact BEFORE UPDATE OR DELETE ON cost_fact
FOR EACH ROW EXECUTE FUNCTION guard_accounting_immutable_cost_fact();

CREATE FUNCTION guard_accounting_immutable_cost_component() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=6) THEN RAISE EXCEPTION 'accounting evidence is immutable'; END IF;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_accounting_immutable_cost_component BEFORE UPDATE OR DELETE ON cost_component
FOR EACH ROW EXECUTE FUNCTION guard_accounting_immutable_cost_component();

CREATE FUNCTION guard_accounting_immutable_cost_line() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=6) THEN RAISE EXCEPTION 'accounting evidence is immutable'; END IF;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_accounting_immutable_cost_line BEFORE UPDATE OR DELETE ON cost_line
FOR EACH ROW EXECUTE FUNCTION guard_accounting_immutable_cost_line();

CREATE FUNCTION guard_accounting_immutable_cost_issue() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM cost_fact WHERE request_record_id=OLD.request_record_id AND schema_version=6) THEN RAISE EXCEPTION 'accounting evidence is immutable'; END IF;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_accounting_immutable_cost_issue BEFORE UPDATE OR DELETE ON cost_issue
FOR EACH ROW EXECUTE FUNCTION guard_accounting_immutable_cost_issue();

CREATE FUNCTION guard_accounting_immutable_credit_settlement() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.schema_version=3 THEN RAISE EXCEPTION 'accounting evidence is immutable'; END IF;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_accounting_immutable_credit_settlement BEFORE UPDATE OR DELETE ON credit_settlement
FOR EACH ROW EXECUTE FUNCTION guard_accounting_immutable_credit_settlement();

CREATE FUNCTION guard_accounting_immutable_credit_settlement_component() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM credit_settlement WHERE request_record_id=OLD.request_record_id AND schema_version=3) THEN RAISE EXCEPTION 'accounting evidence is immutable'; END IF;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER trg_accounting_immutable_credit_settlement_component BEFORE UPDATE OR DELETE ON credit_settlement_component
FOR EACH ROW EXECUTE FUNCTION guard_accounting_immutable_credit_settlement_component();

CREATE TEMP TABLE accounting_upgrade_guard(value INTEGER NOT NULL CHECK(value=1));
INSERT INTO accounting_upgrade_guard(value)
SELECT CASE WHEN
    (SELECT COUNT(*) FROM model_billing_profile p JOIN model_billing_profile_version v ON v.id=p.current_version_id WHERE v.billing_mode IN ('FREE','METERED'))
        > 9223372036854775807 - (SELECT COALESCE(MAX(id),0) FROM model_billing_profile_version)
    OR EXISTS (SELECT 1 FROM model_billing_profile p JOIN model_billing_profile_version v ON v.id=p.current_version_id
               WHERE v.billing_mode IN ('FREE','METERED') AND (p.revision=9223372036854775807 OR v.version_no=9223372036854775807))
THEN 0 ELSE 1 END;
DROP TABLE accounting_upgrade_guard;

CREATE TEMP TABLE accounting_profile_upgrade AS
SELECT p.id AS profile_id,p.model_id,
       (SELECT COALESCE(MAX(id),0) FROM model_billing_profile_version)+ROW_NUMBER() OVER (ORDER BY p.id) AS version_id,
       v.version_no+1 AS version_no,p.revision+1 AS revision,
       CASE v.billing_mode WHEN 'FREE' THEN 'COST_ONLY' ELSE 'WALLET_AND_COST' END AS accounting_mode,
       v.rate_card_id,
       CASE WHEN p.updated_at>v.created_at THEN p.updated_at ELSE v.created_at END AS created_at
FROM model_billing_profile p JOIN model_billing_profile_version v ON v.id=p.current_version_id
WHERE v.billing_mode IN ('FREE','METERED');

UPDATE accounting_profile_upgrade SET created_at=CASE WHEN created_at>CAST(EXTRACT(EPOCH FROM CURRENT_TIMESTAMP)*1000 AS BIGINT) THEN created_at ELSE CAST(EXTRACT(EPOCH FROM CURRENT_TIMESTAMP)*1000 AS BIGINT) END;

INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at)
SELECT version_id,profile_id,model_id,version_no,accounting_mode,rate_card_id,created_at
FROM accounting_profile_upgrade ORDER BY profile_id;
UPDATE model_billing_profile
SET current_version_id=(SELECT version_id FROM accounting_profile_upgrade u WHERE u.profile_id=model_billing_profile.id),
    revision=(SELECT revision FROM accounting_profile_upgrade u WHERE u.profile_id=model_billing_profile.id),
    updated_at=(SELECT created_at FROM accounting_profile_upgrade u WHERE u.profile_id=model_billing_profile.id)
WHERE id IN (SELECT profile_id FROM accounting_profile_upgrade);
DROP TABLE accounting_profile_upgrade;
