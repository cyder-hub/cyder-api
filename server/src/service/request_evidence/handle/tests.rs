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
        api_key: super::RequestApiKeyIdentity::Historical {
            version_id: 51,
            snapshot: ApiKeySnapshot {
                id: 50,
                credential_id: 52,
                name: "key".into(),
                key_mask: "cyder****last".into(),
            },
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
async fn current_finalizer_persists_v21_user_and_credential_identity_on_a_rejected_request() {
    use cyder_database::{
        api_key::ApiKeyIssuance,
        terminal_v21::TerminalStoreV21,
        user::{CreateUserInput, CreateUserKeyInput, UserKeyRepository, UserRepository},
    };
    use cyder_domain::{
        credit::{AccountCurrency, ManagerAmountMicros},
        user::UserIdentity,
    };
    let database =
        TestDatabase::new_sqlite_phase1_for_test("current-finalizer-v21.sqlite", 1_800_000_000_000)
            .await;
    let user = UserRepository::create_with_account(
        database.runtime().as_ref(),
        CreateUserInput {
            username: "v21_owner".into(),
            nickname: "V21 Owner".into(),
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
            name: "v21-owner-key".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: 2,
        },
        &ApiKeyIssuance::new(
            database.runtime().id_generator().generate_id(),
            "cyder-v21-owner",
            None,
        ),
    )
    .await
    .unwrap();
    let request_id = "13000000-0000-4000-8000-000000000020";
    let mut input = start(request_id);
    input.api_key = super::RequestApiKeyIdentity::Current {
        id: key.id,
        credential_id: key.credential_id,
        name: key.name.clone(),
        key_mask: key.key_mask.clone(),
    };
    input.user_identity = Some(UserIdentity::try_new(user.user.id(), "v21_owner").unwrap());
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
    assert_eq!(evaluation.user_id, user.user.id());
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
    let summary = TerminalStoreV21::load_summary(database.runtime().as_ref(), request_id.into())
        .await
        .unwrap();
    assert_eq!(summary.evidence_schema_version, 21);
    let owner =
        crate::persistence_fixture::sqlite_request_owner(database.database_url(), request_id);
    assert_eq!(owner, (user.user.id(), "v21_owner".to_owned()));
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

#[path = "../../../../../crates/database/tests/fixtures/phase1_cost_v7.rs"]
mod current_cost_fixture;

async fn current_dispatch_receipt(fail_usd: bool) {
    use cyder_database::{
        provider::{ProviderCredentialRepository, ProviderVersionedRepository},
        terminal_v21::TerminalStoreV21,
    };
    use cyder_domain::cost::preflight::FrozenDispatchPricingV6;
    let database = TestDatabase::new_sqlite_default(if fail_usd {
        "current-v21-writer-fault.sqlite"
    } else {
        "current-v21-writer-receipt.sqlite"
    })
    .await;
    let rating = current_cost_fixture::setup(&database, false).await;
    let component = rating.components()[0].identity.clone();
    // The historical Source fixture's empty V1 config is not a Current recipe.
    // Publish a real, valid Current version; retain the original historical row.
    let config = serde_json::to_string(&cyder_domain::channel::KnownApiRootConfig::default())
        .unwrap()
        .replace('\'', "''");
    database.execute_transactional_fixture_batch(format!("INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(29320,{provider},TRUE,'QUEUE',{created},'OPENAI',2,'{config}'); UPDATE provider SET current_version_id=29320,revision=revision+1,updated_at={created} WHERE id={provider};",provider=component.provider_id,created=current_cost_fixture::NOW+1)).await.unwrap();
    let provider = ProviderVersionedRepository::get(&database, component.provider_id)
        .await
        .unwrap();
    let credentials = ProviderCredentialRepository::list(&database, provider.root.id)
        .await
        .unwrap();
    let credential = credentials.iter().find(|c| c.is_enabled).unwrap();
    let row = |q: &str| current_cost_fixture::fixture::rows(&database, q);
    let user_id = row("SELECT CAST(user_id AS TEXT) AS value FROM api_key WHERE id=90")[0]
        .parse()
        .unwrap();
    let username = row(
        "SELECT u.username AS value FROM users u JOIN api_key k ON k.user_id=u.id WHERE k.id=90",
    )[0]
    .clone();
    let identity = FrozenChannelApiIdentity::try_new_current(FrozenChannelApiIdentityInput {
        provider_id: provider.root.id,
        provider_version_id: provider.current.id,
        model_id: component.model_id,
        model_version_id: component.model_version_id,
        api: ChannelApiIdentity {
            channel_type: provider.current.channel_type,
            api_id: ChannelApiId::ChatCompletions,
        },
        request_contract: ApiRequestContractId::ChatCompletions,
        rules_version: CHANNEL_RULES_VERSION,
    })
    .unwrap();
    let proof = DiagnosticApiSelectionProof::capture(
        DiagnosticEntryKind::ModelAdvanced,
        DiagnosticCaseId::ConversationTextNonStreaming,
        identity,
        RequestOperation::Conversation,
        false,
        credential.id,
        true,
        true,
        true,
        true,
        FrozenGenerationApiPolicy::capture(
            provider.root.id,
            provider.current.id,
            provider.current.channel_type,
            provider
                .current
                .channel_config
                .generation_api_policy()
                .clone(),
        )
        .unwrap(),
    )
    .unwrap();
    let context = DiagnosticRequestContext::try_new(DiagnosticRequestContextInput {
        schema_version: DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION,
        request_id: RequestRecordId::parse(rating.request_id()).unwrap(),
        entry_kind: DiagnosticEntryKind::ModelAdvanced,
        case_id: DiagnosticCaseId::ConversationTextNonStreaming,
        template_version: DIAGNOSTIC_TEMPLATE_VERSION,
        step_ordinal: 1,
        selection: proof.clone(),
    })
    .unwrap();
    let patch_variants =
        cyder_database::request_patch::RequestPatchVariantRepository::list_by_provider_ids(
            &database,
            &[provider.root.id],
        )
        .await
        .unwrap();
    let patch_catalog = patch_variants
        .into_iter()
        .map(crate::service::cache::types::catalog_request_patch_variant)
        .collect::<Vec<_>>();
    let evaluation = crate::service::request_patch::resolve_request_patch_plan(
        &patch_catalog,
        provider.root.id,
        provider.current.channel_type,
        ApiRequestContractId::ChatCompletions,
        Some(component.model_id),
        None,
    );
    assert!(
        evaluation.executable,
        "Current dispatch must carry an actual executable Patch evaluation"
    );
    let patch =
        cyder_domain::request_evidence::FrozenRequestPatchSnapshot::capture(identity, &evaluation)
            .unwrap();
    let selected =
        SelectedChannelApiSnapshot::try_new_diagnostic(identity, credential, Some(patch), proof)
            .unwrap();
    assert_eq!(
        selected.provider_credential().unwrap().key_mask(),
        credential.key_mask
    );
    assert!(
        selected
            .provider_credential()
            .unwrap()
            .historical_redaction()
            .is_none()
    );
    let mut input = start(rating.request_id());
    input.api_key = RequestApiKeyIdentity::Current {
        id: 90,
        credential_id: 92,
        name: "Current Key".into(),
        key_mask: row("SELECT key_mask AS value FROM api_key_credential WHERE id=92")[0].clone(),
    };
    input.user_identity =
        Some(cyder_domain::user::UserIdentity::try_new(user_id, username).unwrap());
    input.received_at = current_cost_fixture::AT - 1;
    input.received_instant = Instant::now()
        .checked_sub(std::time::Duration::from_millis(10))
        .unwrap();
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let handle = RequestEvidenceHandle::try_new(writer.clone(), input).unwrap();
    assert!(handle.bind_diagnostic_context(context));
    let receiver = handle.subscribe_completion_receipt().unwrap();
    assert!(handle.record_requested_model(
        component.public_name.as_str(),
        component.public_name.as_str(),
        None
    ));
    assert!(handle.record_target_identity(
        ProviderSnapshot {
            id: provider.root.id,
            version_id: provider.current.id,
            provider_key: provider.root.provider_key,
            name: provider.root.name
        },
        ModelSnapshot {
            id: component.model_id,
            version_id: component.model_version_id,
            name: component.public_name.as_str().to_owned(),
            real_model_name: component.upstream_model_name.as_str().to_owned()
        }
    ));
    assert!(handle.record_channel_api(selected));
    assert!(handle.record_upstream_request(
        Some("POST".into()),
        cyder_domain::request_evidence::normalize_url(
            "https://synthetic.invalid/v1/chat/completions"
        )
    ));
    assert!(handle.record_upstream_status(200));
    let wire = WireUsageProfile::for_channel_api(&identity.api()).unwrap();
    let pricing = FrozenDispatchPricingV6::try_new(rating.clone(), None, None, &[]).unwrap();
    assert!(
        handle
            .begin_dispatch_evidence(
                pricing,
                vec![cyder_database::terminal_v17::BillingProfileSnapshotV17 {
                    component_id: 1,
                    profile_id: 42,
                    profile_version_id: 22501
                }],
                wire,
                0,
                None
            )
            .unwrap()
    );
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
        upstream_request_sent_at: Some(current_cost_fixture::AT),
        upstream_request_sent_after_ms: Some(1),
        upstream_response_headers_after_ms: Some(2),
        upstream_first_body_chunk_after_ms: Some(3),
        first_response_body_after_ms: Some(4),
        first_token_after_ms: None,
        max_upstream_response_idle_ms: None
    }));
    if fail_usd {
        database.execute_batch("CREATE TRIGGER current_writer_fault BEFORE INSERT ON cost_usd_fact BEGIN SELECT RAISE(ABORT,'synthetic current writer failure'); END;").await.unwrap();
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
    assert_eq!(receipt.cost.amount_picos.unwrap().get(), 175);
    if fail_usd {
        assert!(matches!(
            receipt.persistence,
            RequestCompletionPersistence::Failed { .. }
        ));
        assert_eq!(
            row("SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record"),
            vec!["0"]
        );
        assert_eq!(
            row("SELECT CAST(COUNT(*) AS TEXT) AS value FROM cost_fact"),
            vec!["0"]
        );
    } else {
        assert_eq!(receipt.persistence, RequestCompletionPersistence::Inserted);
        let summary = TerminalStoreV21::load_summary(&database, rating.request_id().to_owned())
            .await
            .unwrap();
        assert_eq!(summary.evidence_schema_version, 21);
        assert_eq!(summary.cost_schema_version, Some(7));
        assert_eq!(summary.cost_lines, 3);
        assert_eq!(
            row("SELECT CAST(api_key_credential_id AS TEXT) AS value FROM request_record"),
            vec!["92"]
        );
    }
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}
#[tokio::test]
async fn current_dispatch_v21_completion_follows_real_cost7_commit() {
    current_dispatch_receipt(false).await;
}
#[tokio::test]
async fn current_dispatch_v21_failure_receipt_has_no_partially_committed_graph() {
    current_dispatch_receipt(true).await;
}
