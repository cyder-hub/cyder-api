use std::{sync::Arc, time::Instant};

use cyder_database::TestDatabase;
use cyder_domain::{
    channel::{
        ApiRequestContractId, ChannelApiId, ChannelApiIdentity, ChannelType,
        FrozenChannelApiIdentity, FrozenChannelApiIdentityInput, GenerationApiPolicy,
    },
    enums::{
        DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation, RequestRecordStatus,
        RequestStreamMode, ResponseVisibility,
    },
    model_diagnostics::{DiagnosticCaseId, DiagnosticEntryKind},
    request_evidence::{
        DiagnosticApiSelectionProof, ErrorFacts, FrozenGenerationApiPolicy, RequestRecordId,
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
        identity: crate::service::request_evidence::RequestEvidenceIdentity::Consumer {
            user: cyder_domain::user::UserIdentity::try_new(7, "native-terminal").unwrap(),
            api_key: cyder_domain::request_evidence::ApiKeySnapshot {
                id: 50,
                credential_id: 52,
                name: "native-terminal".into(),
                key_mask: "synthetic-key".into(),
            },
        },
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

#[tokio::test]
async fn finalizer_persists_authenticated_user_and_credential_on_a_rejected_request() {
    let database = TestDatabase::new_sqlite_default("native-finalizer-owner.sqlite").await;
    seed_diagnostic_identities(&database).await;
    let request_id = "13000000-0000-4000-8000-000000000020";
    let input = start(request_id);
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
    .unwrap();
    assert!(safe.is_none());
    let evaluation = handle.sensitive_evaluation().unwrap().snapshot().unwrap();
    assert_eq!(evaluation.user_id, 7);
    assert_eq!(
        evaluation.status,
        cyder_domain::sensitive_content::EvaluationStatus::NotEvaluated
    );
    assert!(
        handle
            .sensitive_evaluation()
            .unwrap()
            .update(|facts| facts.restorations = 1)
            .is_err()
    );
    let stored = cyder_database::test_support::terminal_read::load_terminal(&database, request_id)
        .await
        .unwrap();
    assert_eq!(stored.input().record.user_id.get(), 7);
    assert_eq!(stored.input().record.api_key_id.unwrap().get(), 50);
    assert_eq!(
        stored.input().record.api_key_credential_id.unwrap().get(),
        52
    );
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn finalizer_freezes_diagnostic_actor_without_consumer_key_or_sensitive_evaluation() {
    let database =
        TestDatabase::new_sqlite_default("native-finalizer-diagnostic-actor.sqlite").await;
    seed_diagnostic_identities(&database).await;
    database.execute_batch(
        "INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision)
            SELECT 8,'diagnostic-manager','Diagnostic manager',TRUE,0,2,2,'manager',password_verifier,
                   '00000000-0000-4000-8000-000000000008',1 FROM users WHERE id=7",
    ).await.unwrap();
    let request_id = "13000000-0000-4000-8000-000000000021";
    let mut input = start(request_id);
    input.identity = RequestEvidenceIdentity::DiagnosticActor(
        UserIdentity::try_new(8, "diagnostic-manager").unwrap(),
    );
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), input).unwrap();
    assert!(handle.sensitive_evaluation().is_none());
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
        RequestEvidenceFinish::Submitted,
    );
    assert_eq!(writer.flush().await.unwrap().inserted, 1);
    let stored = cyder_database::test_support::terminal_read::load_terminal(&database, request_id)
        .await
        .unwrap();
    let record = &stored.input().record;
    assert_eq!(record.user_id.get(), 8);
    assert_eq!(record.api_key_id, None);
    assert_eq!(record.api_key_credential_id, None);
    assert_eq!(
        record.request_source,
        cyder_domain::request_evidence::facts::RequestSource::AdminDiagnostic
    );
    assert!(stored.cost_debit_picos().is_none());
    assert!(writer.close_and_drain().await.completed);
    assert!(database.runtime().close_and_drain().await.completed);
}

