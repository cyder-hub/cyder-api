use cyder_domain::request_evidence::*;

use std::time::Duration;

use super::*;
use tokio::sync::{Barrier, Notify};
use {
    crate::config::{DatabaseIoConfig, EvidenceWriterConfig},
    crate::service::metrics::process::{ProcessMetrics, PrometheusExporter},
    cyder_database::{
        TestDatabase as DatabaseFixture, error::PersistenceError,
        request_record::RequestRecordRepository, runtime::DatabaseWorkload,
    },
    cyder_domain::enums::{ModelKind, ProxyErrorCode, RequestRecordStatus, UpstreamProtocol},
    cyder_domain::request_patch::evaluate_request_patch_variants_for_channel,
    cyder_domain::{
        channel::{
            ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity,
            ChannelCredentialForm, ChannelType, FrozenChannelApiIdentity,
            FrozenChannelApiIdentityInput,
        },
        provider::ProviderCredentialSummary,
        request_evidence::{AclDecisionDetailV1, AclEffectV1, DiagnosticDetailV5, normalize_url},
        usage::{UsageBillability, UsageCompleteness},
    },
    cyder_transform::{TransformDiagnosticCollector, TransformDiagnosticFact, transform_failure},
};

struct TestDatabase;

impl TestDatabase {
    async fn new_sqlite_default(file_name: &str) -> DatabaseFixture {
        let database = DatabaseFixture::new_sqlite_default(file_name).await;
        database.seed_terminal_evidence_identity_fixture().await;
        database
    }

    async fn new_sqlite(
        file_name: &str,
        pool_size: u32,
        config: DatabaseIoConfig,
    ) -> DatabaseFixture {
        let database = DatabaseFixture::new_sqlite(file_name, pool_size, config).await;
        database.seed_terminal_evidence_identity_fixture().await;
        database
    }
}

#[test]
fn regressed_cumulative_snapshot_field_cannot_be_rehydrated() {
    let mut observation = UsageObservation::dispatched(UsageProducerProfile::GeminiGeneration);
    let field = UsageField::Meter(UsageMeter::TokenOutput);

    replace_snapshot_field(
        &mut observation,
        field,
        9,
        UsageEvidenceSource::DerivedExact,
    )
    .unwrap();
    replace_snapshot_field(
        &mut observation,
        field,
        8,
        UsageEvidenceSource::DerivedExact,
    )
    .unwrap();
    replace_snapshot_field(
        &mut observation,
        field,
        8,
        UsageEvidenceSource::DerivedExact,
    )
    .unwrap();

    assert_eq!(
        observation.meters().get(UsageMeter::TokenOutput),
        UsageValue::Unavailable,
    );
    assert!(observation.issues().iter().any(|issue| {
        issue.reason == UsageIssueReason::SnapshotRegression
            && issue.affected_fields.contains(field)
    }));
}

#[test]
fn r103_cumulative_usage_replaces_growth_and_permanently_degrades_regression() {
    for profile in [
        UsageProducerProfile::DeepseekChatGeneration,
        UsageProducerProfile::DeepseekResponsesGeneration,
        UsageProducerProfile::DeepseekMessagesGeneration,
        UsageProducerProfile::ClinepassChatGeneration,
    ] {
        let mut current = UsageObservation::dispatched(profile);
        for output in [0, 7] {
            let mut snapshot = UsageObservation::dispatched(profile);
            snapshot
                .observe_meter(
                    UsageMeter::TokenUncachedInput,
                    5,
                    UsageEvidenceSource::ProviderReported,
                )
                .unwrap();
            snapshot
                .observe_meter(
                    UsageMeter::TokenOutput,
                    output,
                    UsageEvidenceSource::ProviderReported,
                )
                .unwrap();
            merge_usage_observation(&mut current, &snapshot).unwrap();
            assert_eq!(
                current.meters().get(UsageMeter::TokenOutput).quantity(),
                Some(output),
                "{profile:?}: cumulative growth replaces rather than conflicts/sums"
            );
        }
        for output in [6, 9] {
            let mut snapshot = UsageObservation::dispatched(profile);
            snapshot
                .observe_meter(
                    UsageMeter::TokenOutput,
                    output,
                    UsageEvidenceSource::ProviderReported,
                )
                .unwrap();
            merge_usage_observation(&mut current, &snapshot).unwrap();
            assert_eq!(
                current.meters().get(UsageMeter::TokenOutput),
                UsageValue::Unavailable,
                "{profile:?}: regressed output never recovers false trust"
            );
            assert_eq!(
                current
                    .meters()
                    .get(UsageMeter::TokenUncachedInput)
                    .quantity(),
                Some(5),
                "{profile:?}: independent input survives output regression"
            );
            assert!(current.issues().iter().any(|issue| {
                issue.reason == UsageIssueReason::SnapshotRegression
                    && issue
                        .affected_fields
                        .contains(UsageField::Meter(UsageMeter::TokenOutput))
            }));
        }
    }
}

fn start(request_id: &str) -> RequestEvidenceStart {
    RequestEvidenceStart {
        request_id: request_id.to_string(),
        observation: crate::logging::RequestObservationContext::for_test(request_id),
        client_request_id: Some("client-1".to_string()),
        api_key: ApiKeySnapshot {
            id: 101,
            version_id: 102,
            credential_id: 103,
            name: "deleted-later-api-key".to_string(),
            key_prefix: "cyde".to_string(),
            key_last4: "last".to_string(),
        },
        client_ip: Some("127.0.0.1".to_string()),
        operation: RequestOperation::ModelsList,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: RequestStreamMode::NonStreaming,
        downstream_method: "GET".to_string(),
        downstream_request_url: normalize_url("/ai/openai/v1/models"),
        received_at: 1_700_000_000_000,
        received_instant: Instant::now(),
    }
}

fn metered_start(request_id: &str, operation: RequestOperation) -> RequestEvidenceStart {
    let mut start = start(request_id);
    start.operation = operation;
    start.stream_mode = RequestStreamMode::NonStreaming;
    start.downstream_method = "POST".to_string();
    let route = match operation {
        RequestOperation::Generation => "/ai/openai/v1/chat/completions",
        RequestOperation::Embedding => "/ai/openai/v1/embeddings",
        RequestOperation::Rerank => "/ai/openai/v1/rerank",
        RequestOperation::CountTokens => {
            start.downstream_protocol = DownstreamProtocol::Gemini;
            "/ai/gemini/v1beta/models/gateway-model:countTokens"
        }
        RequestOperation::ModelsList => "/ai/openai/v1/models",
    };
    start.downstream_request_url = normalize_url(route);
    start.received_instant = Instant::now() - Duration::from_millis(100);
    start
}

fn frozen_channel_api(
    identity_ordinal: i64,
    protocol: UpstreamProtocol,
    operation: RequestOperation,
) -> FrozenChannelApiIdentity {
    let (channel_type, api_id, request_contract) = match (protocol, operation) {
        (UpstreamProtocol::Openai, RequestOperation::Generation) => (
            ChannelType::Openai,
            ChannelApiId::ChatCompletions,
            ApiRequestContractId::ChatCompletions,
        ),
        (UpstreamProtocol::Responses, RequestOperation::Generation) => (
            ChannelType::Openai,
            ChannelApiId::Responses,
            ApiRequestContractId::Responses,
        ),
        (UpstreamProtocol::Anthropic, RequestOperation::Generation) => (
            ChannelType::Anthropic,
            ChannelApiId::Messages,
            ApiRequestContractId::AnthropicMessages,
        ),
        (UpstreamProtocol::Gemini, RequestOperation::Generation) => (
            ChannelType::Gemini,
            ChannelApiId::GenerateContent,
            ApiRequestContractId::GeminiGenerateContent,
        ),
        (UpstreamProtocol::Openai, RequestOperation::Embedding) => (
            ChannelType::Openai,
            ChannelApiId::Embeddings,
            ApiRequestContractId::OpenaiEmbeddings,
        ),
        (UpstreamProtocol::Openai, RequestOperation::Rerank) => (
            ChannelType::OpenaiCompatible,
            ChannelApiId::Rerank,
            ApiRequestContractId::CompatibleRerank,
        ),
        (UpstreamProtocol::Gemini, RequestOperation::CountTokens) => (
            ChannelType::Gemini,
            ChannelApiId::CountTokens,
            ApiRequestContractId::GeminiCountTokens,
        ),
        pair => panic!("unsupported test Channel API pair: {pair:?}"),
    };
    let identity_offset = (identity_ordinal - 1) * 10;
    FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: 201,
        provider_version_id: 202 + identity_offset,
        model_id: 301,
        model_version_id: 302 + identity_offset,
        api: ChannelApiIdentity {
            channel_type,
            api_id,
        },
        request_contract,
        rules_version: CHANNEL_RULES_VERSION,
    })
    .expect("test Channel API identity should be valid")
}

fn metered_target(
    id: i64,
    protocol: UpstreamProtocol,
    model_kind: ModelKind,
    operation: RequestOperation,
) -> TargetSnapshot {
    let identity = frozen_channel_api(id, protocol, operation);
    let credential = ProviderCredentialSummary {
        id: 501,
        provider_id: identity.provider_id(),
        credential_form: ChannelCredentialForm::ApiKey,
        description: None,
        key_prefix: "sk-test".to_string(),
        key_last4: "test".to_string(),
        is_enabled: true,
        created_at: 1,
        updated_at: 1,
    };
    let request_patch = identity.request_contract().accepts_patch().then(|| {
        FrozenRequestPatchSnapshot::capture(
            identity,
            &evaluate_request_patch_variants_for_channel(
                &[],
                identity.provider_id(),
                identity.api().channel_type,
                identity.request_contract(),
                Some(identity.model_id()),
                None,
            ),
        )
        .expect("empty four-layer Patch evaluation should freeze")
    });
    TargetSnapshot {
        provider: ProviderSnapshot {
            id: identity.provider_id(),
            version_id: identity.provider_version_id(),
            provider_key: "provider-key".to_string(),
            name: "deleted-later-provider".to_string(),
        },
        model: ModelSnapshot {
            id: identity.model_id(),
            version_id: identity.model_version_id(),
            name: "gateway-model".to_string(),
            real_model_name: "upstream-model".to_string(),
            model_kind,
        },
        channel_api: Some(
            SelectedChannelApiSnapshot::current_for_test(
                identity,
                match protocol {
                    UpstreamProtocol::Openai => cyder_domain::enums::DownstreamProtocol::Openai,
                    UpstreamProtocol::Responses => {
                        cyder_domain::enums::DownstreamProtocol::Responses
                    }
                    UpstreamProtocol::Anthropic => {
                        cyder_domain::enums::DownstreamProtocol::Anthropic
                    }
                    UpstreamProtocol::Gemini => cyder_domain::enums::DownstreamProtocol::Gemini,
                },
                Some(&credential),
                request_patch,
            )
            .expect("test Channel API selection should be valid"),
        ),
    }
}

