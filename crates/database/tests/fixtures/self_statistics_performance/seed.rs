use super::*;

pub(super) async fn resources(database: &TestDatabase, backend: Backend, fixture: &Fixture) {
    let models = backend.numbers(0, 99);
    let aliases = backend.numbers(1, 6);
    let keys = backend.numbers(0, 5);
    let [user_a, user_b] = fixture.users;
    let key_created = fixture.history_start - 500;
    let config = cyder_domain::channel::ChannelConfig::Openai(
        cyder_domain::channel::KnownApiRootConfig::default(),
    )
    .to_json()
    .unwrap()
    .replace('\'', "''");
    database.execute_batch(format!(r#"BEGIN;
      INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at) VALUES(1000,2000,'pre1-capacity','Capacity Provider',0,1,1);
      INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(2000,1000,1,'Capacity Provider',TRUE,'QUEUE',1,'OPENAI',{},'{config}');
      {models} INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) SELECT 4000+n,1000,15000+n,'Current Model '||CAST(n AS TEXT),1,1,2 FROM seq;
      {models} INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) SELECT 5000+n,4000+n,1000,1,CASE WHEN n IN (0,1) THEN 'Shared Frozen Name' ELSE 'Original Model '||CAST(n AS TEXT) END,'capacity-upstream-'||CAST(n AS TEXT),TRUE,TRUE,1 FROM seq;
      {models} INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) SELECT 15000+n,4000+n,1000,2,'Renamed Model '||CAST(n AS TEXT),'capacity-upstream-'||CAST(n AS TEXT),TRUE,TRUE,2 FROM seq;
      {models} INSERT INTO model_version_capability(model_version_id,capability) SELECT 15000+n,'CONVERSATION' FROM seq;
      {models} INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) SELECT 6000+n,4000+n,'CONVERSATION',7000+n,0,1,1 FROM seq;
      {models} INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,created_at) SELECT 7000+n,6000+n,4000+n,1,'FREE',1 FROM seq;
      {aliases} INSERT INTO logical_model(id,current_version_id,current_public_name,revision,created_at,updated_at) SELECT 60000+n,62000+n,'Current Alias '||CAST(n AS TEXT),1,1,2 FROM seq;
      {aliases} INSERT INTO logical_model_version(id,logical_model_id,version_no,public_name,target_model_id,is_enabled,capability_policy,created_at) SELECT 61000+n,60000+n,1,'Original Alias '||CAST(n AS TEXT),4000+n,TRUE,'FOLLOW_TARGET',1 FROM seq;
      {aliases} INSERT INTO logical_model_version(id,logical_model_id,version_no,public_name,target_model_id,is_enabled,capability_policy,created_at) SELECT 62000+n,60000+n,2,'Renamed Alias '||CAST(n AS TEXT),4050+n,TRUE,'FOLLOW_TARGET',2 FROM seq;
      {keys} INSERT INTO api_key(id,user_id,current_version_id,current_name,revision,created_at,updated_at) SELECT 8000+n,CASE WHEN n%2=0 THEN {user_a} ELSE {user_b} END,9000+n,'Live Capacity Key '||CAST(n AS TEXT),0,{key_created},{key_created} FROM seq;
      {keys} INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at) SELECT 9000+n,8000+n,1,'Historical Capacity Key '||CAST(n AS TEXT),TRUE,'ALLOW',{key_created} FROM seq;
      {keys} INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at) SELECT 10000+n,8000+n,'pre1-capacity-hash-'||CAST(n AS TEXT),'perf','0000',{key_created} FROM seq;
      COMMIT;"#,cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION)).await.unwrap();
}

fn model_index() -> &'static str {
    "CASE WHEN n%7>0 THEN CASE WHEN n>500000 THEN 50 ELSE 0 END+n%7 ELSE (n/6)%100 END"
}