fn diagnostic_selection() -> DiagnosticApiSelectionProof {
    let identity = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: 1,
        provider_version_id: 2,
        model_id: 10,
        model_version_id: 11,
        api: ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
            api_id: ChannelApiId::ChatCompletions,
        },
        request_contract: ApiRequestContractId::ChatCompletions,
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
            ChannelType::Deepseek,
            GenerationApiPolicy::initial(ChannelType::Deepseek),
        )
        .unwrap(),
    )
    .unwrap();
    selection
}

async fn seed_diagnostic_identities(database: &TestDatabase) {
    cyder_database::test_support::terminal::seed(
        database,
        cyder_domain::cost::accounting::AccountingMode::CostOnly,
        false,
    )
    .await;
}

#[tokio::test]
async fn terminal_latch_remains_the_only_finalization_owner() {
    let database = TestDatabase::new_sqlite_default("evidence-terminal-latch.sqlite").await;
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
    let database = TestDatabase::new_sqlite_default("evidence-invalid-id.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let result = RequestEvidenceHandle::try_new(writer, start("not-a-request-id"));
    assert!(result.is_err());
}

#[tokio::test]
async fn trusted_diagnostic_entry_sets_native_root_source_independently_of_the_consumer_key() {
    let database =
        TestDatabase::new_sqlite_default("evidence-handle-diagnostic-context.sqlite").await;
    seed_diagnostic_identities(&database).await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "13000000-0000-4000-8000-000000000002";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id)).unwrap();
    let context = diagnostic_selection();
    assert_eq!(context.identity().model_version_id(), 11);
    assert!(handle.mark_diagnostic_request(&RequestRecordId::parse(request_id).unwrap(), &context));
    assert!(!handle.mark_diagnostic_request(
        &RequestRecordId::parse(request_id).unwrap(),
        &diagnostic_selection()
    ));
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
    let stored = cyder_database::test_support::terminal_read::load_terminal(&database, request_id)
        .await
        .unwrap();
    use cyder_domain::request_evidence::facts::{RequestSource, TransformStatus};
    assert_eq!(
        stored.input().record.request_source,
        RequestSource::AdminDiagnostic
    );
    assert!(stored.input().record.model_version_id.is_none());
    assert_eq!(
        stored.input().data.request_transform_status,
        TransformStatus::NotExecuted
    );
    assert_eq!(
        stored.input().data.response_transform_status,
        TransformStatus::NotExecuted
    );
    assert_eq!(
        stored.input().data.diagnostic_json,
        Some(Default::default())
    );
    let ordinary_id = "13000000-0000-4000-8000-000000000022";
    let ordinary = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(ordinary_id)).unwrap();
    assert!(
        !ordinary.mark_diagnostic_request(
            &RequestRecordId::parse(request_id).unwrap(),
            &diagnostic_selection()
        ),
        "foreign entry proof must be rejected"
    );
    let error = ErrorFacts::try_new(
        ProxyErrorCode::InvalidRequestError,
        400,
        None,
        None,
        "ordinary pre-dispatch rejection",
    )
    .unwrap();
    assert_eq!(
        ordinary
            .finish_error_async(ExecutionStage::Parse, ResponseVisibility::NotVisible, error)
            .await,
        RequestEvidenceFinish::Submitted
    );
    let flush = writer.flush().await.unwrap();
    assert_eq!(flush.inserted, 2);
    let ordinary =
        cyder_database::test_support::terminal_read::load_terminal(&database, ordinary_id)
            .await
            .unwrap();
    assert_eq!(
        ordinary.input().record.api_key_id,
        stored.input().record.api_key_id
    );
    assert_eq!(
        ordinary.input().record.request_source,
        RequestSource::Standard
    );
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn diagnostic_completion_receipt_reports_the_committed_predispatch_terminal_without_flush() {
    let database = TestDatabase::new_sqlite_default("evidence-diagnostic-completion.sqlite").await;
    seed_diagnostic_identities(&database).await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "13000000-0000-4000-8000-000000000003";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id)).unwrap();
    assert!(handle.mark_diagnostic_request(
        &RequestRecordId::parse(request_id).unwrap(),
        &diagnostic_selection()
    ));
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
    assert!(receipt.cost.known_totals.is_empty());

    let stored = cyder_database::test_support::terminal_read::load_terminal(&database, request_id)
        .await
        .unwrap();
    assert_eq!(stored.input().data.primary_wallet_amount_picos.get(), 0);
    assert_eq!(
        stored.input().data.primary_wallet_settlement_status,
        cyder_domain::request_evidence::facts::WalletSettlementStatus::NotRequired
    );
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn cancellation_wins_once_and_a_late_terminal_result_cannot_replace_its_receipt() {
    let database =
        TestDatabase::new_sqlite_default("evidence-diagnostic-cancel-receipt.sqlite").await;
    seed_diagnostic_identities(&database).await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "13000000-0000-4000-8000-000000000004";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id)).unwrap();
    assert!(handle.mark_diagnostic_request(
        &RequestRecordId::parse(request_id).unwrap(),
        &diagnostic_selection()
    ));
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
    let database =
        TestDatabase::new_sqlite_default("evidence-diagnostic-dropped-receipt.sqlite").await;
    seed_diagnostic_identities(&database).await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "13000000-0000-4000-8000-000000000005";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id)).unwrap();
    assert!(handle.mark_diagnostic_request(
        &RequestRecordId::parse(request_id).unwrap(),
        &diagnostic_selection()
    ));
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
    let stored = cyder_database::test_support::terminal_read::load_terminal(&database, request_id)
        .await
        .unwrap();
    assert_eq!(stored.input().record.request_id.as_str(), request_id);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn ordinary_requests_cannot_subscribe_to_diagnostic_completion_receipts() {
    let database = TestDatabase::new_sqlite_default("evidence-ordinary-no-receipt.sqlite").await;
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
    let database =
        TestDatabase::new_sqlite_default("evidence-diagnostic-rejected-receipt.sqlite").await;
    let writer = Arc::new(EvidenceWriter::with_config(
        database.runtime(),
        crate::config::EvidenceWriterConfig {
            max_buffered_bytes: 1,
            ..crate::config::EvidenceWriterConfig::default()
        },
    ));
    let request_id = "13000000-0000-4000-8000-000000000007";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id)).unwrap();
    assert!(handle.mark_diagnostic_request(
        &RequestRecordId::parse(request_id).unwrap(),
        &diagnostic_selection()
    ));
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
    assert!(receipt.cost.known_totals.is_empty());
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
        WireUsageProfile::OpencodeGoChatConversation,
        WireUsageProfile::OpencodeGoResponsesConversation,
        WireUsageProfile::OpencodeGoMessagesConversation,
        WireUsageProfile::OpencodeGoGeminiConversation,
        WireUsageProfile::CommandCodeChatConversation,
        WireUsageProfile::CommandCodeResponsesConversation,
        WireUsageProfile::CommandCodeMessagesConversation,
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

        merge_usage_observation(&mut current, &observed).unwrap();
        assert_eq!(
            current.meters().get(WireMeter::TokenOutput).quantity(),
            Some(5)
        );
        assert!(current.issues().is_empty(), "{profile:?}");

        let mut regressed = WireUsageObservation::dispatched(profile);
        regressed
            .observe_meter(
                WireMeter::TokenOutput,
                4,
                WireEvidenceSource::ProviderReported,
            )
            .unwrap();
        merge_usage_observation(&mut current, &regressed).unwrap();
        merge_usage_observation(&mut current, &observed).unwrap();
        assert_eq!(
            current.meters().get(WireMeter::TokenOutput),
            WireValue::Unavailable
        );
        assert!(
            current.issues().iter().any(|issue| {
                issue.reason == WireIssueReason::SnapshotRegression
                    && issue
                        .affected_fields
                        .contains(WireField::Meter(WireMeter::TokenOutput))
            }),
            "{profile:?}"
        );
    }
}