fn freeze_test_dispatch_cost(
    handle: &RequestEvidenceHandle,
    profile: UsageProducerProfile,
    target_id: i64,
) {
    let (protocol, operation) = match profile {
        UsageProducerProfile::OpenAiGeneration
        | UsageProducerProfile::DeepseekChatGeneration
        | UsageProducerProfile::ClinepassChatGeneration => {
            (UpstreamProtocol::Openai, RequestOperation::Generation)
        }
        UsageProducerProfile::OpenAiEmbedding => {
            (UpstreamProtocol::Openai, RequestOperation::Embedding)
        }
        UsageProducerProfile::OpenAiRerank => (UpstreamProtocol::Openai, RequestOperation::Rerank),
        UsageProducerProfile::ResponsesGeneration
        | UsageProducerProfile::DeepseekResponsesGeneration => {
            (UpstreamProtocol::Responses, RequestOperation::Generation)
        }
        UsageProducerProfile::AnthropicGeneration
        | UsageProducerProfile::DeepseekMessagesGeneration => {
            (UpstreamProtocol::Anthropic, RequestOperation::Generation)
        }
        UsageProducerProfile::GeminiGeneration => {
            (UpstreamProtocol::Gemini, RequestOperation::Generation)
        }
        UsageProducerProfile::GeminiCountTokens => {
            (UpstreamProtocol::Gemini, RequestOperation::CountTokens)
        }
    };
    let context = if profile.billability() == UsageBillability::Billable {
        Some(
            RatingContextSnapshot::try_new(
                1_700_000_000_001,
                frozen_channel_api(target_id, protocol, operation),
                None,
                None,
                None,
                cyder_domain::cost::rating::RatingContextState::MissingBinding,
            )
            .expect("dispatch RatingContext fixture"),
        )
    } else {
        None
    };
    assert!(handle.freeze_rating_context(context));
}

fn error_facts() -> ErrorFacts {
    ErrorFacts::try_new(
        ProxyErrorCode::ServerError,
        500,
        None,
        None,
        "Internal server error.",
    )
    .expect("error facts should be valid")
}

fn prepared_metered_handle(
    writer: Arc<EvidenceWriter>,
    finalizer: Arc<EvidenceFinalizer>,
    request_id: &str,
    target_id: i64,
) -> RequestEvidenceHandle {
    let handle = RequestEvidenceHandle::try_new_supervised(
        writer,
        finalizer,
        metered_start(request_id, RequestOperation::Generation),
    )
    .expect("metered handle should construct");
    assert!(handle.record_requested_model("gateway-model", "gateway-model", None));
    assert!(handle.record_target(metered_target(
        target_id,
        UpstreamProtocol::Openai,
        ModelKind::Chat,
        RequestOperation::Generation,
    )));
    assert!(handle.record_upstream_request(
        Some("POST".to_string()),
        normalize_url("https://upstream.example/v1/chat/completions"),
    ));
    assert_eq!(
        handle.begin_usage_observation(UsageProducerProfile::OpenAiGeneration, 0),
        Ok(true),
    );
    freeze_test_dispatch_cost(&handle, UsageProducerProfile::OpenAiGeneration, target_id);
    assert!(handle.record_timing(RequestEvidenceTimingFacts {
        upstream_request_sent_at: Some(1_700_000_000_001),
        upstream_request_sent_after_ms: Some(1),
        upstream_response_headers_after_ms: Some(2),
        upstream_first_body_chunk_after_ms: Some(3),
        first_response_body_after_ms: Some(3),
        max_upstream_response_idle_ms: Some(1),
        ..RequestEvidenceTimingFacts::default()
    }));
    assert!(handle.record_upstream_status(200));
    assert!(handle.record_upstream_outcome(UpstreamOutcome::Succeeded));
    assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
    handle
}

fn process_metrics_body(metrics: &ProcessMetrics) -> String {
    PrometheusExporter::from_process_metrics(metrics)
        .expect("enabled process metrics should own an exporter")
        .encode()
        .expect("metrics should encode")
}

fn ready_artifact_handle(request_id: &str, kind: ArtifactKindV4) -> ArtifactCaptureHandle {
    ArtifactCaptureHandle::ready(artifact_manifest(request_id, kind))
}

fn artifact_manifest(request_id: &str, kind: ArtifactKindV4) -> ArtifactInitialManifestV4 {
    ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
        request_id: RequestRecordId::parse(request_id).unwrap(),
        artifact_kind: kind,
        failure_code: ArtifactFailureCodeV4::WriterUnavailable,
        content_type: ArtifactContentTypeV4::Json,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: Some(2),
        captured_at: 1_700_000_000_010,
    })
    .unwrap()
}

