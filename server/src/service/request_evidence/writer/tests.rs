use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use cyder_database::{
    TestDatabase,
    terminal_v17::{BillingProfileSnapshotV17, ChannelSnapshotInputV17, TerminalRequestInputV17},
};
use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiId, ChannelApiIdentity, ChannelType},
    cost::{
        preflight::FrozenDispatchPricingV3,
        rate_card::CurrencyCode,
        rating::v4::{
            ComponentBillingContextV3, ComponentRatingContextV3, RatingContextV3, rate_cost_fact_v4,
        },
    },
    enums::{DownstreamProtocol, RequestOperation},
    model::BillingScene,
    request_evidence::{
        RequestRecordId,
        v17::{
            EvidenceEnvelopeV17, EvidenceEnvelopeV17Input, EvidenceTerminalStageV17,
            EvidenceTerminalStatusV17, EvidenceTerminalV17, ExecutionSnapshotV17, RequestRecordV17,
        },
    },
    usage::v2::{
        RequestUsageObservation, TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD, UsageAccountingRole,
        UsageComponentIdentity, UsageComponentObservation, UsageComponentRole, UsageFactFinality,
        UsageObservationSemantics, UsageProducerProfileV2, UsageQuantitySource,
    },
};

use super::*;

fn terminal_input(request_id: &str, record_id: i64) -> TerminalRequestInputV17 {
    let identity = UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::Conversation,
        1,
        10,
        11,
        "model",
        "upstream",
    )
    .unwrap();
    let mut component = UsageComponentObservation::new(
        identity.clone(),
        UsageProducerProfileV2::OpenAiConversation,
    )
    .unwrap();
    component
        .observe_quantity(
            TOKEN_INPUT_STANDARD,
            2,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
    component
        .observe_quantity(
            TOKEN_OUTPUT_STANDARD,
            3,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
    component.observe_terminal();
    let mut usage = RequestUsageObservation::default();
    usage.add_component(component).unwrap();
    let usage = usage.freeze(UsageFactFinality::Final).unwrap();
    let rating_component = ComponentRatingContextV3::try_new(
        identity.clone(),
        ComponentBillingContextV3::Free {
            retained_rate_card_id: None,
            retained_rate_card_version_id: None,
        },
        None,
        &CurrencyCode::parse("USD").unwrap(),
        100,
    )
    .unwrap();
    let rating = RatingContextV3::try_new(
        request_id,
        100,
        CurrencyCode::parse("USD").unwrap(),
        vec![rating_component],
    )
    .unwrap();
    let pricing = FrozenDispatchPricingV3::try_new(rating.clone(), None, None, &[]).unwrap();
    assert!(pricing.credit.is_none());
    let cost = rate_cost_fact_v4(&usage, &rating).unwrap();
    let record = RequestRecordV17::try_new(RequestRecordV17 {
        request_id: RequestRecordId::parse(request_id).unwrap(),
        api_key_id: 50,
        operation: RequestOperation::Conversation,
        downstream_protocol: DownstreamProtocol::Openai,
        execution: Some(ExecutionSnapshotV17 {
            actual_api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ChatCompletions,
            },
            request_contract: ApiRequestContractId::ChatCompletions,
            components: vec![identity],
            credit: None,
            dispatched_at: 100,
        }),
        terminal: EvidenceTerminalV17 {
            status: EvidenceTerminalStatusV17::Succeeded,
            stage: EvidenceTerminalStageV17::DownstreamDelivery,
            downstream_formed: true,
        },
    })
    .unwrap();
    let envelope = EvidenceEnvelopeV17::try_new(EvidenceEnvelopeV17Input {
        request_record: record,
        usage_fact: usage,
        rating_context: Some(rating),
        cost_fact: Some(cost),
        terminal_credit: None,
        diagnostics: Vec::new(),
        artifact_initial_manifests: Vec::new(),
    })
    .unwrap();
    TerminalRequestInputV17 {
        record_id,
        api_key_version_id: 51,
        api_key_credential_id: 52,
        client_request_id: None,
        client_ip: None,
        logical_model_id: None,
        logical_model_version_id: None,
        requested_model_name: "model".into(),
        base_requested_model_name: Some("model".into()),
        resolved_patch_suffix: None,
        requested_model_namespace: "PHYSICAL".into(),
        requested_model_variant: "BASE".into(),
        visibility: "headers_committed".into(),
        upstream_outcome: "SUCCEEDED".into(),
        actual_response_mode: "NON_STREAMING".into(),
        error_code: None,
        received_at: 90,
        persisted_at: 110,
        total_duration_ms: 20,
        upstream_request_sent_after_ms: Some(10),
        first_response_body_after_ms: Some(12),
        first_token_after_ms: Some(13),
        upstream_request_sent_at: Some(100),
        upstream_response_headers_after_ms: Some(11),
        upstream_first_body_chunk_after_ms: Some(12),
        max_upstream_response_idle_ms: Some(1),
        downstream_route_id: "openai.chat".into(),
        upstream_http_status: Some(200),
        downstream_http_status: Some(200),
        error_http_status: None,
        timeout_phase: None,
        retry_after_seconds: None,
        error_summary: None,
        error_summary_truncated: None,
        error_summary_original_bytes: None,
        channel: Some(ChannelSnapshotInputV17 {
            provider_version_id: 2,
            provider_credential_id: 3,
            credential_form: "API_KEY".into(),
            credential_key_prefix: "sk-test".into(),
            credential_key_last4: "test".into(),
            selection_reason: "ONLY_LEGAL_API".into(),
            rules_version: 3,
            actual_upstream_method: "POST".into(),
            actual_upstream_url: "https://example.test/v1/chat/completions".into(),
            actual_upstream_url_truncated: false,
            actual_upstream_url_original_bytes: 44,
        }),
        billing_profiles: vec![BillingProfileSnapshotV17 {
            component_id: 1,
            profile_id: 30,
            profile_version_id: 31,
        }],
        envelope,
    }
}

