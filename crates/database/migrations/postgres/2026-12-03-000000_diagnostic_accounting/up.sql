-- Allow startup to adopt the first PRESET exchange-rate fact.
ALTER TABLE public.fx_rate_fact
    DROP CONSTRAINT fx_rate_fact_check1,
    ADD CONSTRAINT fx_rate_fact_check1 CHECK (
        (source='ECB' AND provider_date IS NOT NULL AND manual_reason IS NULL)
        OR (source='MANUAL' AND provider_date IS NULL)
        OR (source='PRESET' AND provider_date IS NULL AND manual_reason IS NULL)
    );

-- Record the management initiator and protect consumer-only associations.
ALTER TABLE public.request_record
    ALTER COLUMN api_key_id DROP NOT NULL,
    ALTER COLUMN api_key_credential_id DROP NOT NULL,
    ADD CONSTRAINT request_record_consumer_identity_check CHECK (
        (api_key_id IS NOT NULL AND api_key_credential_id IS NOT NULL)
        OR (request_source='ADMIN_DIAGNOSTIC' AND api_key_id IS NULL AND api_key_credential_id IS NULL)
    );

CREATE OR REPLACE FUNCTION public.guard_credit_transaction_source_owner()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
 IF (NEW.adjustment_operation_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM credit_adjustment_receipt r WHERE r.operation_id=NEW.adjustment_operation_id AND r.user_id=NEW.user_id AND ((NEW.kind='MANUAL_ADD' AND r.operation='ADD' AND NEW.amount_picos=r.requested_amount_picos) OR (NEW.kind='MANUAL_DEDUCT' AND r.operation='DEDUCT' AND NEW.amount_picos=-r.requested_amount_picos) OR (NEW.kind='MANUAL_SET' AND r.operation='SET_TO'))))
 OR (NEW.request_record_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM request_record r WHERE r.record_id=NEW.request_record_id AND r.user_id=NEW.user_id AND r.api_key_id IS NOT NULL))
 OR (NEW.replenishment_cycle_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM credit_replenishment_cycle c WHERE c.id=NEW.replenishment_cycle_id AND c.user_id=NEW.user_id)) THEN RAISE EXCEPTION 'ledger source owner mismatch'; END IF;
 RETURN NEW;
END
$function$;

CREATE OR REPLACE FUNCTION public.check_sensitive_summary_matches_record()
 RETURNS trigger
 LANGUAGE plpgsql
AS $function$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM request_record r WHERE r.record_id = NEW.request_record_id
        AND r.api_key_id IS NOT NULL
        AND r.request_id = NEW.summary_payload::jsonb->>'request_id'
        AND r.user_id = (NEW.summary_payload::jsonb->>'user_id')::bigint
    ) THEN
        RAISE EXCEPTION 'sensitive summary does not match request ownership';
    END IF;
    RETURN NEW;
END;
$function$;

-- Retire the diagnostic consumer setting.
DELETE FROM public.system_setting WHERE setting_key='diagnostic.consumer_key_id';

ALTER TABLE public.system_setting DROP CONSTRAINT system_setting_setting_key_check;
ALTER TABLE public.system_setting ADD CONSTRAINT system_setting_setting_key_check
    CHECK (setting_key IN ('user.max_keys_per_user','user.default_group_id','fx.automatic_enabled'));

CREATE OR REPLACE FUNCTION public.system_setting_value_valid(key text, value text)
 RETURNS boolean
 LANGUAGE plpgsql
 IMMUTABLE STRICT
AS $function$
DECLARE node JSONB; amount NUMERIC;
BEGIN
 node:=value::JSONB;
 IF key='fx.automatic_enabled' THEN RETURN jsonb_typeof(node)='boolean'; END IF;
 IF key='user.default_group_id' AND jsonb_typeof(node)='null' THEN RETURN TRUE; END IF;
 IF jsonb_typeof(node)<>'number' OR node::TEXT !~ '^-?[0-9]+$' THEN RETURN FALSE; END IF;
 amount:=(node::TEXT)::NUMERIC;
 RETURN CASE key WHEN 'user.max_keys_per_user' THEN amount BETWEEN 1 AND 2147483647
 WHEN 'user.default_group_id' THEN amount BETWEEN 1 AND 9223372036854775807 ELSE FALSE END;
EXCEPTION WHEN invalid_text_representation OR numeric_value_out_of_range THEN RETURN FALSE;
END
$function$;