async fn wait_for_writer_snapshot(
    writer: &EvidenceWriter,
    predicate: impl Fn(&super::super::EvidenceWriterSnapshot) -> bool,
) {
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if predicate(&writer.snapshot()) {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("writer snapshot condition should become true");
}

#[tokio::test]
async fn rating_context_is_frozen_once_and_not_billable_freezes_no_snapshot() {
    let database = TestDatabase::new_sqlite_default("request-evidence-rating-context.sqlite").await;
    let handle = RequestEvidenceHandle::try_new(
        Arc::new(EvidenceWriter::new(database.runtime())),
        start("6f1cc9e5-12f7-45eb-a020-71a0b742fef6"),
    )
    .expect("handle should construct");
    let first = RatingContextSnapshot::try_new(
        1_700_000_000_010,
        frozen_channel_api(1, UpstreamProtocol::Openai, RequestOperation::Generation),
        None,
        None,
        None,
        cyder_domain::cost::rating::RatingContextState::MissingBinding,
    )
    .unwrap();
    let second = RatingContextSnapshot::try_new(
        1_700_000_000_011,
        frozen_channel_api(1, UpstreamProtocol::Openai, RequestOperation::Generation),
        None,
        None,
        None,
        cyder_domain::cost::rating::RatingContextState::MissingBinding,
    )
    .unwrap();
    assert!(handle.freeze_rating_context(Some(first.clone())));
    assert!(!handle.freeze_rating_context(Some(second)));
    assert_eq!(handle.rating_context_snapshot(), (true, Some(first)));
    let _ = handle.finish_success(ResponseVisibility::NotVisible);
    assert!(!handle.freeze_rating_context(None));

    let not_billable = RequestEvidenceHandle::try_new(
        Arc::new(EvidenceWriter::new(database.runtime())),
        start("5f1cc9e5-12f7-45eb-a020-71a0b742fef5"),
    )
    .expect("second handle should construct");
    assert!(not_billable.freeze_rating_context(None));
    assert!(!not_billable.freeze_rating_context(None));
    assert_eq!(not_billable.rating_context_snapshot(), (true, None));
}

#[tokio::test]
async fn rating_context_resolution_failure_is_queryable_and_not_an_evidence_gap() {
    let database =
        TestDatabase::new_sqlite_default("request-evidence-rating-domain-failed.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "4a1cc9e5-12f7-45eb-a020-71a0b742fef4";
    let handle = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        metered_start(request_id, RequestOperation::Generation),
    )
    .expect("rating-failed handle should construct");
    assert!(handle.record_requested_model("gateway-model", "gateway-model", None));
    assert!(handle.record_target(metered_target(
        1,
        UpstreamProtocol::Openai,
        ModelKind::Chat,
        RequestOperation::Generation,
    )));
    assert!(handle.record_upstream_request(
        Some("POST".to_string()),
        normalize_url("https://upstream.example/v1/chat/completions"),
    ));
    assert_eq!(
        handle.begin_usage_observation(UsageProducerProfile::OpenAiGeneration, 0),
        Ok(true),
    );
    assert!(
        handle.freeze_rating_context(Some(
            RatingContextSnapshot::try_new(
                1_700_000_000_001,
                frozen_channel_api(1, UpstreamProtocol::Openai, RequestOperation::Generation,),
                None,
                None,
                None,
                cyder_domain::cost::rating::RatingContextState::ResolutionFailed,
            )
            .expect("resolution-failed RatingContext should remain a valid frozen snapshot"),
        ))
    );
    assert!(handle.record_timing(RequestEvidenceTimingFacts {
        upstream_request_sent_at: Some(1_700_000_000_001),
        upstream_request_sent_after_ms: Some(1),
        upstream_response_headers_after_ms: Some(2),
        upstream_first_body_chunk_after_ms: Some(3),
        first_response_body_after_ms: Some(3),
        max_upstream_response_idle_ms: Some(1),
        ..RequestEvidenceTimingFacts::default()
    }));
    assert!(handle.record_upstream_status(200));
    assert!(handle.record_upstream_outcome(UpstreamOutcome::Succeeded));
    assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
    assert_eq!(
        handle
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted,
    );
    wait_for_writer_snapshot(&writer, |snapshot| {
        snapshot.inserted == 1 || snapshot.gap_total > 0
    })
    .await;
    writer
        .flush()
        .await
        .expect("queryable rating failure should flush");

    let row = RequestRecordRepository::get_by_request_id(&database, request_id)
        .await
        .expect("rating-failed RequestRecord should persist");
    let cost_fact =
        cyder_database::cost_fact::CostFactRepository::load(&database, row.internal_record_id())
            .await
            .expect("rating-failed CostFact should query")
            .expect("rating-failed CostFact should exist");
    assert_eq!(
        cost_fact.fact.status(),
        cyder_domain::cost::rating::RatingStatus::RatingFailed
    );
    assert_eq!(
        cost_fact.fact.issues()[0].code,
        cyder_domain::cost::rating::RatingIssueCode::ContextResolutionFailed
    );
    let runtime = writer.snapshot();
    assert_eq!(runtime.inserted, 1);
    assert_eq!(runtime.gap_total, 0);
    assert!(runtime.recent_gaps.is_empty());
    writer.close_and_drain().await;
}

#[tokio::test]
async fn rating_failure_with_known_subtotal_keeps_terminal_evidence_when_usd_is_unavailable() {
    use cyder_domain::cost::rate_card::{
        CurrencyCode, PriceBandV1, PriceItemV1, PriceProfileV1, PricingPayloadV1,
        ValidatedPricingPayloadV1,
    };
    use cyder_domain::cost::rating::{
        RateCardBindingSnapshot, RateCardVersionSnapshot, RatingContextState,
    };

    let database =
        TestDatabase::new_sqlite_default("request-evidence-rating-overflow-usd.sqlite").await;
    database
        .execute_batch(
            "INSERT INTO rate_card (
                 id, name_key, name, description, model_kind, currency_code,
                 archived_at, revision, created_at, updated_at
             ) VALUES (
                 72001, 'rating-overflow', 'Rating overflow', NULL, 'CHAT', 'CNY',
                 NULL, 0, 1, 1
             );
             INSERT INTO rate_card_version (
                 id, rate_card_id, version_no, effective_from, pricing_schema_version,
                 pricing_payload, payload_hash, cancelled_at, cancellation_reason, created_at
             ) VALUES (
                 72101, 72001, 1, 100, 1, '{}', zeroblob(32), NULL, NULL, 100
             );",
        )
        .await
        .expect("rating-overflow Rate Card identities should persist");
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "4b1cc9e5-12f7-45eb-a020-71a0b742fef4";
    let pricing_at = 1_700_000_000_001;
    let pricing = ValidatedPricingPayloadV1::try_new(
        ModelKind::Chat,
        PricingPayloadV1 {
            standard: Some(PriceProfileV1 {
                base: PriceBandV1 {
                    min_total_input_tokens: 0,
                    items: vec![PriceItemV1 {
                        meter: UsageMeter::TokenUncachedInput,
                        amount_picos: i64::MAX,
                        pricing_quantity: 1,
                        charge_trigger: None,
                    }],
                },
                tiers: Vec::new(),
            }),
            scheduled: None,
        },
    )
    .unwrap();
    let context = RatingContextSnapshot::try_new(
        pricing_at,
        frozen_channel_api(1, UpstreamProtocol::Openai, RequestOperation::Generation),
        Some(RateCardBindingSnapshot::try_new(301, 0, 72_001).unwrap()),
        Some(
            RateCardVersionSnapshot::try_new(
                72_001,
                72_101,
                1,
                ModelKind::Chat,
                CurrencyCode::parse("CNY").unwrap(),
                100,
                pricing,
            )
            .unwrap(),
        ),
        None,
        RatingContextState::Resolved,
    )
    .unwrap();
    let handle = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        metered_start(request_id, RequestOperation::Generation),
    )
    .expect("rating-overflow handle should construct");
    assert!(handle.record_requested_model("gateway-model", "gateway-model", None));
    assert!(handle.record_target(metered_target(
        1,
        UpstreamProtocol::Openai,
        ModelKind::Chat,
        RequestOperation::Generation,
    )));
    assert!(handle.record_upstream_request(
        Some("POST".to_string()),
        normalize_url("https://upstream.example/v1/chat/completions"),
    ));
    assert_eq!(
        handle.begin_usage_observation(UsageProducerProfile::OpenAiGeneration, 0),
        Ok(true),
    );
    assert_eq!(
        handle.observe_usage_meter(
            UsageMeter::TokenUncachedInput,
            i64::MAX,
            UsageEvidenceSource::ProviderReported,
        ),
        Ok(true),
    );
    assert!(handle.freeze_rating_context(Some(context)));
    assert!(handle.freeze_usd_dispatch_context(None, true));
    assert!(handle.record_timing(RequestEvidenceTimingFacts {
        upstream_request_sent_at: Some(pricing_at),
        upstream_request_sent_after_ms: Some(1),
        upstream_response_headers_after_ms: Some(2),
        upstream_first_body_chunk_after_ms: Some(3),
        first_response_body_after_ms: Some(3),
        max_upstream_response_idle_ms: Some(1),
        ..RequestEvidenceTimingFacts::default()
    }));
    assert!(handle.record_upstream_status(200));
    assert!(handle.record_upstream_outcome(UpstreamOutcome::Succeeded));
    assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));

    assert_eq!(
        handle
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted,
    );
    wait_for_writer_snapshot(&writer, |snapshot| {
        snapshot.inserted == 1 || snapshot.gap_total > 0
    })
    .await;
    let runtime = writer.snapshot();
    assert_eq!(runtime.gap_total, 0, "unexpected Evidence gap: {runtime:?}");
    writer
        .flush()
        .await
        .expect("terminal evidence should flush");

    let row = RequestRecordRepository::get_by_request_id(&database, request_id)
        .await
        .expect("rating-failed RequestRecord should persist");
    let cost_fact =
        cyder_database::cost_fact::CostFactRepository::load(&database, row.internal_record_id())
            .await
            .expect("rating-failed CostFact should query")
            .expect("rating-failed CostFact should exist");
    assert_eq!(
        cost_fact.fact.status(),
        cyder_domain::cost::rating::RatingStatus::RatingFailed
    );
    assert_eq!(cost_fact.fact.known_subtotal().unwrap().amount_picos, 0);
    assert!(
        cyder_database::cost_usd::CostUsdFactRepository::load(
            database.runtime().as_ref(),
            row.internal_record_id(),
        )
        .await
        .expect("USD fact lookup should succeed")
        .is_none(),
        "an unavailable partial valuation must not become a successful USD fact",
    );
    assert_eq!(runtime.inserted, 1);
    assert_eq!(runtime.gap_total, 0);
    writer.close_and_drain().await;
}

#[tokio::test]
async fn authenticated_handle_freezes_and_submits_one_terminal_record() {
    let database = TestDatabase::new_sqlite_default("request-evidence-handle.sqlite").await;
    let request_id = "9f1cc9e5-12f7-45eb-a020-71a0b742fef9";
    let observer = crate::logging::TestEventObserver::default();
    let mut evidence_start = start(request_id);
    evidence_start.observation = Arc::new(
        crate::logging::RequestObservationContext::with_test_observer(
            crate::proxy::RequestId::from_test_value(request_id),
            observer.clone(),
        ),
    );
    let handle = RequestEvidenceHandle::try_new(
        Arc::new(EvidenceWriter::new(database.runtime())),
        evidence_start,
    )
    .expect("handle should construct");
    assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));

    assert_eq!(
        handle
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted
    );
    assert_eq!(
        handle.finish_error(
            ExecutionStage::DownstreamSend,
            ResponseVisibility::HeadersCommitted,
            error_facts(),
        ),
        RequestEvidenceFinish::AlreadyTerminal
    );
    let _ = handle.inner.writer.flush().await;
    let row = RequestRecordRepository::get_by_request_id(
        &database,
        "9f1cc9e5-12f7-45eb-a020-71a0b742fef9",
    )
    .await
    .expect("terminal RequestRecord should persist");
    assert_eq!(row.status, RequestRecordStatus::Success);
    assert_eq!(row.upstream_outcome, UpstreamOutcome::NotDispatched);
    let completions = observer.events_for("proxy.request_completed");
    assert_eq!(completions.len(), 1);
    assert_eq!(completions[0].field("request_id"), Some(request_id));
    assert_eq!(completions[0].field("request_status"), Some("SUCCESS"));
    assert_eq!(completions[0].field("operation"), Some("MODELS_LIST"));
    assert_eq!(completions[0].field("error_code"), None);
    assert_eq!(
        RequestRecordRepository::evidence_schema_version_for_test(
            &database,
            "9f1cc9e5-12f7-45eb-a020-71a0b742fef9",
        )
        .await
        .expect("production finalizer receipt should load"),
        16
    );
    assert!(
        cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &database.runtime(),
            row.internal_record_id(),
        )
        .await
        .expect("ModelsList UsageFact lookup should succeed")
        .is_none(),
    );
    handle.inner.writer.close_and_drain().await;
}

#[tokio::test]
async fn error_and_cancelled_evidence_emit_the_same_typed_completion_event_once() {
    let database =
        TestDatabase::new_sqlite_default("request-evidence-completion-status.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));

    let error_request_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef8";
    let error_observer = crate::logging::TestEventObserver::default();
    let mut error_start = start(error_request_id);
    error_start.observation = Arc::new(
        crate::logging::RequestObservationContext::with_test_observer(
            crate::proxy::RequestId::from_test_value(error_request_id),
            error_observer.clone(),
        ),
    );
    let error_handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), error_start).unwrap();
    assert_eq!(
        error_handle.finish_error(
            ExecutionStage::Governance,
            ResponseVisibility::NotVisible,
            error_facts(),
        ),
        RequestEvidenceFinish::Submitted
    );
    assert_eq!(
        error_handle.finish_error(
            ExecutionStage::Governance,
            ResponseVisibility::NotVisible,
            error_facts(),
        ),
        RequestEvidenceFinish::AlreadyTerminal
    );

    let cancelled_request_id = "7f1cc9e5-12f7-45eb-a020-71a0b742fef7";
    let cancelled_observer = crate::logging::TestEventObserver::default();
    let mut cancelled_start = start(cancelled_request_id);
    cancelled_start.observation = Arc::new(
        crate::logging::RequestObservationContext::with_test_observer(
            crate::proxy::RequestId::from_test_value(cancelled_request_id),
            cancelled_observer.clone(),
        ),
    );
    let cancelled_handle =
        RequestEvidenceHandle::try_new(Arc::clone(&writer), cancelled_start).unwrap();
    let cancelled_error = ErrorFacts::try_new(
        ProxyErrorCode::ClientCancelledError,
        499,
        None,
        None,
        "Client cancelled the request.",
    )
    .unwrap();
    assert_eq!(
        cancelled_handle.finish_cancelled(
            ExecutionStage::DownstreamSend,
            ResponseVisibility::HeadersCommitted,
            cancelled_error,
        ),
        RequestEvidenceFinish::Submitted
    );

    let error_completions = error_observer.events_for("proxy.request_completed");
    assert_eq!(error_completions.len(), 1);
    assert_eq!(error_completions[0].field("request_status"), Some("ERROR"));
    assert_eq!(
        error_completions[0].field("error_code"),
        Some("server_error")
    );
    assert_eq!(
        error_completions[0].level,
        crate::logging::StructuredEventLevel::Error
    );

    let cancelled_completions = cancelled_observer.events_for("proxy.request_completed");
    assert_eq!(cancelled_completions.len(), 1);
    assert_eq!(
        cancelled_completions[0].field("request_status"),
        Some("CANCELLED")
    );
    assert_eq!(
        cancelled_completions[0].field("error_code"),
        Some("client_cancelled_error")
    );
    assert_eq!(
        cancelled_completions[0].level,
        crate::logging::StructuredEventLevel::Info
    );

    writer.close_and_drain().await;
}

