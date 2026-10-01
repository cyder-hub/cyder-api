use std::{sync::Arc, time::Instant};

use cyder_database::TestDatabase;
use cyder_domain::{
    channel::{
        ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity, ChannelType,
        FrozenChannelApiIdentity, FrozenChannelApiIdentityInput, GenerationApiPolicy,
    },
    enums::{
        DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation, RequestRecordStatus,
        RequestStreamMode, ResponseVisibility,
    },
    model_diagnostics::{
        DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION, DIAGNOSTIC_TEMPLATE_VERSION, DiagnosticCaseId,
        DiagnosticEntryKind, DiagnosticRequestContext, DiagnosticRequestContextInput,
    },
    request_evidence::{
        ApiKeySnapshot, DiagnosticApiSelectionProof, ErrorFacts, FrozenGenerationApiPolicy,
        RequestRecordId,
    },
};

use super::*;
use crate::service::request_evidence::{
    RequestCompletionCostApplicability, RequestCompletionWaitError,
};

fn start(request_id: &str) -> RequestEvidenceStart {
    RequestEvidenceStart {
        request_id: request_id.to_owned(),
        observation: crate::logging::RequestObservationContext::for_test(request_id),
        client_request_id: Some("client-1".into()),
        api_key: ApiKeySnapshot {
            id: 50,
            version_id: 51,
            credential_id: 52,
            name: "key".into(),
            key_prefix: "cyder".into(),
            key_last4: "last".into(),
        },
        user_identity: None,
        client_ip: Some("127.0.0.1".into()),
        operation: RequestOperation::Conversation,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: RequestStreamMode::NonStreaming,
        downstream_method: "POST".into(),
        downstream_request_url: None,
        received_at: 1,
        received_instant: Instant::now(),
    }
}

#[path = "../../../../../crates/database/tests/fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod user_transition;