async fn current_dispatch_receipt(fail_usd: bool) {
    use crate::service::{
        billing_context::accounting::FrozenDispatchPricing,
        rating_context::{
            FrozenValuationPrice, ResolvedRateCard,
            accounting::{ComponentPrice, ComponentPricing},
        },
    };
    use cyder_domain::{
        cost::{accounting::AccountingMode, rate_card::*, rating::FrozenAccountingProfile},
        fx::*,
        model::BillingScene,
        provider::ProviderCredentialMetadata,
        usage::observation::*,
    };
    let database = TestDatabase::new_sqlite_default(if fail_usd {
        "native-writer-fault.sqlite"
    } else {
        "native-writer-receipt.sqlite"
    })
    .await;
    let payload = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::None,
                base: PriceBand {
                    min_basis_quantity: 0,
                    items: [
                        (TOKEN_INPUT_STANDARD, 2_000_000),
                        (
                            UsageQuantityKey {
                                cache: UsageCache::Read,
                                ..TOKEN_INPUT_STANDARD
                            },
                            750_000,
                        ),
                        (TOKEN_OUTPUT_STANDARD, 1_000_000),
                    ]
                    .into_iter()
                    .map(|(key, amount_picos)| PriceItem {
                        selector: PriceSelector::Usage { key },
                        unit_price: UnitPrice::Flat { amount_picos },
                        charge_trigger: None,
                    })
                    .collect(),
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    cyder_database::test_support::terminal::seed_with_pricing(
        &database,
        AccountingMode::CostOnly,
        false,
        payload.clone(),
    )
    .await;
    let request_id = if fail_usd {
        "13000000-0000-4000-8000-000000000031"
    } else {
        "13000000-0000-4000-8000-000000000030"
    };
    let context = diagnostic_selection();
    let identity = context.identity();
    let credential = ProviderCredentialMetadata {
        id: 3,
        provider_id: 1,
        credential_form: cyder_domain::channel::ChannelCredentialForm::ApiKey,
        description: None,
        key_mask: "synthetic-provider".into(),
        revision: 1,
        is_enabled: true,
        created_at: 1,
        updated_at: 1,
    };
    let evaluation = crate::service::request_patch::resolve_request_patch_plan(
        &[],
        1,
        ChannelType::Deepseek,
        ApiRequestContractId::ChatCompletions,
        Some(10),
        None,
    );
    assert!(evaluation.executable);
    let patch =
        cyder_domain::request_evidence::FrozenRequestPatchSnapshot::capture(identity, &evaluation)
            .unwrap();
    let selected = SelectedChannelApiSnapshot::try_new_diagnostic(
        identity,
        &credential,
        Some(patch),
        context.clone(),
    )
    .unwrap();
    assert_eq!(
        selected.provider_credential().unwrap().key_mask(),
        credential.key_mask
    );
    let pricing = FrozenDispatchPricing::try_new(
        request_id.into(),
        1001,
        vec![ComponentPricing {
            identity: UsageComponentIdentity::new(
                1,
                UsageComponentRole::Primary,
                BillingScene::Conversation,
                1,
                10,
                11,
                "native-terminal",
                "upstream",
            )
            .unwrap(),
            profile: FrozenAccountingProfile {
                profile_id: 30,
                profile_version_id: 31,
                model_id: 10,
                scene: BillingScene::Conversation,
                accounting_mode: AccountingMode::CostOnly,
                rate_card_id: Some(100),
            },
            diagnostic: false,
            pricing: ComponentPrice::Ready(FrozenValuationPrice {
                rate_card: ResolvedRateCard::try_new(
                    100,
                    101,
                    1,
                    CurrencyCode::parse("USD").unwrap(),
                    payload,
                    None,
                    BillingScene::Conversation,
                    1001,
                )
                .unwrap(),
                adjustment: None,
                dispatch_price_issues: vec![],
            }),
        }],
        None,
        None,
        &[],
        FxRateFact::try_new(
            500,
            FxFactCandidate::manual(FxRatio::try_new(7, 1).unwrap(), None).unwrap(),
            1,
        )
        .unwrap(),
    )
    .unwrap();
    let mut begin = start(request_id);
    begin.received_at = 1000;
    begin.received_instant = Instant::now()
        .checked_sub(std::time::Duration::from_millis(10))
        .unwrap();
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let handle = RequestEvidenceHandle::try_new(writer.clone(), begin).unwrap();
    assert!(handle.mark_diagnostic_request(&RequestRecordId::parse(request_id).unwrap(), &context));
    let receiver = handle.subscribe_completion_receipt().unwrap();
    assert!(handle.record_requested_model("native-terminal", "native-terminal", None));
    assert!(handle.record_target_identity(
        ProviderSnapshot {
            id: 1,
            version_id: 2,
            provider_key: "native-terminal".into(),
            name: "Native terminal".into()
        },
        ModelSnapshot {
            id: 10,
            version_id: 11,
            name: "native-terminal".into(),
            real_model_name: "upstream".into()
        }
    ));
    assert!(handle.record_channel_api(selected));
    assert!(
        handle.record_upstream_request(
            Some("POST".into()),
            cyder_domain::request_evidence::facts::CapturedUrl::capture(
                "https://synthetic.invalid/v1/chat/completions"
            )
            .ok()
        )
    );
    assert!(handle.record_upstream_status(200));
    let wire = WireUsageProfile::for_channel_api(&identity.api()).unwrap();
    assert!(handle.begin_dispatch_evidence(pricing, wire, 0).unwrap());
    let initial = WireUsageObservation::dispatched(wire);
    for (meter, quantity) in [
        (WireMeter::TokenUncachedInput, 80),
        (WireMeter::TokenCacheRead, 20),
        (WireMeter::TokenCacheWrite, 0),
        (WireMeter::TokenOutput, 0),
    ] {
        if initial.meters().get(meter) != WireValue::NotApplicable {
            assert!(
                handle
                    .observe_usage_meter(meter, quantity, WireEvidenceSource::ProviderReported)
                    .unwrap()
            );
        }
    }
    assert!(handle.record_upstream_outcome(UpstreamOutcome::Succeeded));
    assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
    assert!(handle.record_timing(RequestEvidenceTimingFacts {
        upstream_request_sent_at: Some(1001),
        upstream_request_sent_after_ms: Some(1),
        upstream_response_headers_after_ms: Some(2),
        upstream_first_body_chunk_after_ms: Some(3),
        first_response_body_after_ms: Some(4),
        first_token_after_ms: None,
        max_upstream_response_idle_ms: None
    }));
    if fail_usd {
        database.execute_batch("CREATE TRIGGER current_writer_fault BEFORE INSERT ON request_record_data BEGIN SELECT RAISE(ABORT,'synthetic native writer failure'); END;").await.unwrap();
    }
    assert_eq!(
        handle
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted
    );
    let receipt = receiver
        .wait_until(tokio::time::Instant::now() + std::time::Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(receipt.cost.known_totals[0].amount_picos.get(), 175);
    if fail_usd {
        assert!(matches!(
            receipt.persistence,
            RequestCompletionPersistence::Failed { .. }
        ));
        for table in [
            "request_record",
            "request_record_data",
            "request_record_tool",
            "request_artifact",
            "request_sensitive_content_summary",
        ] {
            assert_eq!(native_table_count(&database, table), 0);
        }
    } else {
        assert_eq!(receipt.persistence, RequestCompletionPersistence::Inserted);
        let stored =
            cyder_database::test_support::terminal_read::load_terminal(&database, request_id)
                .await
                .unwrap();
        assert_eq!(stored.input().data.primary_amount_picos.get(), 175);
        assert_eq!(
            stored
                .input()
                .data
                .billing_json
                .usage
                .iter()
                .filter(|q| q.price.is_some())
                .count(),
            2
        );
        assert_eq!(
            stored.input().record.api_key_credential_id.unwrap().get(),
            52
        );
    }
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}
fn native_table_count(database: &TestDatabase, table: &str) -> i64 {
    use diesel::{QueryableByName, sql_types::BigInt};
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type=BigInt)]
        count: i64,
    }
    assert!(
        [
            "request_record",
            "request_record_data",
            "request_record_tool",
            "request_artifact",
            "request_sensitive_content_summary"
        ]
        .contains(&table)
    );
    cyder_database::test_support::SqliteFixtureConnection::connect(database.database_url())
        .unwrap()
        .get_result::<Count>(format!("SELECT COUNT(*) AS count FROM {table}"))
        .unwrap()
        .count
}
#[tokio::test]
async fn native_dispatch_completion_follows_the_committed_request() {
    current_dispatch_receipt(false).await;
}
#[tokio::test]
async fn native_dispatch_failure_receipt_has_no_partial_commit() {
    current_dispatch_receipt(true).await;
}