#[tokio::test]
async fn logical_snapshot_recording_is_validated_idempotent_and_never_overwritten() {
    let database =
        TestDatabase::new_sqlite_default("request-evidence-logical-snapshot.sqlite").await;
    let handle = RequestEvidenceHandle::try_new(
        Arc::new(EvidenceWriter::new(database.runtime())),
        start("4e1cc9e5-12f7-45eb-a020-71a0b742fef4"),
    )
    .expect("handle should construct");
    let snapshot = LogicalModelSnapshot::try_new(41, 410, "public-model".to_string(), 7).unwrap();
    assert!(handle.record_logical_model(snapshot.clone()));
    assert!(handle.record_logical_model(snapshot.clone()));
    assert!(!handle.record_logical_model(
        LogicalModelSnapshot::try_new(41, 411, "renamed-model".to_string(), 8).unwrap()
    ));
    assert!(!handle.record_logical_model(LogicalModelSnapshot {
        id: 0,
        version_id: 0,
        name: "bad/name".to_string(),
        revision: -1,
    }));
    assert_eq!(handle.lock_draft().logical_model, Some(snapshot));
    handle.inner.writer.close_and_drain().await;
}

#[tokio::test]
async fn logical_pre_dispatch_failure_persists_v16_snapshot_without_physical_target() {
    let request_id = "5e1cc9e5-12f7-45eb-a020-71a0b742fef5";
    let database =
        TestDatabase::new_sqlite_default("request-evidence-logical-pre-send.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let handle = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        metered_start(request_id, RequestOperation::Generation),
    )
    .expect("handle should construct");
    assert!(handle.record_requested_model("public-model", "public-model", None));
    assert!(handle.record_logical_model(
        LogicalModelSnapshot::try_new(601, 602, "public-model".to_string(), 7).unwrap()
    ));
    let error = ErrorFacts::try_new(
        ProxyErrorCode::UnsupportedCapabilityError,
        400,
        None,
        None,
        "Unsupported capability.",
    )
    .unwrap();
    assert_eq!(
        handle
            .finish_error_async(
                ExecutionStage::Capability,
                ResponseVisibility::NotVisible,
                error,
            )
            .await,
        RequestEvidenceFinish::Submitted
    );
    writer.flush().await;

    let row = RequestRecordRepository::get_by_request_id(&database, request_id)
        .await
        .expect("logical pre-send failure should persist");
    assert_eq!(row.logical_model_id, Some(601));
    assert_eq!(
        row.logical_model_public_name.as_deref(),
        Some("public-model")
    );
    assert_eq!(row.logical_model_version_no, Some(7));
    assert_eq!(row.model_id, None);
    assert_eq!(row.upstream_outcome, UpstreamOutcome::NotDispatched);
    assert_eq!(
        RequestRecordRepository::evidence_schema_version_for_test(&database, request_id)
            .await
            .unwrap(),
        16
    );
    writer.close_and_drain().await;
}

#[tokio::test]
async fn dispatch_boundary_creates_one_profiled_fact_and_preserves_explicit_outcome() {
    let cases = [
        (
            "1f1cc9e5-12f7-45eb-a020-71a0b742fef1",
            RequestOperation::Generation,
            UpstreamProtocol::Openai,
            ModelKind::Chat,
            UsageProducerProfile::OpenAiGeneration,
            2,
        ),
        (
            "2f1cc9e5-12f7-45eb-a020-71a0b742fef2",
            RequestOperation::Embedding,
            UpstreamProtocol::Openai,
            ModelKind::Embedding,
            UsageProducerProfile::OpenAiEmbedding,
            0,
        ),
        (
            "3f1cc9e5-12f7-45eb-a020-71a0b742fef3",
            RequestOperation::Rerank,
            UpstreamProtocol::Openai,
            ModelKind::Rerank,
            UsageProducerProfile::OpenAiRerank,
            0,
        ),
        (
            "4f1cc9e5-12f7-45eb-a020-71a0b742fef4",
            RequestOperation::CountTokens,
            UpstreamProtocol::Gemini,
            ModelKind::Chat,
            UsageProducerProfile::GeminiCountTokens,
            2,
        ),
    ];

    for (index, (request_id, operation, protocol, model_kind, profile, image_count)) in
        cases.into_iter().enumerate()
    {
        let database = TestDatabase::new_sqlite_default(&format!(
            "request-evidence-usage-dispatch-{index}.sqlite"
        ))
        .await;
        match (protocol, operation) {
            (UpstreamProtocol::Openai, RequestOperation::Rerank) => {
                database
                    .replace_provider_version_channel_for_test(
                        202,
                        "OPENAI_COMPATIBLE",
                        r#"{"base_url":"https://example.com/v1","use_proxy":false}"#,
                    )
                    .await;
            }
            (UpstreamProtocol::Gemini, RequestOperation::CountTokens) => {
                database
                    .replace_provider_version_channel_for_test(
                        202,
                        "GEMINI",
                        r#"{"base_url_override":null,"use_proxy":false}"#,
                    )
                    .await;
            }
            _ => {}
        }
        let persisted_model_kind = match model_kind {
            ModelKind::Chat => None,
            ModelKind::Embedding => Some("EMBEDDING"),
            ModelKind::Rerank => Some("RERANK"),
        };
        if let Some(persisted_model_kind) = persisted_model_kind {
            database
                .replace_model_kind_for_test(301, persisted_model_kind)
                .await;
        }
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let handle = RequestEvidenceHandle::try_new(
            Arc::clone(&writer),
            metered_start(request_id, operation),
        )
        .expect("metered handle should construct");
        assert!(handle.record_requested_model("gateway-model", "gateway-model", None));
        assert!(handle.record_target(metered_target(1, protocol, model_kind, operation)));
        assert!(handle.record_upstream_request(
            Some("POST".to_string()),
            normalize_url("https://upstream.example/v1/operation"),
        ));
        assert_eq!(
            handle.begin_usage_observation(UsageProducerProfile::AnthropicGeneration, 0),
            Ok(false),
            "a mismatched materialized profile must not start a Fact",
        );
        assert_eq!(
            handle.begin_usage_observation(profile, image_count),
            Ok(true),
        );
        freeze_test_dispatch_cost(&handle, profile, 1);
        assert_eq!(
            handle.begin_usage_observation(profile, image_count),
            Ok(false),
            "a second dispatch draft must be rejected",
        );
        assert!(handle.record_timing(RequestEvidenceTimingFacts {
            upstream_request_sent_at: Some(1_700_000_000_001),
            upstream_request_sent_after_ms: Some(1),
            upstream_response_headers_after_ms: Some(2),
            upstream_first_body_chunk_after_ms: Some(3),
            first_response_body_after_ms: Some(3),
            max_upstream_response_idle_ms: Some(1),
            ..RequestEvidenceTimingFacts::default()
        }));
        assert!(handle.record_upstream_status(200));
        assert!(handle.record_upstream_outcome(UpstreamOutcome::Succeeded));
        assert!(
            !handle.record_upstream_outcome(UpstreamOutcome::Failed),
            "a determined upstream outcome must not be overwritten",
        );
        assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
        assert_eq!(
            handle
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::Submitted,
        );
        writer.flush().await.expect("metered Evidence should flush");
        let row = RequestRecordRepository::get_by_request_id(&database, request_id)
            .await
            .unwrap_or_else(|error| {
                panic!(
                    "metered RequestRecord should persist: {error:?}; writer: {:?}",
                    writer.snapshot()
                )
            });
        assert_eq!(row.upstream_outcome, UpstreamOutcome::Succeeded);
        let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &database.runtime(),
            row.internal_record_id(),
        )
        .await
        .expect("metered UsageFact should load")
        .expect("real dispatch must own exactly one UsageFact");
        assert_eq!(
            fact.meters().get(UsageMeter::RequestCount),
            UsageValue::known(1, UsageEvidenceSource::DerivedExact).unwrap(),
        );
        assert_eq!(
            fact.meters().get(UsageMeter::ImageInputCount),
            UsageValue::known(image_count, UsageEvidenceSource::DerivedExact).unwrap(),
        );
        if operation == RequestOperation::CountTokens {
            assert_eq!(fact.billability(), UsageBillability::NotBillable);
            assert_eq!(fact.completeness(), UsageCompleteness::Complete);
            assert_eq!(fact.finality(), UsageFinality::Final);
            assert_eq!(
                fact.meters().get(UsageMeter::TokenUncachedInput),
                UsageValue::NotApplicable,
            );
        } else {
            assert_eq!(fact.billability(), UsageBillability::Billable);
            assert_eq!(fact.completeness(), UsageCompleteness::Partial);
            assert_eq!(fact.finality(), UsageFinality::Final);
        }
        writer.close_and_drain().await;
    }
}

#[tokio::test]
async fn selected_target_rejected_before_dispatch_has_no_usage_fact() {
    let database =
        TestDatabase::new_sqlite_default("request-evidence-before-dispatch.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";
    let handle = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        metered_start(request_id, RequestOperation::Generation),
    )
    .expect("pre-dispatch handle should construct");
    assert!(handle.record_requested_model("gateway-model", "gateway-model", None));
    assert!(handle.record_target(metered_target(
        1,
        UpstreamProtocol::Openai,
        ModelKind::Chat,
        RequestOperation::Generation,
    )));
    assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(500)));
    assert_eq!(
        handle
            .finish_error_async(
                ExecutionStage::Materialize,
                ResponseVisibility::HeadersCommitted,
                error_facts(),
            )
            .await,
        RequestEvidenceFinish::Submitted,
    );
    writer
        .flush()
        .await
        .expect("pre-dispatch Evidence should flush");
    let row = RequestRecordRepository::get_by_request_id(&database, request_id)
        .await
        .expect("pre-dispatch RequestRecord should persist");
    assert_eq!(row.upstream_outcome, UpstreamOutcome::NotDispatched);
    assert!(
        cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &database.runtime(),
            row.internal_record_id(),
        )
        .await
        .expect("pre-dispatch UsageFact lookup should succeed")
        .is_none(),
    );
    writer.close_and_drain().await;
}

