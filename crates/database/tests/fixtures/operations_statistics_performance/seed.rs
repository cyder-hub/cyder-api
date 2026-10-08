use super::*;

pub(super) async fn resources(database: &TestDatabase, backend: Backend, fixture: &Fixture) {
    let models = backend.numbers(0, 99);
    let providers = backend.numbers(0, 9);
    let aliases = backend.numbers(1, 6);
    let keys = backend.numbers(0, 5);
    let [user_a, user_b] = fixture.users;
    let key_created = fixture.history_start - 500;
    let credential_deleted = fixture.as_of_ms + 1000;
    let config = cyder_domain::channel::ChannelConfig::Openai(
        cyder_domain::channel::KnownApiRootConfig::default(),
    )
    .to_json()
    .unwrap()
    .replace('\'', "''");
    database.execute_batch(format!(r#"BEGIN;
      {providers} INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at) SELECT 1000+n,2000+n,'pre1-capacity-'||CAST(n AS TEXT),'Capacity Provider '||CAST(n AS TEXT),0,1,1 FROM seq;
      {providers} INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) SELECT 2000+n,1000+n,1,'Frozen Provider '||CAST(n AS TEXT),TRUE,'QUEUE',1,'OPENAI',{},'{config}' FROM seq;
      {providers} INSERT INTO provider_credential(id,provider_id,key_prefix,key_last4,is_enabled,deleted_at,created_at,updated_at,credential_form) SELECT 16000+n,1000+n,'perf','0000',FALSE,{credential_deleted},{key_created},{credential_deleted},'API_KEY' FROM seq;
      {models} INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) SELECT 4000+n,1000+n%10,15000+n,'Current Model '||CAST(n AS TEXT),1,1,2 FROM seq;
      {models} INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) SELECT 5000+n,4000+n,1000+n%10,1,CASE WHEN n IN (0,1) THEN 'Shared Frozen Name' ELSE 'Original Model '||CAST(n AS TEXT) END,'capacity-upstream-'||CAST(n AS TEXT),TRUE,TRUE,1 FROM seq;
      {models} INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) SELECT 15000+n,4000+n,1000+n%10,2,'Renamed Model '||CAST(n AS TEXT),'capacity-upstream-'||CAST(n AS TEXT),TRUE,TRUE,2 FROM seq;
      {models} INSERT INTO model_version_capability(model_version_id,capability) SELECT 5000+n,'CONVERSATION' FROM seq;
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

fn model_index(half: i64) -> String {
    format!("CASE WHEN n%7>0 THEN CASE WHEN n>{half} THEN 50 ELSE 0 END+n%7 ELSE (n/6)%100 END")
}