#[tokio::test]
async fn user_foundation_finalizer_persists_v20_user_identity_on_a_rejected_request() {
    use cyder_database::{
        api_key::ApiKeyIssuance,
        terminal_v19::TerminalStoreV19,
        user::{CreateUserInput, CreateUserKeyInput, UserKeyRepository, UserRepository},
    };
    use cyder_domain::{
        credit::{AccountCurrency, ManagerAmountMicros},
        user::UserIdentity,
    };
    let database = TestDatabase::new_sqlite_default("user-foundation-finalizer-v20.sqlite").await;
    assert!(user_transition::apply(&database, false).unwrap());
    user_transition::install_key_policy_for_test(&database, 100).await;
    user_transition::install_sensitive_content_for_test(&database).await;
    let user = UserRepository::create_with_account(
        database.runtime().as_ref(),
        CreateUserInput {
            username: "v20_owner".into(),
            nickname: "V20 Owner".into(),
            currency: AccountCurrency::Cny,
            opening_balance: ManagerAmountMicros::try_new(1).unwrap(),
            created_at: 1,
        },
    )
    .await
    .unwrap();
    let key = UserKeyRepository::issue(
        database.runtime().as_ref(),
        CreateUserKeyInput {
            user_id: user.user.id(),
            name: "v20-owner-key".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: 2,
        },
        &ApiKeyIssuance::new(
            database.runtime().id_generator().generate_id(),
            "cyder-v20-owner",
            None,
        ),
    )
    .await
    .unwrap();
    let request_id = "13000000-0000-4000-8000-000000000020";
    let mut input = start(request_id);
    input.api_key.id = key.id;
    input.api_key.version_id = key.current_version_id;
    input.api_key.credential_id = key.credential_id;
    input.user_identity = Some(UserIdentity::try_new(user.user.id(), "v20_owner").unwrap());
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), input).unwrap();
    let error = ErrorFacts::try_new(
        ProxyErrorCode::InvalidRequestError,
        400,
        None,
        None,
        "invalid request",
    )
    .unwrap();
    assert_eq!(
        handle
            .finish_error_async(ExecutionStage::Parse, ResponseVisibility::NotVisible, error)
            .await,
        RequestEvidenceFinish::Submitted
    );
    let flush = writer.flush().await.unwrap();
    assert_eq!(flush.inserted, 1);
    assert_eq!(flush.gaps, 0);
    let safe = cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
        database.runtime().as_ref(),
        request_id.into(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(safe.input().user_id, user.user.id());
    assert_eq!(
        safe.input().status,
        cyder_domain::sensitive_content::EvaluationStatus::NotEvaluated
    );
    assert!(
        handle
            .sensitive_evaluation()
            .unwrap()
            .update(|facts| facts.restorations = 1)
            .is_err()
    );
    let summary = TerminalStoreV19::load_summary(database.runtime().as_ref(), request_id.into())
        .await
        .unwrap();
    assert_eq!(summary.evidence_schema_version, 20);
    let owner =
        crate::persistence_fixture::sqlite_request_owner(database.database_url(), request_id);
    assert_eq!(owner, (user.user.id(), "v20_owner".to_owned()));
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

fn diagnostic_context(request_id: &str) -> DiagnosticRequestContext {
    let identity = FrozenChannelApiIdentity::try_new_current(FrozenChannelApiIdentityInput {
        provider_id: 1,
        provider_version_id: 2,
        model_id: 10,
        model_version_id: 11,
        api: ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        },
        request_contract: ApiRequestContractId::ChatCompletions,
        rules_version: CHANNEL_RULES_VERSION,
    })
    .unwrap();
    let selection = DiagnosticApiSelectionProof::capture(
        DiagnosticEntryKind::ModelAdvanced,
        DiagnosticCaseId::ConversationTextNonStreaming,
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
    DiagnosticRequestContext::try_new(DiagnosticRequestContextInput {
        schema_version: DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION,
        request_id: RequestRecordId::parse(request_id).unwrap(),
        entry_kind: DiagnosticEntryKind::ModelAdvanced,
        case_id: DiagnosticCaseId::ConversationTextNonStreaming,
        template_version: DIAGNOSTIC_TEMPLATE_VERSION,
        step_ordinal: 1,
        selection,
    })
    .unwrap()
}

async fn seed_diagnostic_identities(database: &TestDatabase) {
    database
        .execute_batch(
            "BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at) VALUES(1,2,'diagnostic-provider','Diagnostic Provider',0,1,1);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(2,1,1,'Diagnostic Provider',TRUE,'QUEUE',1,'OPENAI',1,'{}');
             INSERT INTO provider_credential(id,provider_id,credential_form,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at) VALUES(3,1,'API_KEY','sk-test','test',X'01',X'02',1,'fixture-fingerprint','fixture-hmac',TRUE,1,1);
             INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(10,1,11,'model',0,1,1);
             INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(11,10,1,1,'model','upstream',TRUE,TRUE,1);
             INSERT INTO model_version_capability(model_version_id,capability) VALUES(11,'CONVERSATION');
             INSERT INTO api_key(id,current_version_id,current_name,revision,created_at,updated_at) VALUES(50,51,'key',0,1,1);
             INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at) VALUES(51,50,1,'key',TRUE,'ALLOW',1);
             INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at) VALUES(52,50,'fixture-hash','cyder','last',1);
             COMMIT;",
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn terminal_latch_remains_the_only_finalization_owner() {
    let database = TestDatabase::new_sqlite_default("v17-terminal-latch.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let handle = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        start("13000000-0000-4000-8000-000000000001"),
    )
    .unwrap();
    let error = ErrorFacts::try_new(
        ProxyErrorCode::InvalidRequestError,
        400,
        None,
        None,
        "invalid request",
    )
    .unwrap();
    assert_eq!(
        handle
            .finish_error_async(
                ExecutionStage::Parse,
                ResponseVisibility::NotVisible,
                error.clone(),
            )
            .await,
        RequestEvidenceFinish::Submitted
    );
    assert_eq!(
        handle
            .finish_error_async(ExecutionStage::Parse, ResponseVisibility::NotVisible, error,)
            .await,
        RequestEvidenceFinish::AlreadyTerminal
    );
    let flush = writer.flush().await.unwrap();
    assert_eq!(flush.target_sequence.get(), 1);
    assert_eq!(flush.inserted + flush.gaps, 1);
    assert!(writer.close_and_drain().await.completed);
}

#[tokio::test]
async fn invalid_request_identity_is_rejected_before_a_terminal_owner_is_created() {
    let database = TestDatabase::new_sqlite_default("v17-invalid-id.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let result = RequestEvidenceHandle::try_new(writer, start("not-a-request-id"));
    assert!(result.is_err());
}

#[tokio::test]
async fn model_diagnostics_context_flows_through_finalizer_into_the_atomic_terminal_write() {
    let database = TestDatabase::new_sqlite_default("v17-handle-diagnostic-context.sqlite").await;
    seed_diagnostic_identities(&database).await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "13000000-0000-4000-8000-000000000002";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id)).unwrap();
    assert!(handle.bind_diagnostic_context(diagnostic_context(request_id)));
    assert!(!handle.bind_diagnostic_context(diagnostic_context(request_id)));
    let error = ErrorFacts::try_new(
        ProxyErrorCode::InvalidRequestError,
        400,
        None,
        None,
        "diagnostic pre-dispatch rejection",
    )
    .unwrap();
    assert_eq!(
        handle
            .finish_error_async(ExecutionStage::Parse, ResponseVisibility::NotVisible, error,)
            .await,
        RequestEvidenceFinish::Submitted
    );
    let flush = writer.flush().await.unwrap();
    assert_eq!(flush.inserted, 1, "{flush:?}");
    let stored =
        cyder_database::model_diagnostics::RequestDiagnosticContextRepository::load_by_request_id(
            &database,
            request_id.into(),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.selection().identity().model_version_id(), 11);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn diagnostic_completion_receipt_reports_the_committed_predispatch_terminal_without_flush() {
    let database = TestDatabase::new_sqlite_default("v17-diagnostic-completion.sqlite").await;
    seed_diagnostic_identities(&database).await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "13000000-0000-4000-8000-000000000003";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id)).unwrap();
    assert!(handle.bind_diagnostic_context(diagnostic_context(request_id)));
    let receiver = handle.subscribe_completion_receipt().unwrap();
    assert_eq!(
        handle.subscribe_completion_receipt().unwrap_err(),
        RequestCompletionSubscriptionError::AlreadySubscribed
    );
    let error = ErrorFacts::try_new(
        ProxyErrorCode::InvalidRequestError,
        400,
        None,
        None,
        "diagnostic pre-dispatch rejection",
    )
    .unwrap();
    assert_eq!(
        handle
            .finish_error_async(ExecutionStage::Parse, ResponseVisibility::NotVisible, error)
            .await,
        RequestEvidenceFinish::Submitted
    );
    let receipt = receiver
        .wait_until(tokio::time::Instant::now() + std::time::Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(receipt.request_id.as_str(), request_id);
    assert_eq!(receipt.request_status, RequestRecordStatus::Error);
    assert_eq!(receipt.terminal_stage, ExecutionStage::Parse);
    assert_eq!(receipt.persistence, RequestCompletionPersistence::Inserted);
    assert_eq!(
        receipt.cost.applicability,
        RequestCompletionCostApplicability::NotApplicable
    );
    assert_eq!(receipt.cost.amount_picos, None);

    let summary =
        cyder_database::terminal_v17::TerminalStoreV17::load_summary(&database, request_id.into())
            .await
            .unwrap();
    assert_eq!(summary.debit_count, 0);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn cancellation_wins_once_and_a_late_terminal_result_cannot_replace_its_receipt() {
    let database = TestDatabase::new_sqlite_default("v17-diagnostic-cancel-receipt.sqlite").await;
    seed_diagnostic_identities(&database).await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "13000000-0000-4000-8000-000000000004";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id)).unwrap();
    assert!(handle.bind_diagnostic_context(diagnostic_context(request_id)));
    let receiver = handle.subscribe_completion_receipt().unwrap();
    let cancelled = ErrorFacts::try_new(
        ProxyErrorCode::ClientCancelledError,
        499,
        None,
        None,
        "diagnostic cancelled",
    )
    .unwrap();
    assert_eq!(
        handle
            .finish_cancelled_async(
                ExecutionStage::Governance,
                ResponseVisibility::NotVisible,
                cancelled,
            )
            .await,
        RequestEvidenceFinish::Submitted
    );
    let late = ErrorFacts::try_new(
        ProxyErrorCode::ServerError,
        500,
        None,
        None,
        "late terminal result",
    )
    .unwrap();
    assert_eq!(
        handle
            .finish_error_async(
                ExecutionStage::DownstreamSend,
                ResponseVisibility::NotVisible,
                late,
            )
            .await,
        RequestEvidenceFinish::AlreadyTerminal
    );
    let receipt = receiver
        .wait_until(tokio::time::Instant::now() + std::time::Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(receipt.request_status, RequestRecordStatus::Cancelled);
    assert_eq!(receipt.terminal_stage, ExecutionStage::Governance);
    assert_eq!(receipt.persistence, RequestCompletionPersistence::Inserted);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn dropped_or_timed_out_receipt_receiver_does_not_cancel_terminal_persistence() {
    let database = TestDatabase::new_sqlite_default("v17-diagnostic-dropped-receipt.sqlite").await;
    seed_diagnostic_identities(&database).await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "13000000-0000-4000-8000-000000000005";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id)).unwrap();
    assert!(handle.bind_diagnostic_context(diagnostic_context(request_id)));
    let receiver = handle.subscribe_completion_receipt().unwrap();
    assert_eq!(
        receiver.wait_until(tokio::time::Instant::now()).await,
        Err(RequestCompletionWaitError::DeadlineExceeded)
    );
    let error = ErrorFacts::try_new(
        ProxyErrorCode::InvalidRequestError,
        400,
        None,
        None,
        "receiver already dropped",
    )
    .unwrap();
    assert_eq!(
        handle
            .finish_error_async(ExecutionStage::Parse, ResponseVisibility::NotVisible, error)
            .await,
        RequestEvidenceFinish::Submitted
    );
    let flush = writer.flush().await.unwrap();
    assert_eq!(flush.inserted, 1, "{flush:?}");
    let summary =
        cyder_database::terminal_v17::TerminalStoreV17::load_summary(&database, request_id.into())
            .await
            .unwrap();
    assert_eq!(summary.request_id, request_id);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn ordinary_requests_cannot_subscribe_to_diagnostic_completion_receipts() {
    let database = TestDatabase::new_sqlite_default("v17-ordinary-no-receipt.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let handle = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        start("13000000-0000-4000-8000-000000000006"),
    )
    .unwrap();
    assert_eq!(
        handle.subscribe_completion_receipt().unwrap_err(),
        RequestCompletionSubscriptionError::NotDiagnostic
    );
    drop(handle);
    assert!(writer.close_and_drain().await.completed);
}

