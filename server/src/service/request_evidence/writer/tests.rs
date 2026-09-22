use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use cyder_database::{
    TestDatabase,
    model_diagnostics::PreparedRequestDiagnosticContextV1,
    terminal_v17::{BillingProfileSnapshotV17, ChannelSnapshotInputV17, TerminalRequestInputV17},
};
use cyder_domain::{
    channel::{
        ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity, ChannelType,
        FrozenChannelApiIdentity, FrozenChannelApiIdentityInput, GenerationApiPolicy,
    },
    cost::{
        preflight::FrozenDispatchPricingV3,
        rate_card::CurrencyCode,
        rating::v4::{
            ComponentBillingContextV3, ComponentRatingContextV3, RatingContextV3, rate_cost_fact_v4,
        },
    },
    enums::{DownstreamProtocol, RequestOperation},
    model::BillingScene,
    model_diagnostics::{
        DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION, DIAGNOSTIC_TEMPLATE_VERSION, DiagnosticCaseId,
        DiagnosticEntryKind, DiagnosticRequestContext, DiagnosticRequestContextInput,
    },
    request_evidence::{
        DiagnosticApiSelectionProof, FrozenGenerationApiPolicy, RequestRecordId,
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
use crate::service::request_evidence::{
    RequestCompletionCostApplicability, RequestCompletionReceiver,
};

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
        diagnostic_context: None,
        billing_profiles: vec![BillingProfileSnapshotV17 {
            component_id: 1,
            profile_id: 30,
            profile_version_id: 31,
        }],
        envelope,
    }
}

fn diagnostic_terminal_input(
    request_id: &str,
    record_id: i64,
    case_id: DiagnosticCaseId,
) -> TerminalRequestInputV17 {
    let mut input = terminal_input(request_id, record_id);
    input.channel.as_mut().unwrap().selection_reason = "ADMIN_DIAGNOSTIC".into();
    input.channel.as_mut().unwrap().rules_version = i64::from(CHANNEL_RULES_VERSION.0);
    input.diagnostic_context = Some(prepared_diagnostic_context(request_id, case_id));
    input
}

fn prepared_diagnostic_context(
    request_id: &str,
    case_id: DiagnosticCaseId,
) -> PreparedRequestDiagnosticContextV1 {
    let api = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ChatCompletions,
    };
    let identity = FrozenChannelApiIdentity::try_new_current(FrozenChannelApiIdentityInput {
        provider_id: 1,
        provider_version_id: 2,
        model_id: 10,
        model_version_id: 11,
        api,
        request_contract: ApiRequestContractId::ChatCompletions,
        rules_version: CHANNEL_RULES_VERSION,
    })
    .unwrap();
    let selection = DiagnosticApiSelectionProof::capture(
        DiagnosticEntryKind::ModelAdvanced,
        case_id,
        identity,
        RequestOperation::Conversation,
        false,
        3,
        true,
        true,
        true,
        true,
        FrozenGenerationApiPolicy::capture(
            1,
            2,
            ChannelType::Openai,
            GenerationApiPolicy::initial(ChannelType::Openai),
        )
        .unwrap(),
    )
    .unwrap();
    let context = DiagnosticRequestContext::try_new(DiagnosticRequestContextInput {
        schema_version: DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION,
        request_id: RequestRecordId::parse(request_id).unwrap(),
        entry_kind: DiagnosticEntryKind::ModelAdvanced,
        case_id,
        template_version: DIAGNOSTIC_TEMPLATE_VERSION,
        step_ordinal: 1,
        selection,
    })
    .unwrap();
    PreparedRequestDiagnosticContextV1::try_new(&context, 110).unwrap()
}

