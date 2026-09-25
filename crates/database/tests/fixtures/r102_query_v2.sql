BEGIN;
INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
VALUES(1,2,'p','Provider',0,1,1);
INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
VALUES(2,1,1,'Provider',TRUE,'QUEUE',1,'OPENAI',1,'{}');
INSERT INTO provider_credential(id,provider_id,description,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form)
VALUES(60,1,'primary credential','sk-test','1234',X'01',X'02',1,'fixture-fingerprint','fixture-hmac',TRUE,1,1,'API_KEY');
INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at)
VALUES(10,1,11,'primary',0,1,1),(20,1,21,'image-tool',0,1,1);
INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
VALUES(11,10,1,1,'primary','primary-upstream',TRUE,TRUE,1),(21,20,1,1,'image-tool','tool-upstream',TRUE,FALSE,1);
INSERT INTO model_version_capability(model_version_id,capability)
VALUES(11,'CONVERSATION'),(11,'HOSTED_IMAGE_TOOL'),(21,'IMAGE_GENERATION');
INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at)
VALUES(30,10,'CONVERSATION',31,0,1,1),(40,20,'HOSTED_IMAGE_TOOL',41,0,1,1);
INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,created_at)
VALUES(31,30,10,1,'FREE',1),(41,40,20,1,'FREE',1);
INSERT INTO api_key(id,current_version_id,current_name,revision,created_at,updated_at)
VALUES(50,51,'operator-key',0,1,1);
INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at)
VALUES(51,50,1,'operator-key',TRUE,'ALLOW',1);
INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at)
VALUES(52,50,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','cyde','last',1);

INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,first_response_body_after_ms,first_token_after_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
VALUES
(1001,'00000000-0000-0000-0000-000000001001',50,51,52,'CONVERSATION','OPENAI','primary','PHYSICAL','BASE','SUCCESS','DOWNSTREAM_DELIVERY','body_started',120000,120010,10,4,6,17,X'01',X'11'),
(1002,'00000000-0000-0000-0000-000000001002',50,51,52,'IMAGE_GENERATION','OPENAI','image-tool','PHYSICAL','BASE','ERROR','UPSTREAM','headers_committed',119000,119020,20,8,NULL,17,X'02',X'12'),
(1003,'00000000-0000-0000-0000-000000001003',50,51,52,'CONVERSATION','OPENAI','primary','PHYSICAL','BASE','CANCELLED','PRE_DISPATCH','not_visible',118000,118005,5,NULL,NULL,17,X'03',X'13');
INSERT INTO request_record_detail(request_record_id,downstream_route_id,upstream_outcome,actual_response_mode,upstream_request_sent_at)
VALUES(1001,'openai.chat','SUCCEEDED','NON_STREAMING',120001),(1002,'openai.images','FAILED','NON_STREAMING',119001),(1003,'openai.chat','NOT_DISPATCHED','NOT_FORMED',NULL);
INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality)
VALUES
(1001,0,'PRIMARY','CONVERSATION',1,2,10,11,'primary','primary-upstream',30,31,'OPENAI_CHAT','FINAL'),
(1001,1,'HOSTED_IMAGE_TOOL','HOSTED_IMAGE_TOOL',1,2,20,21,'image-tool','tool-upstream',40,41,'OPENAI_RESPONSES','FINAL'),
(1002,0,'PRIMARY','IMAGE_GENERATION',1,2,20,21,'image-tool','tool-upstream',40,41,'OPENAI_IMAGES','FINAL');
INSERT INTO request_usage_fact(request_record_id,schema_version,applicability,completeness,finality,request_count,known_token_lower_bound,producer_profile,created_at)
VALUES(1001,2,'APPLICABLE','PARTIAL','FINAL',1,10,'OPENAI_CHAT',120010),(1002,2,'APPLICABLE','COMPLETE','FINAL',1,0,'OPENAI_IMAGES',119020),(1003,2,'NOT_APPLICABLE','UNKNOWN','FINAL',NULL,0,NULL,118005);
INSERT INTO request_usage_quantity(request_record_id,component_ordinal,quantity_ordinal,measure,direction,modality,cache_kind,purpose,observation_scope,accounting_role,availability,quantity,source)
VALUES(1001,0,0,'TOKEN','INPUT','TEXT','UNCACHED','STANDARD','COMPONENT','BILLABLE_LEAF','KNOWN',10,'PROVIDER_REPORTED'),
      (1001,1,0,'IMAGE','OUTPUT','IMAGE','NOT_APPLICABLE','FINAL_IMAGE','COMPONENT','BILLABLE_LEAF','UNKNOWN',NULL,NULL),
      (1002,0,0,'IMAGE','OUTPUT','IMAGE','NOT_APPLICABLE','FINAL_IMAGE','COMPONENT','BILLABLE_LEAF','KNOWN',1,'PROVIDER_REPORTED');
UPDATE request_usage_quantity SET unknown_reason='PROVIDER_OMITTED' WHERE request_record_id=1001 AND component_ordinal=1;
INSERT INTO cost_fact(request_record_id,schema_version,status,pricing_at,input_fingerprint,canonical_sha256,created_at)
VALUES(1001,4,'PARTIALLY_RATED',120000,X'21',X'31',120010),(1002,4,'RATED',119000,X'22',X'32',119020);
INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos)
VALUES(1001,0,'RATED','METERED','CONVERSATION','USD',100,100),(1001,1,'UNRATED','METERED','HOSTED_IMAGE_TOOL','EUR',NULL,NULL),(1002,0,'RATED','METERED','IMAGE_GENERATION','EUR',200,200);
COMMIT;
