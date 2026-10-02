BEGIN;
        INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
        VALUES(1,2,'read-provider','Read Provider',0,1,1);
        INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
        VALUES(2,1,1,'Read Provider',TRUE,'QUEUE',1,'OPENAI',1,'{}');
        INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at)
        VALUES(10,1,11,'direct',0,1,1),(20,1,21,'logical-target',0,1,1);
        INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
        VALUES(11,10,1,1,'direct','hidden-direct-upstream',TRUE,TRUE,1),
              (21,20,1,1,'logical-target','hidden-logical-upstream',TRUE,FALSE,1);
        INSERT INTO model_version_capability(model_version_id,capability)
        VALUES(11,'CONVERSATION'),(21,'CONVERSATION');
        INSERT INTO logical_model(id,current_version_id,current_public_name,revision,created_at,updated_at)
        VALUES(40,41,'new-current-logical',0,1,1);
        INSERT INTO logical_model_version(id,logical_model_id,version_no,public_name,target_model_id,is_enabled,capability_policy,created_at)
        VALUES(41,40,1,'new-current-logical',20,TRUE,'FOLLOW_TARGET',1);
        INSERT INTO rate_card(id,name_key,name,billing_scene,currency_code,current_version_id,revision,created_at,updated_at)
        VALUES(100,'self-read-price','Self read price','CONVERSATION','USD',101,0,1,1);
        INSERT INTO rate_card_version(id,rate_card_id,version_no,effective_from,pricing_schema_version,canonical_sha256,created_at)
        VALUES(101,100,1,1,2,zeroblob(32),1);
        INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at)
        VALUES(30,20,'CONVERSATION',31,0,1,1),(32,10,'CONVERSATION',33,0,1,1);
        INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at)
        VALUES(31,30,20,1,'WALLET_ONLY',100,1),(33,32,10,1,'VALUATION_ONLY',NULL,1);
        COMMIT;