#[tokio::test]
async fn dispatched_application_failure_preserves_failed_outcome_and_partial_fact() {
    let database =
        TestDatabase::new_sqlite_default("request-evidence-upstream-failed.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "6f1cc9e5-12f7-45eb-a020-71a0b742fef6";
    let handle = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        metered_start(request_id, RequestOperation::Generation),
    )
    .expect("failed-dispatch handle should construct");
    assert!(handle.record_requested_model("gateway-model", "gateway-model", None));
    assert!(handle.record_target(metered_target(
        1,
        UpstreamProtocol::Openai,
        ModelKind::Chat,
        RequestOperation::Generation,
    )));
    assert!(handle.record_upstream_request(
        Some("POST".to_string()),
        normalize_url("https://upstream.example/v1/chat/completions"),
    ));
    assert_eq!(
        handle.begin_usage_observation(UsageProducerProfile::OpenAiGeneration, 0),
        Ok(true),
    );
    freeze_test_dispatch_cost(&handle, UsageProducerProfile::OpenAiGeneration, 1);
    assert!(handle.record_timing(RequestEvidenceTimingFacts {
        upstream_request_sent_at: Some(1_700_000_000_001),
        upstream_request_sent_after_ms: Some(1),
        upstream_response_headers_after_ms: Some(2),
        upstream_first_body_chunk_after_ms: Some(3),
        first_response_body_after_ms: Some(3),
        max_upstream_response_idle_ms: Some(1),
        ..RequestEvidenceTimingFacts::default()
    }));
    assert!(handle.record_upstream_status(400));
    assert!(handle.record_upstream_outcome(UpstreamOutcome::Failed));
    assert!(!handle.record_upstream_outcome(UpstreamOutcome::Succeeded));
    assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(502)));
    assert_eq!(
        handle
            .finish_error_async(
                ExecutionStage::UpstreamResponse,
                ResponseVisibility::HeadersCommitted,
                error_facts(),
            )
            .await,
        RequestEvidenceFinish::Submitted,
    );
    writer.flush().await.expect("failed dispatch should flush");
    let row = RequestRecordRepository::get_by_request_id(&database, request_id)
        .await
        .expect("failed dispatch RequestRecord should persist");
    assert_eq!(row.upstream_outcome, UpstreamOutcome::Failed);
    let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
        &database.runtime(),
        row.internal_record_id(),
    )
    .await
    .expect("failed dispatch UsageFact should load")
    .expect("a failed real dispatch must retain a UsageFact");
    assert_eq!(fact.finality(), UsageFinality::Final);
    writer.close_and_drain().await;
}

#[tokio::test]
async fn actual_response_facts_are_valid_idempotent_and_independent_from_request_intent() {
    let database =
        TestDatabase::new_sqlite_default("request-evidence-actual-response.sqlite").await;
    let handle = RequestEvidenceHandle::try_new(
        Arc::new(EvidenceWriter::new(database.runtime())),
        start("7f1cc9e5-12f7-45eb-a020-71a0b742fef7"),
    )
    .expect("handle should construct");

    assert!(!handle.record_actual_response(ActualResponseMode::NotFormed, Some(204)));
    assert!(!handle.record_actual_response(ActualResponseMode::NonStreaming, None));
    assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(204)));
    assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(204)));
    assert!(!handle.record_actual_response(ActualResponseMode::Streaming, Some(204)));
    assert_eq!(
        handle
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted
    );
    handle.inner.writer.flush().await.unwrap();
    let row = RequestRecordRepository::get_by_request_id(
        &database,
        "7f1cc9e5-12f7-45eb-a020-71a0b742fef7",
    )
    .await
    .expect("actual response facts should persist");
    assert_eq!(row.stream_mode, RequestStreamMode::NonStreaming);
    assert_eq!(row.actual_response_mode, ActualResponseMode::NonStreaming);
    assert_eq!(row.downstream_http_status, Some(204));
    handle.inner.writer.close_and_drain().await;
}

#[tokio::test]
async fn request_artifact_slots_accept_each_kind_once_without_cloning_handles() {
    let database = TestDatabase::new_sqlite_default("request-artifact-slots.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef8";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id))
        .expect("handle should construct");

    assert!(handle.record_artifact_capture(
        ArtifactKindV4::DownstreamRequest,
        ready_artifact_handle(request_id, ArtifactKindV4::DownstreamRequest),
    ));
    assert!(!handle.record_artifact_capture(
        ArtifactKindV4::DownstreamRequest,
        ready_artifact_handle(request_id, ArtifactKindV4::DownstreamRequest),
    ));
    assert!(handle.record_artifact_capture(
        ArtifactKindV4::UpstreamRequest,
        ready_artifact_handle(request_id, ArtifactKindV4::UpstreamRequest),
    ));
    assert!(handle.record_artifact_capture(
        ArtifactKindV4::UpstreamResponse,
        ready_artifact_handle(request_id, ArtifactKindV4::UpstreamResponse),
    ));
    assert!(handle.record_artifact_capture(
        ArtifactKindV4::DownstreamResponse,
        ready_artifact_handle(request_id, ArtifactKindV4::DownstreamResponse),
    ));

    for kind in [
        ArtifactKindV4::DownstreamRequest,
        ArtifactKindV4::UpstreamRequest,
        ArtifactKindV4::UpstreamResponse,
        ArtifactKindV4::DownstreamResponse,
    ] {
        let manifest = handle
            .take_artifact_capture_for_test(kind)
            .expect("typed slot should contain its handle")
            .resolve()
            .await
            .unwrap();
        assert_eq!(manifest.artifact_kind(), kind);
    }
    assert!(
        handle
            .take_artifact_capture_for_test(ArtifactKindV4::DownstreamRequest)
            .is_none()
    );
    writer.close_and_drain().await;
}

#[tokio::test]
async fn streaming_response_commit_atomically_records_facts_and_both_handles_once() {
    let database =
        TestDatabase::new_sqlite_default("streaming-response-atomic-commit.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id))
        .expect("handle should construct");

    assert_eq!(
        handle.commit_streaming_response(
            200,
            ready_artifact_handle(request_id, ArtifactKindV4::UpstreamResponse),
            ready_artifact_handle(request_id, ArtifactKindV4::DownstreamResponse),
        ),
        RequestEvidenceStreamingResponseCommit::Committed
    );
    assert!(handle.has_artifact_capture_for_test(ArtifactKindV4::UpstreamResponse));
    assert!(handle.has_artifact_capture_for_test(ArtifactKindV4::DownstreamResponse));
    assert!(handle.record_actual_response(ActualResponseMode::Streaming, Some(200)));

    assert_eq!(
        handle.commit_streaming_response(
            200,
            ready_artifact_handle(request_id, ArtifactKindV4::UpstreamResponse),
            ready_artifact_handle(request_id, ArtifactKindV4::DownstreamResponse),
        ),
        RequestEvidenceStreamingResponseCommit::Rejected
    );
    for kind in [
        ArtifactKindV4::UpstreamResponse,
        ArtifactKindV4::DownstreamResponse,
    ] {
        let manifest = handle
            .take_artifact_capture_for_test(kind)
            .expect("original atomically committed handle must remain")
            .resolve()
            .await
            .unwrap();
        assert_eq!(manifest.artifact_kind(), kind);
    }

    writer.close_and_drain().await;
}

#[tokio::test]
async fn streaming_response_commit_rejection_never_partially_mutates_facts_or_slots() {
    let database =
        TestDatabase::new_sqlite_default("streaming-response-atomic-reject.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));

    let occupied_id = "4f1cc9e5-12f7-45eb-a020-71a0b742fef4";
    let occupied = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(occupied_id))
        .expect("handle should construct");
    assert!(occupied.record_artifact_capture(
        ArtifactKindV4::UpstreamResponse,
        ready_artifact_handle(occupied_id, ArtifactKindV4::UpstreamResponse),
    ));
    assert_eq!(
        occupied.commit_streaming_response(
            200,
            ready_artifact_handle(occupied_id, ArtifactKindV4::UpstreamResponse),
            ready_artifact_handle(occupied_id, ArtifactKindV4::DownstreamResponse),
        ),
        RequestEvidenceStreamingResponseCommit::Rejected
    );
    assert!(!occupied.has_artifact_capture_for_test(ArtifactKindV4::DownstreamResponse));
    assert!(occupied.record_actual_response(ActualResponseMode::NotFormed, None));

    let wrong_kind_id = "3f1cc9e5-12f7-45eb-a020-71a0b742fef3";
    let wrong_kind = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(wrong_kind_id))
        .expect("handle should construct");
    assert_eq!(
        wrong_kind.commit_streaming_response(
            200,
            ready_artifact_handle(wrong_kind_id, ArtifactKindV4::DownstreamRequest),
            ready_artifact_handle(wrong_kind_id, ArtifactKindV4::DownstreamResponse),
        ),
        RequestEvidenceStreamingResponseCommit::Rejected
    );
    assert!(!wrong_kind.has_artifact_capture_for_test(ArtifactKindV4::UpstreamResponse));
    assert!(!wrong_kind.has_artifact_capture_for_test(ArtifactKindV4::DownstreamResponse));
    assert!(wrong_kind.record_actual_response(ActualResponseMode::NotFormed, None));

    let terminal_id = "2f1cc9e5-12f7-45eb-a020-71a0b742fef2";
    let terminal = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(terminal_id))
        .expect("handle should construct");
    assert_eq!(
        terminal
            .finish_error_async(
                ExecutionStage::DownstreamSend,
                ResponseVisibility::NotVisible,
                error_facts(),
            )
            .await,
        RequestEvidenceFinish::Submitted
    );
    assert_eq!(
        terminal.commit_streaming_response(
            200,
            ready_artifact_handle(terminal_id, ArtifactKindV4::UpstreamResponse),
            ready_artifact_handle(terminal_id, ArtifactKindV4::DownstreamResponse),
        ),
        RequestEvidenceStreamingResponseCommit::Rejected
    );
    assert!(!terminal.has_artifact_capture_for_test(ArtifactKindV4::UpstreamResponse));
    assert!(!terminal.has_artifact_capture_for_test(ArtifactKindV4::DownstreamResponse));

    writer.close_and_drain().await;
}