fn predispatch_diagnostic_terminal_input(
    request_id: &str,
    record_id: i64,
) -> TerminalRequestInputV17 {
    let mut input = terminal_input(request_id, record_id);
    let record = RequestRecordV17::try_new(RequestRecordV17 {
        request_id: RequestRecordId::parse(request_id).unwrap(),
        api_key_id: 50,
        operation: RequestOperation::Conversation,
        downstream_protocol: DownstreamProtocol::Openai,
        execution: None,
        terminal: EvidenceTerminalV17 {
            status: EvidenceTerminalStatusV17::Rejected,
            stage: EvidenceTerminalStageV17::PreDispatch,
            downstream_formed: false,
        },
    })
    .unwrap();
    input.envelope = EvidenceEnvelopeV17::try_new(EvidenceEnvelopeV17Input {
        request_record: record,
        usage_fact: cyder_domain::usage::v2::RequestUsageFact::not_applicable(),
        rating_context: None,
        cost_fact: None,
        terminal_credit: None,
        diagnostics: Vec::new(),
        artifact_initial_manifests: Vec::new(),
    })
    .unwrap();
    input.visibility = "not_visible".into();
    input.upstream_outcome = "NOT_DISPATCHED".into();
    input.actual_response_mode = "NOT_FORMED".into();
    input.error_code = Some("INVALID_REQUEST_ERROR".into());
    input.upstream_request_sent_after_ms = None;
    input.first_response_body_after_ms = None;
    input.first_token_after_ms = None;
    input.upstream_request_sent_at = None;
    input.upstream_response_headers_after_ms = None;
    input.upstream_first_body_chunk_after_ms = None;
    input.max_upstream_response_idle_ms = None;
    input.upstream_http_status = None;
    input.downstream_http_status = Some(400);
    input.error_http_status = Some(400);
    input.channel = None;
    input.billing_profiles.clear();
    input.diagnostic_context = Some(prepared_diagnostic_context(
        request_id,
        DiagnosticCaseId::ConversationTextNonStreaming,
    ));
    input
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

fn submission_with_receipt(
    sequence: SubmissionSequence,
    input: TerminalRequestInputV17,
) -> (EvidenceSubmission, RequestCompletionReceiver) {
    submission_with_terminal_receipt(
        sequence,
        input,
        cyder_domain::enums::RequestRecordStatus::Success,
        cyder_domain::enums::ExecutionStage::DownstreamSend,
    )
}

fn submission_with_terminal_receipt(
    sequence: SubmissionSequence,
    input: TerminalRequestInputV17,
    request_status: cyder_domain::enums::RequestRecordStatus,
    terminal_stage: cyder_domain::enums::ExecutionStage,
) -> (EvidenceSubmission, RequestCompletionReceiver) {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let mut completion = RequestCompletionNotifier::new(
        sender,
        input.envelope.request_id().clone(),
        request_status,
        terminal_stage,
        true,
    );
    completion.set_envelope(&input.envelope);
    (
        EvidenceSubmission::with_resources(sequence, input, Vec::new(), None, Some(completion)),
        RequestCompletionReceiver::new(receiver),
    )
}

struct FixedPersister(Result<V17PersistOutcome, V17PersistenceError>);

#[async_trait::async_trait]
impl EvidencePersister for FixedPersister {
    async fn persist(
        &self,
        _input: &TerminalRequestInputV17,
    ) -> Result<V17PersistOutcome, V17PersistenceError> {
        self.0.clone()
    }
}

struct PanickingPersister;

#[async_trait::async_trait]
impl EvidencePersister for PanickingPersister {
    async fn persist(
        &self,
        _input: &TerminalRequestInputV17,
    ) -> Result<V17PersistOutcome, V17PersistenceError> {
        panic!("scripted persistence panic")
    }
}

struct BlockingPersistedSink {
    started: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
}

#[async_trait::async_trait]
impl RequestRecordPersistedSink for BlockingPersistedSink {
    async fn on_request_record_persisted(
        &self,
        _context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError> {
        self.started.notify_one();
        self.release.notified().await;
        Ok(())
    }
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
async fn completion_receipt_distinguishes_existing_failure_and_worker_panic_without_rerating() {
    for (suffix, persister, expected) in [
        (
            "existing",
            Arc::new(FixedPersister(Ok(V17PersistOutcome::AlreadyPersisted)))
                as Arc<dyn EvidencePersister>,
            RequestCompletionPersistence::AlreadyPersisted,
        ),
        (
            "failure",
            Arc::new(FixedPersister(Err(V17PersistenceError {
                category: EvidenceErrorCategory::Invariant,
                transient: false,
            }))) as Arc<dyn EvidencePersister>,
            RequestCompletionPersistence::Failed {
                reason: EvidenceGapReason::PermanentPersistenceError,
                error_category: Some(EvidenceErrorCategory::Invariant),
            },
        ),
        (
            "panic",
            Arc::new(PanickingPersister) as Arc<dyn EvidencePersister>,
            RequestCompletionPersistence::Failed {
                reason: EvidenceGapReason::WorkerPanicked,
                error_category: Some(EvidenceErrorCategory::Invariant),
            },
        ),
    ] {
        let database_name = format!("v17-completion-receipt-{suffix}.sqlite");
        let database = TestDatabase::new_sqlite_default(&database_name).await;
        let writer = EvidenceWriter::with_test_dependencies(
            database.runtime(),
            EvidenceWriterConfig {
                max_persist_attempts: 1,
                ..EvidenceWriterConfig::default()
            },
            persister,
            Arc::new(TokioRetrySleeper),
        );
        let sequence = writer.allocate_submission_sequence();
        let (submission, receiver) = submission_with_receipt(
            sequence,
            terminal_input("12000000-0000-4000-8000-000000000020", 1020),
        );
        assert!(writer.admit_submission(submission).await.accepted());
        let receipt = receiver
            .wait_until(tokio::time::Instant::now() + std::time::Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(receipt.persistence, expected);
        assert_eq!(
            receipt.cost.applicability,
            RequestCompletionCostApplicability::Applicable
        );
        assert_eq!(receipt.cost.currency.as_ref().unwrap().as_str(), "USD");
        assert_eq!(receipt.cost.amount_picos.unwrap().get(), 0);
        assert_eq!(
            receipt.cost.completeness,
            cyder_domain::model_diagnostics::CostCompleteness::Complete
        );
        assert_eq!(receipt.cost.component_count, 1);
        assert_eq!(receipt.cost.unknown_component_count, 0);
        assert_eq!(receipt.cost.incomplete_component_count, 0);
        assert_eq!(receipt.cost.settlement_status, None);
        assert!(writer.close_and_drain().await.completed);
        database.runtime().close_and_drain().await;
    }
}

#[tokio::test]
async fn dropping_completion_receiver_does_not_cancel_writer_or_duplicate_persistence() {
    let database = TestDatabase::new_sqlite_default("v17-completion-receiver-dropped.sqlite").await;
    let persister = Arc::new(CountingPersister {
        attempts: AtomicUsize::new(0),
        fail_first: false,
    });
    let writer = EvidenceWriter::with_test_dependencies(
        database.runtime(),
        EvidenceWriterConfig::default(),
        persister.clone(),
        Arc::new(TokioRetrySleeper),
    );
    let sequence = writer.allocate_submission_sequence();
    let (submission, receiver) = submission_with_receipt(
        sequence,
        terminal_input("12000000-0000-4000-8000-000000000021", 1021),
    );
    drop(receiver);
    assert!(writer.admit_submission(submission).await.accepted());
    let flush = writer.flush().await.unwrap();
    assert_eq!(flush.inserted, 1);
    assert_eq!(persister.attempts.load(Ordering::SeqCst), 1);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn committed_upstream_failure_receipt_keeps_the_request_terminal_outcome() {
    let database = TestDatabase::new_sqlite_default("v17-completion-upstream-failure.sqlite").await;
    let writer = EvidenceWriter::with_test_dependencies(
        database.runtime(),
        EvidenceWriterConfig::default(),
        Arc::new(FixedPersister(Ok(V17PersistOutcome::Inserted {
            request_record_id: 1022,
            credit_account: None,
        }))),
        Arc::new(TokioRetrySleeper),
    );
    let sequence = writer.allocate_submission_sequence();
    let (submission, receiver) = submission_with_terminal_receipt(
        sequence,
        terminal_input("12000000-0000-4000-8000-000000000022", 1022),
        cyder_domain::enums::RequestRecordStatus::Error,
        cyder_domain::enums::ExecutionStage::UpstreamResponse,
    );
    assert!(writer.admit_submission(submission).await.accepted());
    let receipt = receiver
        .wait_until(tokio::time::Instant::now() + std::time::Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(
        receipt.request_status,
        cyder_domain::enums::RequestRecordStatus::Error
    );
    assert_eq!(
        receipt.terminal_stage,
        cyder_domain::enums::ExecutionStage::UpstreamResponse
    );
    assert_eq!(receipt.persistence, RequestCompletionPersistence::Inserted);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn inserted_receipt_waits_for_owned_post_commit_cleanup_without_global_flush() {
    let database = TestDatabase::new_sqlite_default("v17-completion-post-commit.sqlite").await;
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let sink = Arc::new(BlockingPersistedSink {
        started: Arc::clone(&started),
        release: Arc::clone(&release),
    });
    let writer = EvidenceWriter::with_test_dependencies_and_sink(
        database.runtime(),
        EvidenceWriterConfig::default(),
        Arc::new(FixedPersister(Ok(V17PersistOutcome::Inserted {
            request_record_id: 1023,
            credit_account: None,
        }))),
        Arc::new(TokioRetrySleeper),
        sink,
    );
    let sequence = writer.allocate_submission_sequence();
    let (submission, receiver) = submission_with_receipt(
        sequence,
        terminal_input("12000000-0000-4000-8000-000000000023", 1023),
    );
    assert!(writer.admit_submission(submission).await.accepted());
    started.notified().await;
    let receipt_task = tokio::spawn(
        receiver.wait_until(tokio::time::Instant::now() + std::time::Duration::from_secs(2)),
    );
    tokio::task::yield_now().await;
    assert!(!receipt_task.is_finished());
    release.notify_one();
    let receipt = receipt_task.await.unwrap().unwrap();
    assert_eq!(receipt.persistence, RequestCompletionPersistence::Inserted);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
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

#[tokio::test]
async fn model_diagnostics_context_is_atomic_idempotent_and_part_of_conflict_identity() {
    let database = TestDatabase::new_sqlite_default("v17-diagnostic-context.sqlite").await;
    seed_terminal_input_identities(&database).await;
    let request_id = "12000000-0000-4000-8000-000000000005";
    let input = diagnostic_terminal_input(
        request_id,
        1005,
        DiagnosticCaseId::ConversationTextNonStreaming,
    );
    let canonical_size = input.envelope.canonical_size_bytes();
    assert!(input.canonical_size_bytes() > canonical_size);
    assert_eq!(
        cyder_database::terminal_v17::TerminalStoreV17::persist(&database, input.clone())
            .await
            .unwrap(),
        cyder_database::terminal_v17::TerminalPersistOutcomeV17::Inserted
    );
    let stored =
        cyder_database::model_diagnostics::RequestDiagnosticContextRepository::load_by_request_id(
            &database,
            request_id.into(),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.case_id(),
        DiagnosticCaseId::ConversationTextNonStreaming
    );
    assert_eq!(
        cyder_database::terminal_v17::TerminalStoreV17::persist(&database, input)
            .await
            .unwrap(),
        cyder_database::terminal_v17::TerminalPersistOutcomeV17::Existing
    );

    let conflicting =
        diagnostic_terminal_input(request_id, 1005, DiagnosticCaseId::ConversationReasoning);
    assert!(matches!(
        cyder_database::terminal_v17::TerminalStoreV17::persist(&database, conflicting).await,
        Err(cyder_database::terminal_v17::TerminalStoreV17Error::IdempotencyConflict)
    ));
    let summary =
        cyder_database::terminal_v17::TerminalStoreV17::load_summary(&database, request_id.into())
            .await
            .unwrap();
    assert_eq!(summary.cost_components, 1);
    assert_eq!(summary.debit_count, 0);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn model_diagnostics_predispatch_failure_persists_context_without_channel_or_execution() {
    let database = TestDatabase::new_sqlite_default("v17-diagnostic-predispatch.sqlite").await;
    seed_terminal_input_identities(&database).await;
    let request_id = "12000000-0000-4000-8000-000000000006";
    let input = predispatch_diagnostic_terminal_input(request_id, 1006);
    assert_eq!(
        cyder_database::terminal_v17::TerminalStoreV17::persist(&database, input)
            .await
            .unwrap(),
        cyder_database::terminal_v17::TerminalPersistOutcomeV17::Inserted
    );
    let context =
        cyder_database::model_diagnostics::RequestDiagnosticContextRepository::load_by_request_id(
            &database,
            request_id.into(),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(context.selection().identity().model_id(), 10);
    let summary =
        cyder_database::terminal_v17::TerminalStoreV17::load_summary(&database, request_id.into())
            .await
            .unwrap();
    assert_eq!(summary.execution_components, 0);
    assert_eq!(summary.cost_components, 0);
    assert_eq!(summary.debit_count, 0);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn model_diagnostics_invalid_context_rolls_back_the_entire_terminal_graph() {
    let database = TestDatabase::new_sqlite_default("v17-diagnostic-rollback.sqlite").await;
    seed_terminal_input_identities(&database).await;
    let request_id = "12000000-0000-4000-8000-000000000007";
    let mut missing = diagnostic_terminal_input(
        request_id,
        1007,
        DiagnosticCaseId::ConversationTextNonStreaming,
    );
    missing.diagnostic_context = None;
    assert!(matches!(
        cyder_database::terminal_v17::TerminalStoreV17::persist(&database, missing).await,
        Err(cyder_database::terminal_v17::TerminalStoreV17Error::InvalidInput)
    ));
    let mut foreign = diagnostic_terminal_input(
        request_id,
        1007,
        DiagnosticCaseId::ConversationTextNonStreaming,
    );
    foreign.diagnostic_context.as_mut().unwrap().model_id = 999;
    assert!(matches!(
        cyder_database::terminal_v17::TerminalStoreV17::persist(&database, foreign).await,
        Err(cyder_database::terminal_v17::TerminalStoreV17Error::InvalidInput)
    ));
    let mut malformed = diagnostic_terminal_input(
        request_id,
        1007,
        DiagnosticCaseId::ConversationTextNonStreaming,
    );
    malformed.diagnostic_context.as_mut().unwrap().payload = "{".into();
    assert!(
        cyder_database::terminal_v17::TerminalStoreV17::persist(&database, malformed)
            .await
            .is_err()
    );
    let mut invalid = diagnostic_terminal_input(
        request_id,
        1007,
        DiagnosticCaseId::ConversationTextNonStreaming,
    );
    invalid.diagnostic_context.as_mut().unwrap().entry_kind =
        "MODEL_ADVANCED'); DROP TABLE request_record;--".into();
    assert!(
        cyder_database::terminal_v17::TerminalStoreV17::persist(&database, invalid)
            .await
            .is_err()
    );
    assert!(
        cyder_database::model_diagnostics::RequestDiagnosticContextRepository::load_by_request_id(
            &database,
            request_id.into(),
        )
        .await
        .unwrap()
        .is_none()
    );
    assert_eq!(
        cyder_database::terminal_v17::TerminalStoreV17::persist(
            &database,
            diagnostic_terminal_input(
                request_id,
                1007,
                DiagnosticCaseId::ConversationTextNonStreaming,
            ),
        )
        .await
        .unwrap(),
        cyder_database::terminal_v17::TerminalPersistOutcomeV17::Inserted
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn model_diagnostics_database_rejects_admin_channel_without_matching_context() {
    let database = TestDatabase::new_sqlite_default("v17-diagnostic-db-cross-check.sqlite").await;
    seed_terminal_input_identities(&database).await;
    let request_id = "12000000-0000-4000-8000-000000000008";
    let mut ordinary_predispatch = predispatch_diagnostic_terminal_input(request_id, 1008);
    ordinary_predispatch.diagnostic_context = None;
    assert_eq!(
        cyder_database::terminal_v17::TerminalStoreV17::persist(&database, ordinary_predispatch,)
            .await
            .unwrap(),
        cyder_database::terminal_v17::TerminalPersistOutcomeV17::Inserted
    );
    let result = database
        .execute_batch(
            "INSERT INTO request_channel_api_snapshot(
                request_record_id,provider_id,provider_version_id,channel_type,api_id,
                request_contract,rules_version,selection_reason,provider_credential_id,
                credential_form,credential_key_prefix,credential_key_last4,
                patch_snapshot_schema_version,patch_snapshot_payload,patch_snapshot_sha256,
                actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,
                actual_upstream_url_original_bytes
             ) VALUES(
                1008,1,2,'OPENAI','chat_completions','CHAT_COMPLETIONS',5,
                'ADMIN_DIAGNOSTIC',3,'API_KEY','sk-test','test',NULL,NULL,NULL,
                'POST','https://example.test/v1/chat/completions',FALSE,44
             );",
        )
        .await;
    assert!(result.is_err());
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn model_diagnostics_context_bytes_are_reserved_by_writer_admission() {
    let database = TestDatabase::new_sqlite_default("v17-diagnostic-byte-budget.sqlite").await;
    let input = diagnostic_terminal_input(
        "12000000-0000-4000-8000-000000000009",
        1009,
        DiagnosticCaseId::ConversationTextNonStreaming,
    );
    let envelope_bytes = input.envelope.canonical_size_bytes();
    assert!(input.canonical_size_bytes() > envelope_bytes);
    let writer = EvidenceWriter::with_test_dependencies(
        database.runtime(),
        EvidenceWriterConfig {
            max_buffered_bytes: envelope_bytes,
            ..EvidenceWriterConfig::default()
        },
        Arc::new(CountingPersister {
            attempts: AtomicUsize::new(0),
            fail_first: false,
        }),
        Arc::new(TokioRetrySleeper),
    );
    assert!(matches!(
        writer.admit_input(input).await,
        EvidenceAdmissionResult::Gap { .. }
    ));
    assert!(writer.close_and_drain().await.completed);
}