pub(super) async fn requests(database: &TestDatabase, backend: Backend, fixture: &Fixture) {
    let [user_a, user_b] = fixture.users;
    let start = fixture.history_start;
    let model = model_index();
    let epoch = cyder_database::statistics::STATISTICS_SCHEMA_EPOCH;
    for first in (1..=REQUESTS).step_by(50_000) {
        let last = (first + 49_999).min(REQUESTS);
        let numbers = backend.numbers(first, last);
        let fingerprint = backend.fingerprint();
        database.execute_batch(format!(r#"BEGIN;
        {numbers} INSERT INTO request_record(record_id,request_id,user_id,username_snapshot,api_key_id,api_key_version_id,api_key_credential_id,logical_model_id,logical_model_version_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
        SELECT {RECORD_BASE}+n,'10000000-0000-4000-8000-'||substr('000000000000'||CAST(n AS TEXT),length('000000000000'||CAST(n AS TEXT))-11,12),CASE WHEN n%2=0 THEN {user_a} ELSE {user_b} END,CASE WHEN n%2=0 THEN 'pre1_capacity_0' ELSE 'pre1_capacity_1' END,8000+n%6,9000+n%6,10000+n%6,
        CASE WHEN n%97<>0 AND n%7>0 THEN 60000+n%7 ELSE NULL END,CASE WHEN n%97<>0 AND n%7>0 THEN CASE WHEN n>500000 THEN 62000 ELSE 61000 END+n%7 ELSE NULL END,
        CASE (n/600)%6 WHEN 0 THEN 'CONVERSATION' WHEN 1 THEN 'EMBEDDING' WHEN 2 THEN 'RERANK' WHEN 3 THEN 'IMAGE_GENERATION' WHEN 4 THEN 'IMAGE_EDIT' ELSE 'COUNT_TOKENS' END,'OPENAI','Called Model '||CAST(n%100 AS TEXT),CASE WHEN n%97<>0 AND n%7>0 THEN 'LOGICAL' ELSE 'PHYSICAL' END,'BASE',CASE n%50 WHEN 0 THEN 'ERROR' WHEN 1 THEN 'CANCELLED' ELSE 'SUCCESS' END,'DOWNSTREAM_DELIVERY','body_started',{start}+(n-1)*{STEP_MS},{start}+(n-1)*{STEP_MS}+100,100,20,{fingerprint},{fingerprint} FROM seq;
        {numbers} INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality)
        SELECT {RECORD_BASE}+n,0,'PRIMARY','CONVERSATION',1000,2000,4000+({model}),CASE WHEN n>500000 THEN 15000 ELSE 5000 END+({model}),CASE WHEN n>500000 THEN 'Renamed Model '||CAST(({model}) AS TEXT) WHEN ({model}) IN (0,1) THEN 'Shared Frozen Name' ELSE 'Original Model '||CAST(({model}) AS TEXT) END,'capacity-upstream-'||CAST(({model}) AS TEXT),6000+({model}),7000+({model}),'OPENAI_CHAT','FINAL' FROM seq WHERE n%97<>0;
        {numbers} INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality)
        SELECT {RECORD_BASE}+n,1,'HOSTED_IMAGE_TOOL','CONVERSATION',1000,2000,4099,15099,'Renamed Model 99','capacity-upstream-99',6099,7099,'OPENAI_CHAT','FINAL' FROM seq WHERE n%97<>0 AND n%13=0;
        {numbers} INSERT INTO request_usage_fact(request_record_id,schema_version,applicability,completeness,finality,request_count,known_token_lower_bound,producer_profile,created_at)
        SELECT {RECORD_BASE}+n,2,CASE WHEN n%97=0 THEN 'NOT_APPLICABLE' ELSE 'APPLICABLE' END,CASE WHEN n%97=0 OR n%17=0 THEN 'UNKNOWN' ELSE 'COMPLETE' END,'FINAL',CASE WHEN n%97=0 THEN NULL ELSE 1 END,CASE WHEN n%97=0 THEN 0 ELSE 8+CASE WHEN n%17=0 THEN 0 ELSE 3 END+CASE WHEN n%13=0 THEN 3 ELSE 0 END END,'OPENAI_CHAT',{start}+(n-1)*{STEP_MS}+100 FROM seq;
        {numbers} INSERT INTO request_usage_quantity(request_record_id,component_ordinal,quantity_ordinal,measure,direction,modality,cache_kind,purpose,observation_scope,accounting_role,availability,quantity,source,unknown_reason)
        SELECT {RECORD_BASE}+n,0,q,'TOKEN',CASE WHEN q=3 THEN 'OUTPUT' ELSE 'INPUT' END,'TEXT',CASE q WHEN 0 THEN 'UNCACHED' WHEN 1 THEN 'WRITE' WHEN 2 THEN 'READ' ELSE 'NOT_APPLICABLE' END,'STANDARD','COMPONENT','CHARGEABLE',CASE WHEN q=3 AND n%17=0 THEN 'UNKNOWN' ELSE 'KNOWN' END,CASE WHEN q=3 AND n%17=0 THEN NULL ELSE CASE q WHEN 0 THEN 5 WHEN 1 THEN 1 WHEN 2 THEN 2 ELSE 3 END END,CASE WHEN q=3 AND n%17=0 THEN NULL ELSE 'GATEWAY_OBSERVED' END,CASE WHEN q=3 AND n%17=0 THEN 'NOT_OBSERVED' ELSE NULL END FROM seq CROSS JOIN (SELECT 0 AS q UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3) quantities WHERE n%97<>0;
        {numbers} INSERT INTO request_usage_quantity(request_record_id,component_ordinal,quantity_ordinal,measure,direction,modality,cache_kind,purpose,observation_scope,accounting_role,availability,quantity,source)
        SELECT {RECORD_BASE}+n,1,q,'TOKEN',CASE WHEN q=0 THEN 'INPUT' ELSE 'OUTPUT' END,'TEXT',CASE WHEN q=0 THEN 'UNCACHED' ELSE 'NOT_APPLICABLE' END,CASE WHEN q=2 THEN 'REASONING' ELSE 'STANDARD' END,'COMPONENT',CASE WHEN q=2 THEN 'DETAIL' ELSE 'CHARGEABLE' END,'KNOWN',CASE q WHEN 0 THEN 2 WHEN 1 THEN 1 ELSE 999 END,'GATEWAY_OBSERVED' FROM seq CROSS JOIN (SELECT 0 AS q UNION ALL SELECT 1 UNION ALL SELECT 2) quantities WHERE n%97<>0 AND n%13=0;
        {numbers} INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at)
        SELECT {RECORD_BASE}+n,family,kind,{epoch},{fingerprint},'INGESTED',{start}+(n-1)*{STEP_MS}+100 FROM seq CROSS JOIN (SELECT 'REQUEST' AS family,'NONE' AS kind UNION ALL SELECT 'USAGE','NONE' UNION ALL SELECT 'MONEY','WALLET_SOURCE') families;
        COMMIT;"#)).await.unwrap();
        println!(
            "{}",
            serde_json::json!({"backend":backend.name(),"seeded_requests":last,"requests":REQUESTS})
        );
    }
}