pub(super) async fn requests(database: &TestDatabase, backend: Backend, fixture: &Fixture) {
    let [user_a, user_b] = fixture.users;
    let start = fixture.history_start;
    let half = fixture.requests() / 2;
    let model = model_index(half);
    let requests = fixture.requests();
    let step = fixture.step_ms();
    let epoch = cyder_database::statistics::STATISTICS_SCHEMA_EPOCH;
    for first in (1..=requests).step_by(50_000) {
        let last = (first + 49_999).min(requests);
        let numbers = backend.numbers(first, last);
        let fingerprint = backend.fingerprint();
        database.execute_batch(format!(r#"BEGIN;
        {numbers} INSERT INTO request_record(record_id,request_id,user_id,username_snapshot,api_key_id,api_key_version_id,api_key_credential_id,logical_model_id,logical_model_version_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256,error_code,upstream_request_sent_after_ms,first_response_body_after_ms,first_token_after_ms)
        SELECT {RECORD_BASE}+n,'10000000-0000-4000-8000-'||substr('000000000000'||CAST(n AS TEXT),length('000000000000'||CAST(n AS TEXT))-11,12),CASE WHEN n%2=0 THEN {user_a} ELSE {user_b} END,CASE WHEN n%2=0 THEN 'pre1_capacity_0' ELSE 'pre1_capacity_1' END,8000+n%6,9000+n%6,10000+n%6,
        CASE WHEN n%97<>0 AND n%7>0 THEN 60000+n%7 ELSE NULL END,CASE WHEN n%97<>0 AND n%7>0 THEN CASE WHEN n>{half} THEN 62000 ELSE 61000 END+n%7 ELSE NULL END,
        CASE (n/600)%6 WHEN 0 THEN 'CONVERSATION' WHEN 1 THEN 'EMBEDDING' WHEN 2 THEN 'RERANK' WHEN 3 THEN 'IMAGE_GENERATION' WHEN 4 THEN 'IMAGE_EDIT' ELSE 'COUNT_TOKENS' END,CASE n%4 WHEN 0 THEN 'OPENAI' WHEN 1 THEN 'RESPONSES' WHEN 2 THEN 'ANTHROPIC' ELSE 'GEMINI' END,'Called Model '||CAST(n%100 AS TEXT),CASE WHEN n%97<>0 AND n%7>0 THEN 'LOGICAL' ELSE 'PHYSICAL' END,'BASE',CASE n%50 WHEN 0 THEN 'ERROR' WHEN 1 THEN 'CANCELLED' ELSE 'SUCCESS' END,'DOWNSTREAM_DELIVERY','body_started',{start}+(n-1)*{step},{start}+(n-1)*{step}+100,100,20,{fingerprint},{fingerprint},CASE n%50 WHEN 0 THEN 'UPSTREAM_HTTP_ERROR' WHEN 1 THEN 'REQUEST_CANCELLED' ELSE NULL END,CASE WHEN n%97<>0 THEN 10 ELSE NULL END,CASE WHEN n%97<>0 AND n%19<>0 THEN 20 ELSE NULL END,CASE WHEN n%97<>0 AND n%3=0 AND n%19<>0 THEN 30 ELSE NULL END FROM seq;
        {numbers} INSERT INTO request_record_detail(request_record_id,upstream_outcome,downstream_route_id,actual_response_mode,upstream_http_status,downstream_http_status) SELECT {RECORD_BASE}+n,CASE WHEN n%97=0 THEN 'NOT_DISPATCHED' WHEN n%50=0 THEN 'FAILED' ELSE 'SUCCEEDED' END,'openai.chat',CASE WHEN n%97=0 THEN 'NOT_FORMED' WHEN n%3=0 THEN 'STREAMING' ELSE 'NON_STREAMING' END,CASE WHEN n%97=0 THEN NULL WHEN n%50=0 THEN 429 ELSE 200 END,CASE WHEN n%50=0 THEN 429 ELSE 200 END FROM seq;
        {numbers} INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality)
        SELECT {RECORD_BASE}+n,0,'PRIMARY','CONVERSATION',1000+({model})%10,2000+({model})%10,4000+({model}),CASE WHEN n>{half} THEN 15000 ELSE 5000 END+({model}),CASE WHEN n>{half} THEN 'Renamed Model '||CAST(({model}) AS TEXT) WHEN ({model}) IN (0,1) THEN 'Shared Frozen Name' ELSE 'Original Model '||CAST(({model}) AS TEXT) END,'capacity-upstream-'||CAST(({model}) AS TEXT),6000+({model}),7000+({model}),'OPENAI_CHAT','FINAL' FROM seq WHERE n%97<>0;
        {numbers} INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality)
        SELECT {RECORD_BASE}+n,1,'HOSTED_IMAGE_TOOL','CONVERSATION',1009,2009,4099,15099,'Renamed Model 99','capacity-upstream-99',6099,7099,'OPENAI_CHAT','FINAL' FROM seq WHERE n%97<>0 AND n%13=0;
        {numbers} INSERT INTO request_usage_fact(request_record_id,schema_version,applicability,completeness,finality,request_count,known_token_lower_bound,producer_profile,created_at)
        SELECT {RECORD_BASE}+n,2,CASE WHEN n%97=0 THEN 'NOT_APPLICABLE' ELSE 'APPLICABLE' END,CASE WHEN n%97=0 OR n%17=0 THEN 'UNKNOWN' ELSE 'COMPLETE' END,'FINAL',CASE WHEN n%97=0 THEN NULL ELSE 1 END,CASE WHEN n%97=0 THEN 0 ELSE 8+CASE WHEN n%17=0 THEN 0 ELSE 3 END+CASE WHEN n%13=0 THEN 3 ELSE 0 END END,'OPENAI_CHAT',{start}+(n-1)*{step}+100 FROM seq;
        {numbers} INSERT INTO request_usage_quantity(request_record_id,component_ordinal,quantity_ordinal,measure,direction,modality,cache_kind,purpose,observation_scope,accounting_role,availability,quantity,source,unknown_reason)
        SELECT {RECORD_BASE}+n,0,q,'TOKEN',CASE WHEN q=3 THEN 'OUTPUT' ELSE 'INPUT' END,'TEXT',CASE q WHEN 0 THEN 'UNCACHED' WHEN 1 THEN 'WRITE' WHEN 2 THEN 'READ' ELSE 'NOT_APPLICABLE' END,'STANDARD','COMPONENT','CHARGEABLE',CASE WHEN q=3 AND n%17=0 THEN 'UNKNOWN' ELSE 'KNOWN' END,CASE WHEN q=3 AND n%17=0 THEN NULL ELSE CASE q WHEN 0 THEN 5 WHEN 1 THEN 1 WHEN 2 THEN 2 ELSE 3 END END,CASE WHEN q=3 AND n%17=0 THEN NULL ELSE 'GATEWAY_OBSERVED' END,CASE WHEN q=3 AND n%17=0 THEN 'NOT_OBSERVED' ELSE NULL END FROM seq CROSS JOIN (SELECT 0 AS q UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3) quantities WHERE n%97<>0;
        {numbers} INSERT INTO request_usage_quantity(request_record_id,component_ordinal,quantity_ordinal,measure,direction,modality,cache_kind,purpose,observation_scope,accounting_role,availability,quantity,source)
        SELECT {RECORD_BASE}+n,1,q,'TOKEN',CASE WHEN q=0 THEN 'INPUT' ELSE 'OUTPUT' END,'TEXT',CASE WHEN q=0 THEN 'UNCACHED' ELSE 'NOT_APPLICABLE' END,CASE WHEN q=2 THEN 'REASONING' ELSE 'STANDARD' END,'COMPONENT',CASE WHEN q=2 THEN 'DETAIL' ELSE 'CHARGEABLE' END,'KNOWN',CASE q WHEN 0 THEN 2 WHEN 1 THEN 1 ELSE 999 END,'GATEWAY_OBSERVED' FROM seq CROSS JOIN (SELECT 0 AS q UNION ALL SELECT 1 UNION ALL SELECT 2) quantities WHERE n%97<>0 AND n%13=0;
        {numbers} INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at)
        SELECT {RECORD_BASE}+n,family,kind,{epoch},{fingerprint},'PENDING',{start}+(n-1)*{step}+100 FROM seq CROSS JOIN (SELECT 'REQUEST' AS family,'NONE' AS kind UNION ALL SELECT 'USAGE','NONE' UNION ALL SELECT 'MONEY','WALLET_SOURCE') families;
        COMMIT;"#)).await.unwrap();
        println!(
            "{}",
            serde_json::json!({"backend":backend.name(),"seeded_requests":last,"requests":requests})
        );
    }
}