#[tokio::test]
async fn writer_admission_rejection_completes_the_diagnostic_receipt_as_uncommitted() {
    let database = TestDatabase::new_sqlite_default("v17-diagnostic-rejected-receipt.sqlite").await;
    let writer = Arc::new(EvidenceWriter::with_config(
        database.runtime(),
        crate::config::EvidenceWriterConfig {
            max_buffered_bytes: 1,
            ..crate::config::EvidenceWriterConfig::default()
        },
    ));
    let request_id = "13000000-0000-4000-8000-000000000007";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id)).unwrap();
    assert!(handle.bind_diagnostic_context(diagnostic_context(request_id)));
    let receiver = handle.subscribe_completion_receipt().unwrap();
    let error = ErrorFacts::try_new(
        ProxyErrorCode::InvalidRequestError,
        400,
        None,
        None,
        "writer budget rejection",
    )
    .unwrap();
    assert_eq!(
        handle
            .finish_error_async(ExecutionStage::Parse, ResponseVisibility::NotVisible, error)
            .await,
        RequestEvidenceFinish::Submitted
    );
    let receipt = receiver
        .wait_until(tokio::time::Instant::now() + std::time::Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(
        receipt.persistence,
        RequestCompletionPersistence::Failed {
            reason: EvidenceGapReason::EnvelopeExceedsBufferBudget,
            error_category: None,
        }
    );
    assert_eq!(receipt.cost.amount_picos, None);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[test]
fn channel_cumulative_usage_snapshots_replace_increasing_values() {
    for profile in [
        WireUsageProfile::CliproxyapiChatConversation,
        WireUsageProfile::CliproxyapiResponsesConversation,
        WireUsageProfile::CliproxyapiMessagesConversation,
        WireUsageProfile::CliproxyapiGeminiConversation,
        WireUsageProfile::OpenrouterChatConversation,
        WireUsageProfile::OpenrouterResponsesConversation,
        WireUsageProfile::OpenrouterMessagesConversation,
        WireUsageProfile::OpencodeZenChatConversation,
        WireUsageProfile::OpencodeZenResponsesConversation,
        WireUsageProfile::OpencodeZenMessagesConversation,
        WireUsageProfile::OpencodeZenGeminiConversation,
    ] {
        let mut current = WireUsageObservation::dispatched(profile);
        current
            .observe_meter(
                WireMeter::TokenOutput,
                2,
                WireEvidenceSource::ProviderReported,
            )
            .unwrap();
        let mut observed = WireUsageObservation::dispatched(profile);
        observed
            .observe_meter(
                WireMeter::TokenOutput,
                5,
                WireEvidenceSource::ProviderReported,
            )
            .unwrap();

        merge_usage_observation(&mut current, &observed).unwrap();

        assert_eq!(
            current.meters().get(WireMeter::TokenOutput),
            WireValue::known(5, WireEvidenceSource::ProviderReported).unwrap(),
            "{profile:?}"
        );
        assert!(current.issues().is_empty(), "{profile:?}");
    }
}