async fn seed_terminal_input_identities(database: &TestDatabase) {
    database
        .execute_batch(
            "BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
             VALUES(1,2,'writer-provider','Writer Provider',0,1,1);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(2,1,1,'Writer Provider',TRUE,'QUEUE',1,'OPENAI',1,'{}');
             INSERT INTO provider_credential(id,provider_id,credential_form,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at)
             VALUES(3,1,'API_KEY','sk-test','test',X'01',X'02',1,'fixture-fingerprint','fixture-hmac',TRUE,1,1);
             INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at)
             VALUES(10,1,11,'model',0,1,1);
             INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
             VALUES(11,10,1,1,'model','upstream',TRUE,TRUE,1);
             INSERT INTO model_version_capability(model_version_id,capability) VALUES(11,'CONVERSATION');
             INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at)
             VALUES(30,10,'CONVERSATION',31,0,1,1);
             INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,created_at)
             VALUES(31,30,10,1,'FREE',1);
             INSERT INTO api_key(id,current_version_id,current_name,revision,created_at,updated_at)
             VALUES(50,51,'writer-key',0,1,1);
             INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at)
             VALUES(51,50,1,'writer-key',TRUE,'ALLOW',1);
             INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at)
             VALUES(52,50,'fixture-hash','cyde','last',1);
             COMMIT;",
        )
        .await
        .unwrap();
}

struct CountingPersister {
    attempts: AtomicUsize,
    fail_first: bool,
}

#[async_trait::async_trait]
impl EvidencePersister for CountingPersister {
    async fn persist(
        &self,
        input: &TerminalRequestInputV17,
    ) -> Result<V17PersistOutcome, V17PersistenceError> {
        assert_eq!(input.envelope.schema_version(), 17);
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst);
        if self.fail_first && attempt == 0 {
            return Err(V17PersistenceError {
                category: EvidenceErrorCategory::Execution,
                transient: true,
            });
        }
        Ok(V17PersistOutcome::Inserted {
            request_record_id: input.record_id,
            credit_account: None,
        })
    }
}