// Sparse formal diagnostics use the same validated context constructor as the
// native writer. Contexts are committed before their matching channel snapshot.
pub(super) async fn channels(database: &TestDatabase, backend: Backend, fixture: &Fixture) {
    use cyder_domain::{
        channel::*,
        enums::RequestOperation,
        model_diagnostics::*,
        request_evidence::{
            DiagnosticApiSelectionProof, FrozenGenerationApiPolicy, RequestRecordId,
        },
    };
    let mut statement = String::from("BEGIN;");
    let mut count = 0;
    for n in (29..=fixture.requests()).step_by(29) {
        if (n / 600) % 6 != 0 || n % 97 == 0 {
            continue;
        }
        let index = if n % 7 > 0 {
            if n > fixture.requests() / 2 {
                50 + n % 7
            } else {
                n % 7
            }
        } else {
            (n / 6) % 100
        };
        let provider = 1000 + index % 10;
        let version = if n > fixture.requests() / 2 {
            15000 + index
        } else {
            5000 + index
        };
        let api = if n % 2 == 0 {
            ChannelApiId::ChatCompletions
        } else {
            ChannelApiId::Responses
        };
        let contract = if n % 2 == 0 {
            ApiRequestContractId::ChatCompletions
        } else {
            ApiRequestContractId::Responses
        };
        let stream = n % 3 == 0;
        let case = if stream {
            DiagnosticCaseId::ConversationTextStreaming
        } else {
            DiagnosticCaseId::ConversationTextNonStreaming
        };
        let identity = FrozenChannelApiIdentity::try_new_current(FrozenChannelApiIdentityInput {
            provider_id: provider,
            provider_version_id: 2000 + index % 10,
            model_id: 4000 + index,
            model_version_id: version,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: api,
            },
            request_contract: contract,
            rules_version: CHANNEL_RULES_VERSION,
        })
        .unwrap();
        let selection = DiagnosticApiSelectionProof::capture(
            DiagnosticEntryKind::ModelAdvanced,
            case,
            identity,
            RequestOperation::Conversation,
            stream,
            16000 + index % 10,
            true,
            true,
            true,
            true,
            FrozenGenerationApiPolicy::capture(
                provider,
                2000 + index % 10,
                ChannelType::Openai,
                GenerationApiPolicy::initial(ChannelType::Openai),
            )
            .unwrap(),
        )
        .unwrap();
        let context = DiagnosticRequestContext::try_new(DiagnosticRequestContextInput {
            schema_version: DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION,
            request_id: RequestRecordId::parse(format!("10000000-0000-4000-8000-{n:012}")).unwrap(),
            entry_kind: DiagnosticEntryKind::ModelAdvanced,
            case_id: case,
            template_version: DIAGNOSTIC_TEMPLATE_VERSION,
            step_ordinal: 1,
            selection,
        })
        .unwrap();
        let prepared =
            cyder_database::model_diagnostics::PreparedRequestDiagnosticContextV1::try_new(
                &context,
                fixture.history_start + (n - 1) * fixture.step_ms() + 100,
            )
            .unwrap();
        let payload = prepared.payload.replace('\'', "''");
        let digest = prepared
            .digest
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let digest = match backend {
            Backend::Sqlite => format!("X'{digest}'"),
            Backend::Postgres => format!("decode('{digest}','hex')"),
        };
        statement.push_str(&format!("INSERT INTO request_diagnostic_context(request_record_id,schema_version,source,entry_kind,case_id,template_version,step_ordinal,provider_id,provider_version_id,model_id,model_version_id,channel_type,api_id,request_contract,operation,is_stream,provider_credential_id,credential_form,context_payload,context_sha256,created_at) VALUES({},1,'ADMIN_DIAGNOSTIC','MODEL_ADVANCED','{}',{},1,{},{},{},{},'OPENAI','{}','{}','CONVERSATION',{},{} ,'API_KEY','{}',{},{});",RECORD_BASE+n,prepared.case_id,prepared.template_version,provider,2000+index%10,4000+index,version,prepared.api_id,prepared.request_contract,stream,16000+index%10,payload,digest,prepared.created_at));
        count += 1;
        if count % 500 == 0 {
            statement.push_str("COMMIT;");
            database
                .execute_batch(std::mem::replace(&mut statement, String::from("BEGIN;")))
                .await
                .unwrap();
        }
    }
    statement.push_str("COMMIT;");
    database.execute_batch(statement).await.unwrap();
    database.execute_batch("INSERT INTO request_channel_api_snapshot(request_record_id,provider_id,provider_version_id,channel_type,api_id,request_contract,rules_version,selection_reason,provider_credential_id,credential_form,credential_key_prefix,credential_key_last4,actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes) SELECT r.record_id,e.provider_id,e.provider_version_id,'OPENAI',CASE (r.record_id-200000)%2 WHEN 0 THEN 'chat_completions' ELSE 'responses' END,CASE (r.record_id-200000)%2 WHEN 0 THEN 'CHAT_COMPLETIONS' ELSE 'RESPONSES' END,6,CASE WHEN d.request_record_id IS NULL THEN 'INSTANCE_DEFAULT' ELSE 'ADMIN_DIAGNOSTIC' END,e.provider_id+15000,'API_KEY','perf','0000','POST','http://127.0.0.1/fixture',FALSE,28 FROM request_record r JOIN request_execution_component e ON e.request_record_id=r.record_id AND e.component_role='PRIMARY' LEFT JOIN request_diagnostic_context d ON d.request_record_id=r.record_id WHERE r.operation='CONVERSATION';").await.unwrap();
    println!(
        "{}",
        serde_json::json!({"backend":backend.name(),"requests":fixture.requests(),"native_diagnostic_contexts":count,"channel_apis":["chat_completions","responses"]})
    );
}