pub(super) async fn projections(database: &TestDatabase, _backend: Backend, fixture: &Fixture) {
    // Materialize from retained source identities. Per-request arithmetic below
    // matches the deliberately fixed leaf fixture; direct reads are verified
    // independently in Rust against every request and bucket.
    let start = fixture.history_start;
    let now = fixture.as_of_ms;
    let upper_time = start + (REQUESTS - 1) * STEP_MS;
    database.execute_batch(format!(r#"CREATE TABLE pre1_perf_contribution AS
      SELECT r.*,r.record_id-{RECORD_BASE} AS n,COALESCE(e.model_id,0) AS primary_id,COALESCE(r.logical_model_id,0) AS logical_id,COALESCE(e.public_name,'') AS primary_label,COALESCE(lv.public_name,'') AS logical_label,k.name AS key_label,
        CASE WHEN e.model_id IS NOT NULL THEN 1 ELSE 0 END AS known_primary,
        CASE WHEN e.model_id IS NOT NULL AND (r.record_id-{RECORD_BASE})%13=0 THEN 1 ELSE 0 END AS has_tool,
        CASE WHEN e.model_id IS NOT NULL AND (r.record_id-{RECORD_BASE})%17<>0 THEN 1 ELSE 0 END AS known_output
      FROM request_record r JOIN api_key_version k ON k.id=r.api_key_version_id
      LEFT JOIN request_execution_component e ON e.request_record_id=r.record_id AND e.component_role='PRIMARY'
      LEFT JOIN logical_model_version lv ON lv.id=r.logical_model_version_id;
    "#)).await.unwrap();
    for (table, width) in [
        ("statistics_self_minute", 60_000),
        ("statistics_self_day", DAY_MS),
    ] {
        database.execute_batch(format!(r#"INSERT INTO {table}(bucket_start_ms,user_id,api_key_id,primary_model_id,logical_model_id,call_kind,operation,request_count,success_count,error_count,cancelled_count,uncached_sum,uncached_known_count,uncached_unknown_count,cache_write_sum,cache_write_known_count,cache_write_unknown_count,cache_read_sum,cache_read_known_count,cache_read_unknown_count,output_sum,output_known_count,output_unknown_count,cache_ratio_read_sum,cache_ratio_input_sum,cache_ratio_valid_count,wallet_debit_picos,wallet_known_count,wallet_unknown_count,wallet_partial_count,wallet_currency,primary_label,logical_label,key_label,label_received_at,label_request_record_id,created_at,updated_at)
        SELECT received_at-(received_at%{width}),user_id,api_key_id,primary_id,logical_id,CASE WHEN logical_id>0 THEN 'LOGICAL' WHEN primary_id>0 THEN 'PHYSICAL_DIRECT' ELSE 'UNKNOWN' END,operation,COUNT(*),SUM(CASE WHEN status='SUCCESS' THEN 1 ELSE 0 END),SUM(CASE WHEN status='ERROR' THEN 1 ELSE 0 END),SUM(CASE WHEN status='CANCELLED' THEN 1 ELSE 0 END),SUM(known_primary*5+has_tool*2),SUM(known_primary+has_tool),0,SUM(known_primary),SUM(known_primary),0,SUM(known_primary*2),SUM(known_primary),0,SUM(known_output*3+has_tool),SUM(known_output+has_tool),SUM(known_primary-known_output),SUM(known_primary*2),SUM(known_primary*8),SUM(known_primary),0,0,COUNT(*),0,'',
        CASE WHEN primary_id=0 THEN '' WHEN MAX(n)>500000 THEN 'Renamed Model '||CAST(primary_id-4000 AS TEXT) WHEN primary_id IN (4000,4001) THEN 'Shared Frozen Name' ELSE 'Original Model '||CAST(primary_id-4000 AS TEXT) END,
        CASE WHEN logical_id=0 THEN '' WHEN MAX(n)>500000 THEN 'Renamed Alias '||CAST(logical_id-60000 AS TEXT) ELSE 'Original Alias '||CAST(logical_id-60000 AS TEXT) END,MAX(key_label),MAX(received_at),MAX(record_id),{start},{now}
        FROM pre1_perf_contribution GROUP BY received_at-(received_at%{width}),user_id,api_key_id,primary_id,logical_id,operation;
        "#)).await.unwrap();
    }
    database.execute_batch(format!("DROP TABLE pre1_perf_contribution; UPDATE api_key SET deleted_at={now} WHERE id=8004; UPDATE api_key_credential SET revoked_at={now},api_key_hash=NULL WHERE api_key_id=8004; UPDATE statistics_rebuild_state SET status='COMPLETED',upper_received_at={upper_time},upper_request_record_id={RECORD_BASE}+{REQUESTS},cursor_received_at={upper_time},cursor_request_record_id={RECORD_BASE}+{REQUESTS},last_success_at={now},updated_at={now} WHERE id=1; ANALYZE;")).await.unwrap();
}