#[tokio::test]
async fn terminal_hook_and_response_finish_before_ordered_artifact_finalization() {
    let database =
        TestDatabase::new_sqlite_default("request-evidence-artifact-finalization.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef7";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id))
        .expect("handle should construct");
    let downstream_manifest = artifact_manifest(request_id, ArtifactKindV4::DownstreamRequest);
    let upstream_manifest = artifact_manifest(request_id, ArtifactKindV4::UpstreamRequest);
    let (downstream_completion, downstream_capture) =
        ArtifactCaptureHandle::pending(downstream_manifest.clone());
    let (upstream_completion, upstream_capture) =
        ArtifactCaptureHandle::pending(upstream_manifest.clone());
    assert!(handle.record_artifact_capture(ArtifactKindV4::DownstreamRequest, downstream_capture,));
    assert!(handle.record_artifact_capture(ArtifactKindV4::UpstreamRequest, upstream_capture,));
    assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
    let terminal_hook_called = Arc::new(AtomicBool::new(false));

    let finish = tokio::time::timeout(Duration::from_millis(50), {
        let terminal_hook_called = Arc::clone(&terminal_hook_called);
        handle.finish_success_async_with_terminal_hook(
            ResponseVisibility::HeadersCommitted,
            move || terminal_hook_called.store(true, Ordering::Release),
        )
    })
    .await
    .expect("terminal completion must not wait for Artifact handles");

    assert_eq!(finish, RequestEvidenceFinish::Submitted);
    assert!(terminal_hook_called.load(Ordering::Acquire));
    assert_eq!(writer.snapshot().finalizations_active, 1);
    assert_eq!(writer.snapshot().enqueued, 0);
    upstream_completion
        .complete(upstream_manifest)
        .expect("upstream completion should remain owned");
    tokio::task::yield_now().await;
    assert_eq!(
        writer.snapshot().enqueued,
        0,
        "canonical DownstreamRequest ordering must keep finalization pending"
    );
    downstream_completion
        .complete(downstream_manifest)
        .expect("downstream completion should remain owned");

    writer
        .flush()
        .await
        .expect("finalized Envelope should flush");
    let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
        database.runtime().as_ref(),
        request_id,
    )
    .await
    .expect("persisted Artifact manifests should query");
    assert_eq!(artifacts.len(), 2);
    assert_eq!(
        artifacts[0].initial_manifest.artifact_kind(),
        ArtifactKindV4::DownstreamRequest
    );
    assert_eq!(
        artifacts[1].initial_manifest.artifact_kind(),
        ArtifactKindV4::UpstreamRequest
    );
    assert_eq!(writer.snapshot().finalizations_active, 0);
    writer.close_and_drain().await;
}

#[tokio::test]
async fn finalizer_shutdown_freezes_unresolved_capture_as_shutdown_interrupted() {
    let database =
        TestDatabase::new_sqlite_default("request-evidence-finalizer-shutdown.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let finalizer = Arc::new(EvidenceFinalizer::new(Arc::clone(&writer), 2));
    let request_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef6";
    let handle = RequestEvidenceHandle::try_new_supervised(
        Arc::clone(&writer),
        Arc::clone(&finalizer),
        start(request_id),
    )
    .expect("handle should construct");
    let fallback = artifact_manifest(request_id, ArtifactKindV4::DownstreamRequest);
    let (_completion, capture) = ArtifactCaptureHandle::pending(fallback);
    assert!(handle.record_artifact_capture(ArtifactKindV4::DownstreamRequest, capture));
    assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
    assert_eq!(
        handle
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted
    );

    tokio::time::timeout(Duration::from_millis(50), finalizer.close_and_drain())
        .await
        .expect("finalizer shutdown must bound unresolved handles");
    writer
        .flush()
        .await
        .expect("shutdown manifest should flush");
    let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
        database.runtime().as_ref(),
        request_id,
    )
    .await
    .expect("shutdown Artifact manifest should query");
    assert_eq!(artifacts.len(), 1);
    assert_eq!(
        artifacts[0].initial_manifest.failure_code(),
        Some(ArtifactFailureCodeV4::ShutdownInterrupted)
    );
    assert!(!finalizer.snapshot().accepting);
    assert_eq!(finalizer.snapshot().active, 0);
    writer.close_and_drain().await;
}