#[tokio::test]
async fn cumulative_transform_snapshots_are_saved_once_and_collection_failure_keeps_reliable_status()
 {
    use cyder_domain::request_evidence::{
        TransformAction, TransformOutcomeKind, TransformPhase, TransformReasonCode,
        TransformSemanticUnit,
        facts::{DiagnosticUnavailableReason, TransformStatus},
    };
    use cyder_transform::{
        TransformDiagnosticCollector, TransformDiagnosticFact, TransformRunFact, TransformSide,
    };
    let db = TestDatabase::new_sqlite_default("native-transform-snapshots.sqlite").await;
    seed_diagnostic_identities(&db).await;
    let request_id = "13000000-0000-4000-8000-000000000041";
    let writer = Arc::new(EvidenceWriter::new(db.runtime()));
    let handle = RequestEvidenceHandle::try_new(writer.clone(), start(request_id)).unwrap();
    let mut producer = TransformDiagnosticCollector::default();
    let fact = TransformDiagnosticFact {
        sequence: 0,
        phase: TransformPhase::RequestDecode,
        semantic_unit: TransformSemanticUnit::RequestEnvelope,
        outcome: TransformOutcomeKind::ControlledLossMajor,
        action: TransformAction::Drop,
        reason_code: TransformReasonCode::UnsupportedContent,
        safe_summary: None,
    };
    producer.record_run_fact(TransformSide::Request, TransformRunFact::SemanticLoss);
    producer.record(fact.clone());
    assert!(handle.record_transform_diagnostics(
        TransformSegment::Request,
        &producer.snapshot(),
        None
    ));
    producer.record(fact);
    let snapshot = producer.snapshot();
    assert!(handle.record_transform_diagnostics(TransformSegment::Request, &snapshot, None));
    writer.inject_transform_collection_failure_for_test(true);
    assert!(handle.record_transform_diagnostics(TransformSegment::Request, &snapshot, None));
    handle.record_transform_run_fact(TransformSide::Request, TransformRunFact::Interrupted);
    let error = ErrorFacts::try_new(
        ProxyErrorCode::InvalidRequestError,
        400,
        None,
        None,
        "synthetic pre-dispatch rejection",
    )
    .unwrap();
    assert_eq!(
        handle
            .finish_error_async(ExecutionStage::Parse, ResponseVisibility::NotVisible, error)
            .await,
        RequestEvidenceFinish::Submitted
    );
    assert!(!handle.record_transform_diagnostics(TransformSegment::Request, &snapshot, None));
    assert_eq!(writer.flush().await.unwrap().inserted, 1);
    let stored = cyder_database::test_support::terminal_read::load_terminal(&db, request_id)
        .await
        .unwrap();
    let data = &stored.input().data;
    assert_eq!(data.request_transform_status, TransformStatus::Lossy);
    assert_eq!(data.response_transform_status, TransformStatus::NotExecuted);
    let diagnostics = data.diagnostic_json.as_ref().unwrap();
    assert_eq!(diagnostics.request.events.len(), 1);
    assert_eq!(diagnostics.request.events[0].occurrence_count.get(), 2);
    assert_eq!(
        diagnostics.request.unavailable_reason,
        Some(DiagnosticUnavailableReason::CollectionFailed)
    );
    assert!(diagnostics.response.events.is_empty());
    assert!(writer.close_and_drain().await.completed);
    db.runtime().close_and_drain().await;
}
