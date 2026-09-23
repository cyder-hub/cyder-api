BEGIN;
INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
VALUES(1,2,'retained','Retained provider',0,1,1);
INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
VALUES(2,1,1,'Retained provider',TRUE,'QUEUE',1,'OPENAI',1,'{}');
INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at)
VALUES(10,1,11,'retained-model',0,1,1);
INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
VALUES(11,10,1,1,'retained-model','upstream-model',TRUE,TRUE,1);
INSERT INTO model_version_capability(model_version_id,capability)
VALUES(11,'CONVERSATION');
INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at)
VALUES(30,10,'CONVERSATION',31,0,1,1);
INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at)
VALUES(31,30,10,1,'METERED',100,1);
INSERT INTO api_key(id,current_version_id,current_name,revision,created_at,updated_at)
VALUES(50,51,'retained-key',0,1,1);
INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at)
VALUES(51,50,1,'retained-key',TRUE,'ALLOW',1);
INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at)
VALUES(52,50,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','cyde','last',1);
INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
VALUES(1001,'00000000-0000-0000-0000-000000001001',50,51,52,'CONVERSATION','OPENAI','retained-model','PHYSICAL','BASE','SUCCESS','DOWNSTREAM_DELIVERY','body_started',1790128800000,1790128800010,10,17,decode(repeat('00',32),'hex'),decode(repeat('00',32),'hex'));
INSERT INTO request_record_detail(request_record_id,downstream_route_id,upstream_outcome,actual_response_mode,upstream_request_sent_at)
VALUES(1001,'openai.chat','SUCCEEDED','NON_STREAMING',1790128800001);
INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality)
VALUES(1001,0,'PRIMARY','CONVERSATION',1,2,10,11,'retained-model','upstream-model',30,31,'OPENAI_CHAT','FINAL');
INSERT INTO request_usage_fact(request_record_id,schema_version,applicability,completeness,finality,request_count,known_token_lower_bound,producer_profile,created_at)
VALUES(1001,2,'APPLICABLE','COMPLETE','FINAL',1,0,'OPENAI_CHAT',1790128800010);
INSERT INTO cost_fact(request_record_id,schema_version,status,pricing_at,input_fingerprint,canonical_sha256,created_at)
VALUES(1001,4,'RATED',1790128800000,decode('1111111111111111111111111111111111111111111111111111111111111111','hex'),decode('2222222222222222222222222222222222222222222222222222222222222222','hex'),1790128800010);
INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos,rate_card_id,rate_card_version_id,price_profile)
VALUES(1001,0,'RATED','METERED','CONVERSATION','USD',60,60,100,102,'PERIODIC_ALTERNATE');
INSERT INTO cost_line(request_record_id,component_ordinal,line_ordinal,selector_kind,quantity,pricing_quantity,unit_amount_picos,amount_picos,unit_price_source)
VALUES(1001,0,0,'REQUEST_COUNT',1,1,60,60,'FLAT');
INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at)
VALUES(70,50,'USD','OPEN',1,1,1790128800010);
INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at)
VALUES(70,1,940,60,0,1790128800010);
INSERT INTO credit_settlement(request_record_id,schema_version,api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,created_at)
VALUES(1001,2,50,70,'SETTLED','USD',60,FALSE,1790128800010);
INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,fx_kind,account_currency_code,converted_amount_picos)
VALUES(1001,0,'USD',60,'IDENTITY','USD',60);
INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,request_record_id,created_at)
VALUES(71,70,'COST_DEBIT',-60,1001,1790128800010);
COMMIT;