#[tokio::test]
async fn finalizer_capacity_is_bounded_and_rejection_becomes_an_evidence_gap() {
    let database =
        TestDatabase::new_sqlite_default("request-evidence-finalizer-capacity.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let finalizer = Arc::new(EvidenceFinalizer::new(Arc::clone(&writer), 1));
    let first_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef4";
    let second_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef5";
    let first = RequestEvidenceHandle::try_new_supervised(
        Arc::clone(&writer),
        Arc::clone(&finalizer),
        start(first_id),
    )
    .unwrap();
    let second = RequestEvidenceHandle::try_new_supervised(
        Arc::clone(&writer),
        Arc::clone(&finalizer),
        start(second_id),
    )
    .unwrap();
    let fallback = artifact_manifest(first_id, ArtifactKindV4::DownstreamRequest);
    let (_completion, capture) = ArtifactCaptureHandle::pending(fallback);
    assert!(first.record_artifact_capture(ArtifactKindV4::DownstreamRequest, capture));
    assert!(first.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
    assert!(second.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));

    assert_eq!(
        first
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted
    );
    assert_eq!(
        second
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::WriterRejected
    );
    assert_eq!(finalizer.snapshot().active, 1);
    assert_eq!(finalizer.snapshot().rejected, 1);

    finalizer.close_and_drain().await;
    writer
        .flush()
        .await
        .expect("accepted finalization should flush");
    let snapshot = writer.snapshot();
    assert_eq!(snapshot.finalizations_high_water, 1);
    assert_eq!(
        snapshot.gaps_by_reason[&EvidenceGapReason::AdmissionTaskUnavailable],
        1
    );
    writer.close_and_drain().await;
}

#[test]
fn frozen_facts_are_recorded_before_missing_runtime_rejection() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime should build");
    let (handle, metrics, finalizer, writer) = runtime.block_on(async {
        let database =
            TestDatabase::new_sqlite_default("request-evidence-metrics-no-runtime.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let metrics = Arc::new(ProcessMetrics::new(true));
        let finalizer = Arc::new(EvidenceFinalizer::new_with_process_metrics(
            Arc::clone(&writer),
            1,
            Arc::clone(&metrics),
        ));
        let handle = prepared_metered_handle(
            Arc::clone(&writer),
            Arc::clone(&finalizer),
            "02bca105-ff00-40ed-b8f5-461d829142f0",
            1,
        );
        (handle, metrics, finalizer, writer)
    });
    drop(runtime);

    assert_eq!(
        handle.finish_success(ResponseVisibility::HeadersCommitted),
        RequestEvidenceFinish::WriterRejected,
    );
    let body = process_metrics_body(&metrics);
    assert!(body.contains(
        "cyder_api_usage_facts_total{billability=\"billable\",completeness=\"partial\",finality=\"final\"} 1"
    ));
    assert!(body.contains(
        "cyder_api_cost_facts_total{billing_mode=\"metered\",rating_status=\"unrated\"} 1"
    ));
    assert_eq!(finalizer.snapshot().rejected, 1);
    drop(handle);
    drop(finalizer);
    drop(writer);
}

#[tokio::test]
async fn frozen_facts_are_recorded_before_slot_and_writer_rejections() {
    let database =
        TestDatabase::new_sqlite_default("request-evidence-metrics-rejections.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let metrics = Arc::new(ProcessMetrics::new(true));
    let finalizer = Arc::new(EvidenceFinalizer::new_with_process_metrics(
        Arc::clone(&writer),
        1,
        Arc::clone(&metrics),
    ));
    let first_id = "80b7e705-dda9-472b-93c8-445cbce695ee";
    let first = prepared_metered_handle(Arc::clone(&writer), Arc::clone(&finalizer), first_id, 1);
    let second = prepared_metered_handle(
        Arc::clone(&writer),
        Arc::clone(&finalizer),
        "d4516b82-a452-4bc1-af70-595942825dc4",
        2,
    );
    let fallback = artifact_manifest(first_id, ArtifactKindV4::DownstreamRequest);
    let (_completion, capture) = ArtifactCaptureHandle::pending(fallback);
    assert!(first.record_artifact_capture(ArtifactKindV4::DownstreamRequest, capture));

    assert_eq!(
        first
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted,
    );
    assert_eq!(
        second
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::WriterRejected,
    );
    let body = process_metrics_body(&metrics);
    assert!(body.contains(
        "cyder_api_usage_facts_total{billability=\"billable\",completeness=\"partial\",finality=\"final\"} 2"
    ));
    assert!(body.contains(
        "cyder_api_cost_facts_total{billing_mode=\"metered\",rating_status=\"unrated\"} 2"
    ));
    assert_eq!(finalizer.snapshot().rejected, 1);
    finalizer.close_and_drain().await;
    writer
        .flush()
        .await
        .expect("accepted evidence should flush");

    let writer_rejection_metrics = Arc::new(ProcessMetrics::new(true));
    let closed_writer = Arc::new(EvidenceWriter::new(database.runtime()));
    closed_writer.close_and_drain().await;
    let writer_rejection_finalizer = Arc::new(EvidenceFinalizer::new_with_process_metrics(
        Arc::clone(&closed_writer),
        1,
        Arc::clone(&writer_rejection_metrics),
    ));
    let rejected = prepared_metered_handle(
        Arc::clone(&closed_writer),
        Arc::clone(&writer_rejection_finalizer),
        "d39725b3-61d0-49ef-a675-9273cd7bb7f5",
        3,
    );
    assert_eq!(
        rejected
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted,
    );
    writer_rejection_finalizer.flush().await;
    assert_eq!(writer_rejection_finalizer.snapshot().writer_rejected, 1);
    let body = process_metrics_body(&writer_rejection_metrics);
    assert!(body.contains(
        "cyder_api_usage_facts_total{billability=\"billable\",completeness=\"partial\",finality=\"final\"} 1"
    ));
    assert!(body.contains(
        "cyder_api_cost_facts_total{billing_mode=\"metered\",rating_status=\"unrated\"} 1"
    ));
    writer_rejection_finalizer.close_and_drain().await;
    writer.close_and_drain().await;
}

#[tokio::test]
async fn request_fatal_is_persisted_once_and_terminal_or_duplicate_mutation_is_ignored() {
    let database = TestDatabase::new_sqlite_default("request-transform-fatal.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "901cc9e5-12f7-45eb-a020-71a0b742fef9";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id))
        .expect("handle should construct");
    let failure = transform_failure(
        TransformFailureOrigin::InternalInvariant,
        TransformPhase::RequestEncode,
        TransformSemanticUnit::RequestEnvelope,
        TransformReasonCode::TargetSerializeFailed,
        None,
    );

    assert!(
        handle
            .record_transform_diagnostics(
                TransformSegmentV3::Request,
                false,
                &failure.summary,
                Some(&failure),
            )
            .expect("fatal request evidence should be valid")
    );
    assert!(
        !handle
            .record_transform_diagnostics(
                TransformSegmentV3::Request,
                false,
                &failure.summary,
                Some(&failure),
            )
            .expect("duplicate request segment should be a no-op")
    );
    assert_eq!(
        handle
            .finish_error_async(
                ExecutionStage::Transform,
                ResponseVisibility::NotVisible,
                error_facts(),
            )
            .await,
        RequestEvidenceFinish::Submitted,
    );
    assert!(
        !handle
            .record_transform_diagnostics(
                TransformSegmentV3::Request,
                false,
                &failure.summary,
                Some(&failure),
            )
            .expect("terminal mutation should be a no-op")
    );

    writer
        .flush()
        .await
        .expect("fatal RequestRecord should flush");
    let timeline = RequestRecordRepository::get_diagnostics_by_request_id(&database, request_id)
        .await
        .expect("fatal request diagnostics should reconstruct");
    assert_eq!(timeline.events.len(), 2);
    let DiagnosticDetailV5::TransformIssueGrouped(issue) = &timeline.events[0].detail else {
        panic!("fatal request should persist an Issue first");
    };
    assert_eq!(issue.segment, TransformSegmentV3::Request);
    assert_eq!(issue.outcome, TransformOutcomeKind::FatalError);
    assert_eq!(issue.action, TransformAction::Terminate);
    assert_eq!(
        issue.failure_origin,
        Some(TransformFailureOrigin::InternalInvariant),
    );
    assert!(matches!(
        timeline.events[1].detail,
        DiagnosticDetailV5::TransformSegmentSummarized(_)
    ));
    writer.close_and_drain().await;
}

#[tokio::test]
async fn non_stream_loss_segment_is_persisted_once_and_frozen_at_terminal() {
    let database = TestDatabase::new_sqlite_default("non-stream-transform-loss.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "911cc9e5-12f7-45eb-a020-71a0b742fef9";
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id))
        .expect("handle should construct");
    let mut collector = TransformDiagnosticCollector::default();
    for (outcome, semantic_unit, reason_code) in [
        (
            TransformOutcomeKind::ControlledLossMinor,
            TransformSemanticUnit::ReasoningContent,
            TransformReasonCode::UnsupportedReasoning,
        ),
        (
            TransformOutcomeKind::ControlledLossMajor,
            TransformSemanticUnit::ToolResult,
            TransformReasonCode::DeterministicTextDowngrade,
        ),
    ] {
        collector.record(TransformDiagnosticFact {
            sequence: 0,
            phase: TransformPhase::ResponseDecode,
            semantic_unit,
            outcome,
            action: TransformAction::Drop,
            reason_code,
            safe_summary: None,
        });
    }
    let summary = collector.into_summary();

    assert!(
        handle
            .record_transform_diagnostics(
                TransformSegmentV3::NonStreamResponse,
                false,
                &summary,
                None,
            )
            .expect("non-stream response loss evidence should be valid")
    );
    assert!(
        !handle
            .record_transform_diagnostics(
                TransformSegmentV3::NonStreamResponse,
                false,
                &summary,
                None,
            )
            .expect("duplicate non-stream response segment should be a no-op")
    );
    assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
    assert_eq!(
        handle
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted,
    );
    assert!(
        !handle
            .record_transform_diagnostics(
                TransformSegmentV3::NonStreamResponse,
                false,
                &summary,
                None,
            )
            .expect("terminal mutation should be a no-op")
    );

    writer.flush().await.expect("RequestRecord should flush");
    let timeline = RequestRecordRepository::get_diagnostics_by_request_id(&database, request_id)
        .await
        .expect("non-stream response diagnostics should reconstruct");
    assert_eq!(timeline.events.len(), 3);
    let issues = timeline
        .events
        .iter()
        .filter_map(|event| match &event.detail {
            DiagnosticDetailV5::TransformIssueGrouped(issue) => Some(issue),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(issues.len(), 2);
    assert!(issues.iter().all(|issue| {
        issue.segment == TransformSegmentV3::NonStreamResponse && issue.failure_origin.is_none()
    }));
    assert!(
        issues
            .iter()
            .any(|issue| issue.outcome == TransformOutcomeKind::ControlledLossMinor)
    );
    assert!(
        issues
            .iter()
            .any(|issue| issue.outcome == TransformOutcomeKind::ControlledLossMajor)
    );
    let DiagnosticDetailV5::TransformSegmentSummarized(segment) = &timeline.events[2].detail else {
        panic!("non-stream response segment must end with a Summary")
    };
    assert_eq!(segment.segment, TransformSegmentV3::NonStreamResponse);
    assert_eq!(
        segment.highest_outcome,
        TransformOutcomeKind::ControlledLossMajor
    );
    writer.close_and_drain().await;
}

#[tokio::test]
async fn non_stream_typed_fatal_origins_reconstruct_without_payload() {
    let database = TestDatabase::new_sqlite_default("non-stream-transform-fatal.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let cases = [
        (
            "921cc9e5-12f7-45eb-a020-71a0b742fef9",
            TransformFailureOrigin::UpstreamPayload,
            TransformPhase::ResponseDecode,
            TransformReasonCode::SourceDecodeFailed,
        ),
        (
            "931cc9e5-12f7-45eb-a020-71a0b742fef9",
            TransformFailureOrigin::TargetEncoding,
            TransformPhase::ResponseEncode,
            TransformReasonCode::TargetEncodeFailed,
        ),
        (
            "941cc9e5-12f7-45eb-a020-71a0b742fef9",
            TransformFailureOrigin::InternalInvariant,
            TransformPhase::ResponseEncode,
            TransformReasonCode::TargetSerializeFailed,
        ),
    ];

    for (request_id, origin, phase, reason_code) in cases {
        let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id))
            .expect("handle should construct");
        let failure = transform_failure(
            origin,
            phase,
            TransformSemanticUnit::ResponseEnvelope,
            reason_code,
            None,
        );
        assert!(
            handle
                .record_transform_diagnostics(
                    TransformSegmentV3::NonStreamResponse,
                    false,
                    &failure.summary,
                    Some(&failure),
                )
                .expect("typed response failure evidence should be valid")
        );
        assert_eq!(
            handle
                .finish_error_async(
                    ExecutionStage::Transform,
                    ResponseVisibility::NotVisible,
                    error_facts(),
                )
                .await,
            RequestEvidenceFinish::Submitted,
        );
    }

    writer.flush().await.expect("RequestRecords should flush");
    for (request_id, expected_origin, _, _) in cases {
        let timeline =
            RequestRecordRepository::get_diagnostics_by_request_id(&database, request_id)
                .await
                .expect("typed response failure diagnostics should reconstruct");
        assert_eq!(timeline.events.len(), 2);
        let DiagnosticDetailV5::TransformIssueGrouped(issue) = &timeline.events[0].detail else {
            panic!("typed response failure must persist an Issue")
        };
        assert_eq!(issue.segment, TransformSegmentV3::NonStreamResponse);
        assert_eq!(issue.outcome, TransformOutcomeKind::FatalError);
        assert_eq!(issue.action, TransformAction::Terminate);
        assert_eq!(issue.failure_origin, Some(expected_origin));
    }
    writer.close_and_drain().await;
}

#[tokio::test]
async fn competing_terminal_owners_submit_exactly_once() {
    let database = TestDatabase::new_sqlite_default("request-evidence-race.sqlite").await;
    let handle = RequestEvidenceHandle::try_new(
        Arc::new(EvidenceWriter::new(database.runtime())),
        start("af1cc9e5-12f7-45eb-a020-71a0b742fefa"),
    )
    .expect("handle should construct");
    let barrier = Arc::new(Barrier::new(3));
    let success = {
        let handle = handle.clone();
        let barrier = Arc::clone(&barrier);
        tokio::spawn(async move {
            barrier.wait().await;
            handle
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await
        })
    };
    let failure = {
        let handle = handle.clone();
        let barrier = Arc::clone(&barrier);
        tokio::spawn(async move {
            barrier.wait().await;
            handle
                .finish_error_async(
                    ExecutionStage::DownstreamSend,
                    ResponseVisibility::HeadersCommitted,
                    error_facts(),
                )
                .await
        })
    };
    barrier.wait().await;
    let outcomes = [success.await.unwrap(), failure.await.unwrap()];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| **outcome == RequestEvidenceFinish::Submitted)
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| **outcome == RequestEvidenceFinish::AlreadyTerminal)
            .count(),
        1
    );
    let _ = handle.inner.writer.flush().await;
    RequestRecordRepository::get_by_request_id(&database, "af1cc9e5-12f7-45eb-a020-71a0b742fefa")
        .await
        .expect("one competing terminal should persist");
    handle.inner.writer.close_and_drain().await;
}

#[tokio::test]
async fn diagnostic_mutation_is_bounded_by_the_shared_terminal_freeze() {
    let database =
        TestDatabase::new_sqlite_default("request-evidence-diagnostic-terminal.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let handle = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        start("a01cc9e5-12f7-45eb-a020-71a0b742fef0"),
    )
    .expect("handle should construct");

    assert!(
        handle
            .record_diagnostic(
                ExecutionStage::Authentication,
                DiagnosticDetailV5::AclAllowed(AclDecisionDetailV1::default(AclEffectV1::Allow,)),
            )
            .expect("typed diagnostic should be valid")
    );
    assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
    assert_eq!(
        handle
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted
    );
    assert!(
        !handle
            .record_diagnostic(
                ExecutionStage::Governance,
                DiagnosticDetailV5::GovernanceAdmitted,
            )
            .expect("post-terminal mutation should be a no-op")
    );

    let events = handle.lock_draft().diagnostics.clone().into_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].sequence(), 1);
    assert!(events[0].occurred_after_ms() >= 0);
    assert_eq!(events[0].kind(), DiagnosticEventKindV5::AclAllowed);
    writer.close_and_drain().await;
}