#[test]
fn persistence_concurrency_remains_single_writer_for_sqlite() {
    assert_eq!(persistence_concurrency(DatabaseBackendKind::Sqlite, 32), 1);
    assert_eq!(persistence_concurrency(DatabaseBackendKind::Postgres, 3), 3);
}

#[tokio::test]
async fn v17_submission_retries_then_flushes_and_drains_under_the_same_owner() {
    let database = TestDatabase::new_sqlite_default("v17-writer-retry.sqlite").await;
    let persister = Arc::new(CountingPersister {
        attempts: AtomicUsize::new(0),
        fail_first: true,
    });
    let writer = EvidenceWriter::with_test_dependencies(
        database.runtime(),
        EvidenceWriterConfig {
            retry_initial_backoff_ms: 1,
            retry_max_backoff_ms: 1,
            ..EvidenceWriterConfig::default()
        },
        persister.clone(),
        Arc::new(TokioRetrySleeper),
    );
    let sequence = writer.allocate_submission_sequence();
    assert!(
        writer
            .admit_submission(EvidenceSubmission::new(
                sequence,
                terminal_input("12000000-0000-4000-8000-000000000001", 1001,),
            ))
            .await
            .accepted()
    );
    let flush = writer.flush().await.unwrap();
    assert_eq!(flush.inserted, 1);
    assert_eq!(flush.retry_attempts, 1);
    assert_eq!(persister.attempts.load(Ordering::SeqCst), 2);
    let drain = writer.close_and_drain().await;
    assert!(drain.completed);
    assert_eq!(drain.inserted, 1);
}

#[tokio::test]
async fn writer_rejects_new_v17_submission_after_owner_drain() {
    let database = TestDatabase::new_sqlite_default("v17-writer-closed.sqlite").await;
    let writer = EvidenceWriter::with_test_dependencies(
        database.runtime(),
        EvidenceWriterConfig::default(),
        Arc::new(CountingPersister {
            attempts: AtomicUsize::new(0),
            fail_first: false,
        }),
        Arc::new(TokioRetrySleeper),
    );
    assert!(writer.close_and_drain().await.completed);
    let outcome = writer
        .admit_submission(EvidenceSubmission::new(
            writer.allocate_submission_sequence(),
            terminal_input("12000000-0000-4000-8000-000000000002", 1002),
        ))
        .await;
    assert!(matches!(outcome, EvidenceAdmissionResult::Gap { .. }));
}

#[tokio::test]
async fn repository_writer_persists_a_v17_graph_visible_to_manager_queries() {
    let database = TestDatabase::new_sqlite_default("v17-writer-repository.sqlite").await;
    seed_terminal_input_identities(&database).await;
    let existing = terminal_input("12000000-0000-4000-8000-000000000003", 1003);
    assert_eq!(
        cyder_database::terminal_v17::TerminalStoreV17::persist(&database, existing.clone(),)
            .await
            .unwrap(),
        cyder_database::terminal_v17::TerminalPersistOutcomeV17::Inserted
    );
    let restarted = EvidenceWriter::new(database.runtime());
    assert!(restarted.admit_input(existing).await.accepted());
    let restart_flush = restarted.flush().await.unwrap();
    assert_eq!(restart_flush.inserted, 0, "{restart_flush:?}");
    assert_eq!(restart_flush.already_persisted, 1, "{restart_flush:?}");
    assert!(restarted.close_and_drain().await.completed);

    let writer = EvidenceWriter::new(database.runtime());
    let request_id = "12000000-0000-4000-8000-000000000004";
    assert!(
        writer
            .admit_input(terminal_input(request_id, 1004))
            .await
            .accepted()
    );
    let flush = writer.flush().await.unwrap();
    assert_eq!(flush.inserted, 1, "{flush:?}");

    let row =
        cyder_database::query_v2::QueryV2Repository::get_request(&database, request_id.to_string())
            .await
            .unwrap();
    assert_eq!(row.status, "SUCCESS");
    assert_eq!(row.terminal_stage, "DOWNSTREAM_DELIVERY");
    assert_eq!(row.usage_finality.as_deref(), Some("FINAL"));
    assert_eq!(row.cost.component_count, 1);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}
