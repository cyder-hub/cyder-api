BEGIN;
INSERT INTO provider_credential(id,provider_id,description,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form)
VALUES(60,1,'fixture only','fixture','0000',X'01',X'02',1,'fixture','fixture',TRUE,1,1,'API_KEY');
INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at)
VALUES(12,1,13,'free-model',0,1,1),(20,1,21,'retained-tool',0,1,1),(22,1,23,'scheduled-model',0,1,1);
INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
VALUES(13,12,1,1,'free-model','free-upstream',TRUE,TRUE,1),(21,20,1,1,'retained-tool','tool-upstream',TRUE,FALSE,1),(23,22,1,1,'scheduled-model','scheduled-upstream',TRUE,TRUE,1);
INSERT INTO model_version_capability(model_version_id,capability)
VALUES(13,'CONVERSATION'),(21,'HOSTED_IMAGE_TOOL'),(23,'CONVERSATION');
INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at)
VALUES(32,12,'CONVERSATION',33,0,1,1),(40,20,'HOSTED_IMAGE_TOOL',41,0,1,1),(42,22,'CONVERSATION',43,0,1,1);
INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at)
VALUES(33,32,12,1,'FREE',NULL,1),(41,40,20,1,'METERED',600,1),(43,42,22,1,'METERED',400,1);
INSERT INTO fx_rate_observation(id,kind,observed_at,server_local_date,idempotency_sha256,manual_reason)
VALUES(80,'MANUAL',1790035200000,'2026-09-22',X'8080808080808080808080808080808080808080808080808080808080808080','fixture only');
INSERT INTO fx_rate_fact(id,observation_id,ordinal,base_currency,quote_currency,rate_numerator,rate_denominator,derivation,effective_at)
VALUES(81,80,0,'EUR','USD',2,1,'MANUAL',1790035200000);
COMMIT;