#[tokio::test]
async fn downstream_construction_failure_persists_structured_terminal_record() {
    let database =
        TestDatabase::new_sqlite_default("request-evidence-downstream-send.sqlite").await;
    let handle = RequestEvidenceHandle::try_new(
        Arc::new(EvidenceWriter::new(database.runtime())),
        start("b01cc9e5-12f7-45eb-a020-71a0b742fef0"),
    )
    .expect("handle should construct");
    let error = ErrorFacts::try_new(
        ProxyErrorCode::DownstreamSendError,
        500,
        None,
        None,
        "The gateway could not construct the downstream response.",
    )
    .expect("downstream construction error should be valid");

    assert_eq!(
        handle
            .finish_error_async(
                ExecutionStage::DownstreamSend,
                ResponseVisibility::NotVisible,
                error,
            )
            .await,
        RequestEvidenceFinish::Submitted
    );
    let _ = handle.inner.writer.flush().await;
    let row = RequestRecordRepository::get_by_request_id(
        &database,
        "b01cc9e5-12f7-45eb-a020-71a0b742fef0",
    )
    .await
    .expect("downstream construction failure should persist");
    assert_eq!(row.status, RequestRecordStatus::Error);
    assert_eq!(row.terminal_stage, ExecutionStage::DownstreamSend);
    assert_eq!(row.visibility, ResponseVisibility::NotVisible);
    assert_eq!(row.error_code.as_deref(), Some("downstream_send_error"));
    assert!(row.provider_id.is_none());
    assert!(row.target.is_none());
    assert!(row.upstream_protocol.is_none());
    handle.inner.writer.close_and_drain().await;
}

#[tokio::test]
async fn writer_failure_has_no_result_channel_back_into_the_terminal_owner() {
    let database = TestDatabase::new_sqlite_default("request-evidence-writer-failure.sqlite").await;
    let runtime = database.runtime();
    let writer = Arc::new(EvidenceWriter::new(Arc::clone(&runtime)));
    let handle = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        start("bf1cc9e5-12f7-45eb-a020-71a0b742fefb"),
    )
    .expect("handle should construct");
    runtime.close_and_drain().await;

    assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
    assert_eq!(
        handle
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted,
        "the proxy owner observes only queue acceptance, never a DB result"
    );
    writer.close_and_drain().await;
}

#[tokio::test]
async fn invalid_snapshot_is_terminal_and_never_retried() {
    let database = TestDatabase::new_sqlite_default("request-evidence-invalid.sqlite").await;
    let mut invalid = start("cf1cc9e5-12f7-45eb-a020-71a0b742fefc");
    invalid.operation = RequestOperation::Generation;
    invalid.stream_mode = RequestStreamMode::Unknown;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), invalid)
        .expect("handle should construct");

    assert_eq!(
        handle
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::InvalidSnapshot
    );
    assert_eq!(
        handle.finish_error(
            ExecutionStage::Parse,
            ResponseVisibility::NotVisible,
            error_facts(),
        ),
        RequestEvidenceFinish::AlreadyTerminal
    );
    let report = writer.close_and_drain().await;
    assert_eq!(report.gaps, 1);
    let snapshot = writer.snapshot();
    assert_eq!(snapshot.gap_total, 1);
    assert_eq!(
        snapshot.gaps_by_reason[&EvidenceGapReason::FreezeInvalid],
        1
    );
    assert_eq!(snapshot.recent_gaps.len(), 1);
    assert_eq!(
        snapshot.recent_gaps[0].error_category,
        Some(EvidenceErrorCategory::Validation)
    );
}

#[tokio::test]
async fn invalid_diagnostic_envelope_becomes_a_typed_freeze_gap() {
    let database =
        TestDatabase::new_sqlite_default("request-evidence-invalid-diagnostic.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let handle = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        start("ce1cc9e5-12f7-45eb-a020-71a0b742fefc"),
    )
    .expect("handle should construct");
    assert!(
        handle
            .record_diagnostic(
                ExecutionStage::Authentication,
                DiagnosticDetailV5::AclAllowed(AclDecisionDetailV1::default(AclEffectV1::Allow,)),
            )
            .expect("typed diagnostic should be valid")
    );
    handle
        .lock_draft()
        .diagnostics
        .set_event_sequence_for_test(0, 2);

    assert_eq!(
        handle
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::InvalidSnapshot
    );
    assert_eq!(
        handle.finish_error(
            ExecutionStage::Parse,
            ResponseVisibility::NotVisible,
            error_facts(),
        ),
        RequestEvidenceFinish::AlreadyTerminal
    );
    let report = writer.close_and_drain().await;
    assert_eq!(report.gaps, 1);
    let snapshot = writer.snapshot();
    assert_eq!(
        snapshot.gaps_by_reason[&EvidenceGapReason::FreezeInvalid],
        1
    );
    assert_eq!(
        snapshot.recent_gaps[0].error_category,
        Some(EvidenceErrorCategory::Validation)
    );
    assert!(
        RequestRecordRepository::get_by_request_id(
            &database,
            "ce1cc9e5-12f7-45eb-a020-71a0b742fefc",
        )
        .await
        .is_err(),
        "invalid diagnostics must not fabricate a fallback record"
    );
}

#[tokio::test]
async fn invalid_timing_freeze_fails_without_relocking_the_draft() {
    let database = TestDatabase::new_sqlite_default("request-evidence-invalid-timing.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let handle = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        start("df1cc9e5-12f7-45eb-a020-71a0b742fefd"),
    )
    .expect("handle should construct");
    assert!(handle.record_timing(RequestEvidenceTimingFacts {
        first_response_body_after_ms: Some(60_000),
        ..RequestEvidenceTimingFacts::default()
    }));

    assert_eq!(
        handle
            .finish_error_async(
                ExecutionStage::DownstreamSend,
                ResponseVisibility::NotVisible,
                error_facts(),
            )
            .await,
        RequestEvidenceFinish::InvalidSnapshot
    );
    writer.close_and_drain().await;
    let snapshot = writer.snapshot();
    assert_eq!(snapshot.gap_total, 1);
    assert_eq!(
        snapshot.gaps_by_reason[&EvidenceGapReason::FreezeInvalid],
        1
    );
    assert_eq!(
        snapshot.recent_gaps[0].error_category,
        Some(EvidenceErrorCategory::Validation)
    );
}

#[tokio::test]
async fn terminal_paths_share_bounded_admission_without_waiting_for_database() {
    let database = TestDatabase::new_sqlite(
        "request-evidence-bounded-admission.sqlite",
        1,
        DatabaseIoConfig {
            max_waiters: 1,
            queue_wait_timeout_seconds: 1,
            operation_deadline_seconds: 3,
            sqlite_busy_timeout_seconds: 1,
        },
    )
    .await;
    let runtime = database.runtime();
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let holder = {
        let runtime = Arc::clone(&runtime);
        let started = Arc::clone(&started);
        let release = Arc::clone(&release);
        tokio::spawn(async move {
            runtime
                .run_test_operation(DatabaseWorkload::Foreground, move || {
                    Box::pin(async move {
                        started.notify_one();
                        release.notified().await;
                        Ok::<(), PersistenceError>(())
                    })
                })
                .await
        })
    };
    started.notified().await;

    let writer = Arc::new(EvidenceWriter::with_config(
        Arc::clone(&runtime),
        EvidenceWriterConfig {
            queue_capacity: 1,
            max_admission_waiters: 1,
            admission_wait_timeout_ms: 5_000,
            max_buffered_bytes: 1024 * 1024,
            ..EvidenceWriterConfig::default()
        },
    ));
    let handles = [
        "e0000000-0000-4000-8000-000000000001",
        "e0000000-0000-4000-8000-000000000002",
        "e0000000-0000-4000-8000-000000000003",
        "e0000000-0000-4000-8000-000000000004",
    ]
    .map(|request_id| {
        RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id))
            .expect("handle should construct")
    });
    for handle in &handles {
        assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
    }

    assert_eq!(
        handles[0]
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted,
        "ordinary completion returns after admission while DB remains blocked"
    );
    wait_for_writer_snapshot(&writer, |snapshot| snapshot.in_flight == 1).await;
    assert_eq!(
        handles[1]
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted
    );
    let waiting = {
        let handle = handles[2].clone();
        tokio::spawn(async move {
            handle
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await
        })
    };
    wait_for_writer_snapshot(&writer, |snapshot| snapshot.admission_waiters == 1).await;

    assert_eq!(
        handles[3].finish_success(ResponseVisibility::HeadersCommitted),
        RequestEvidenceFinish::Submitted,
        "the detached Drop-compatible path must return after supervised finalization scheduling"
    );
    wait_for_writer_snapshot(&writer, |snapshot| {
        snapshot
            .gaps_by_reason
            .get(&EvidenceGapReason::AdmissionWaitersFull)
            == Some(&1)
    })
    .await;
    let saturated = writer.snapshot();
    assert_eq!(saturated.in_flight, 1);
    assert_eq!(saturated.queue_depth, 1);
    assert_eq!(saturated.admission_waiters, 1);
    assert_eq!(saturated.enqueued, 2);
    assert_eq!(
        saturated.gaps_by_reason[&EvidenceGapReason::AdmissionWaitersFull],
        1
    );
    assert!(saturated.buffered_bytes <= saturated.max_buffered_bytes);

    release.notify_one();
    holder.await.unwrap().unwrap();
    assert_eq!(waiting.await.unwrap(), RequestEvidenceFinish::Submitted);
    let report = writer.close_and_drain().await;
    assert_eq!(report.inserted, 3);
    assert_eq!(report.gaps, 1);
    let drained = writer.snapshot();
    assert_eq!(drained.queue_depth, 0);
    assert_eq!(drained.admission_waiters, 0);
    assert_eq!(drained.in_flight, 0);
    assert_eq!(drained.buffered_bytes, 0);
}
