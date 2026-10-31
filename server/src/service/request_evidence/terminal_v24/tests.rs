use super::*;
use crate::service::{
    billing_context::accounting::FrozenDispatchPricingV22,
    rating_context::{FrozenValuationPriceV5, ResolvedRateCardV5, accounting::*},
    request_evidence::*,
};
use cyder_database::TestDatabase;
use cyder_domain::{
    channel::*,
    cost::{
        accounting::AccountingMode,
        rate_card::{CurrencyCode, v5::*},
    },
    enums::*,
    fx::{FxRatio, v2::*},
    model::BillingScene,
    provider::ProviderCredentialMetadata,
    usage::v2::*,
};
use cyder_transform::wire_usage::*;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub(super) fn start(request_id: &str, streaming: bool) -> RequestEvidenceStart {
    RequestEvidenceStart {
        request_id: request_id.into(),
        observation: crate::logging::RequestObservationContext::for_test(request_id),
        client_request_id: Some("synthetic-client".into()),
        api_key: RequestApiKeyIdentity::Current {
            id: 50,
            credential_id: 52,
            name: "synthetic".into(),
            key_mask: "cyder****test".into(),
        },
        user_identity: Some(UserIdentity::try_new(7, "native_capture").unwrap()),
        client_ip: Some("127.0.0.1".into()),
        operation: RequestOperation::Conversation,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: if streaming {
            RequestStreamMode::Streaming
        } else {
            RequestStreamMode::NonStreaming
        },
        downstream_method: "POST".into(),
        downstream_request_url: Some(
            CapturedUrlV22::capture(&format!(
                "/ai/chat/completions?api_key=synthetic&keep={}",
                "x".repeat(9000)
            ))
            .unwrap(),
        ),
        received_at: 1000,
        received_instant: Instant::now(),
    }
}
pub(super) fn selected() -> SelectedChannelApiSnapshot {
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
    let credential = ProviderCredentialMetadata {
        id: 3,
        provider_id: 1,
        credential_form: ChannelCredentialForm::ApiKey,
        description: None,
        key_mask: "synthetic****test".into(),
        revision: 0,
        is_enabled: true,
        created_at: 1,
        updated_at: 1,
    };
    SelectedChannelApiSnapshot::current_for_test(
        identity,
        DownstreamProtocol::Openai,
        Some(&credential),
        None,
    )
    .unwrap()
}
pub(super) fn pricing(request_id: &str) -> FrozenDispatchPricingV22 {
    pricing_parameters(request_id, "USD", 10)
}
pub(super) fn pricing_parameters(
    request_id: &str,
    currency: &str,
    unit_amount: i64,
) -> FrozenDispatchPricingV22 {
    let target = crate::service::rating_context::accounting::tests::target(
        AccountingMode::CostOnly,
        Some(100),
    );
    let payload=ValidatedPricingPayloadV5::try_new(BillingScene::Conversation,None,
        serde_json::from_value(serde_json::json!({"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":unit_amount},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]},"scheduled":null})).unwrap()).unwrap();
    let price = FrozenValuationPriceV5 {
        rate_card: ResolvedRateCardV5::try_new(
            100,
            101,
            1,
            CurrencyCode::parse(currency).unwrap(),
            payload,
            None,
            BillingScene::Conversation,
            1001,
        )
        .unwrap(),
        adjustment: None,
        dispatch_price_issues: vec![],
    };
    let fx = FxRateFactV2::try_new(
        500,
        FxFactCandidateV2::manual(FxRatio::try_new(7, 1).unwrap(), None).unwrap(),
        1001,
    )
    .unwrap();
    FrozenDispatchPricingV22::try_new(
        request_id.into(),
        1001,
        vec![ComponentPricingV22 {
            identity: target.identity,
            profile: target.profile,
            pricing: ComponentPriceV22::Ready(price),
        }],
        None,
        None,
        &[],
        fx,
    )
    .unwrap()
}
async fn receive(
    receiver: &mut tokio::sync::mpsc::Receiver<NativeTerminalInputV24>,
) -> NativeTerminalInputV24 {
    tokio::time::timeout(Duration::from_secs(5), receiver.recv())
        .await
        .unwrap()
        .expect("native input capture")
}
fn error() -> ErrorFacts {
    ErrorFacts::try_new(
        ProxyErrorCode::ServerError,
        500,
        None,
        None,
        "synthetic terminal failure",
    )
    .unwrap()
}

#[tokio::test]
async fn native_unparsed_and_invalid_empty_model_captures_survive_the_legacy_nonempty_dto() {
    let db = TestDatabase::new_sqlite_default("native-unsent-capture.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(db.runtime()));
    let mut sink = writer.capture_native_inputs_for_test(2);
    for (index, name) in [None, Some("")].into_iter().enumerate() {
        let request_id = format!("00000000-0000-0000-0000-{:012}", index + 1900);
        let handle =
            RequestEvidenceHandle::try_new(writer.clone(), start(&request_id, false)).unwrap();
        if let Some(name) = name {
            assert!(handle.record_requested_model(name, name, None));
        }
        assert_eq!(
            handle
                .finish_error_async(
                    ExecutionStage::Parse,
                    ResponseVisibility::NotVisible,
                    error()
                )
                .await,
            RequestEvidenceFinish::Submitted
        );
        let captured = receive(&mut sink).await;
        let input = captured.terminal().input();
        assert_eq!(input.record.requested_model_name.as_deref(), name);
        assert_eq!(
            input.record.upstream_outcome,
            UpstreamOutcome::NotDispatched
        );
        assert_eq!(input.data.primary_usage_flags.request_status(), None);
        assert_eq!(
            input
                .data
                .primary_usage_flags
                .known(0)
                .then_some(input.data.primary_token_lower_bound),
            None
        );
        assert_eq!(input.data.primary_wallet_amount_picos.get(), 0);
        assert!(captured.pricing().is_none());
        assert!(captured.cost_debit_picos().is_none());
        assert!(input.data.billing_json.usage.is_empty());
        assert!(input.tools.first().map(|t| &t.billing_json).is_none());
        assert_eq!(input.record.upstream_reported_model, None);
        let url = input
            .data
            .detail_json
            .downstream_url
            .as_ref()
            .unwrap()
            .as_str();
        assert!(url.len() > 9000);
        assert!(url.contains("%5BREDACTED%5D"));
        assert!(!url.contains("api_key=synthetic"));
        assert_eq!(input.data.detail_json.error_summary_original_bytes, None);
        assert_eq!(
            handle.finish_success(ResponseVisibility::NotVisible),
            RequestEvidenceFinish::AlreadyTerminal
        );
    }
    writer.flush().await;
    assert!(writer.close_and_drain().await.completed);
    // These capture-only fixtures deliberately have no persisted User/Key owners.
    // The real store must reject them; observing an input is not a commit.
    assert_eq!(writer.snapshot().inserted, 0);
    assert_eq!(writer.snapshot().permanent_failures, 2);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn native_success_failure_cancel_and_stream_truncation_use_the_same_terminal_input() {
    let db = TestDatabase::new_sqlite_default("native-terminal-matrix.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(db.runtime()));
    let mut sink = writer.capture_native_inputs_for_test(4);
    for (index, streaming, success, cancelled) in [
        (0, false, true, false),
        (1, false, false, false),
        (2, true, false, true),
        (3, true, false, false),
    ] {
        let request_id = format!("00000000-0000-0000-0000-{:012}", index + 1910);
        let handle =
            RequestEvidenceHandle::try_new(writer.clone(), start(&request_id, streaming)).unwrap();
        assert!(handle.record_requested_model("public@raw", "public", None));
        assert!(handle.record_target_identity(
            ProviderSnapshot {
                id: 1,
                version_id: 2,
                provider_key: "synthetic".into(),
                name: "Synthetic".into()
            },
            ModelSnapshot {
                id: 10,
                version_id: 11,
                name: "public".into(),
                real_model_name: "native".into()
            }
        ));
        assert!(handle.record_channel_api(selected()));
        assert!(handle.record_upstream_request(Some("POST".into()),Some(CapturedUrlV22::capture(&format!("https://name:synthetic@upstream.invalid/{}?token=synthetic&keep=1#fragment","p".repeat(9000))).unwrap())));
        assert!(handle.record_upstream_status(if success { 200 } else { 502 }));
        assert!(
            handle
                .begin_dispatch_evidence(
                    pricing(&request_id),
                    vec![],
                    WireUsageProfile::OpenAiConversation,
                    0,
                    None
                )
                .unwrap()
        );
        assert!(
            handle
                .observe_usage_meter(
                    WireMeter::TokenUncachedInput,
                    60,
                    WireEvidenceSource::ProviderReported
                )
                .unwrap()
        );
        assert!(
            handle
                .observe_usage_meter(
                    WireMeter::TokenCacheRead,
                    40,
                    WireEvidenceSource::ProviderReported
                )
                .unwrap()
        );
        if success {
            assert!(
                handle
                    .observe_usage_detail(
                        WireDetail::ReasoningOutputTokens,
                        0,
                        WireEvidenceSource::ProviderReported
                    )
                    .unwrap()
            );
        }
        if success {
            assert!(
                handle
                    .observe_usage_meter(
                        WireMeter::TokenOutput,
                        50,
                        WireEvidenceSource::ProviderReported
                    )
                    .unwrap()
            );
        }
        if streaming && !success {
            assert!(
                handle
                    .observe_usage_meter(
                        WireMeter::TokenOutput,
                        5,
                        WireEvidenceSource::ProviderReported
                    )
                    .unwrap()
            );
        }
        assert!(handle.record_timing(RequestEvidenceTimingFacts {
            upstream_request_sent_at: Some(1001),
            upstream_request_sent_after_ms: Some(0),
            first_token_after_ms: Some(0),
            ..Default::default()
        }));
        assert!(handle.record_actual_response(
            if streaming {
                ActualResponseMode::Streaming
            } else {
                ActualResponseMode::NonStreaming
            },
            Some(if success { 200 } else { 502 })
        ));
        if success {
            assert!(handle.record_upstream_outcome(UpstreamOutcome::Succeeded));
        }
        let finish = if success {
            handle
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await
        } else if cancelled {
            handle
                .finish_cancelled_async(
                    ExecutionStage::DownstreamSend,
                    ResponseVisibility::BodyStarted,
                    ErrorFacts::try_new(
                        ProxyErrorCode::ClientCancelledError,
                        499,
                        None,
                        None,
                        "synthetic cancellation",
                    )
                    .unwrap(),
                )
                .await
        } else {
            handle
                .finish_error_async(
                    ExecutionStage::UpstreamResponse,
                    ResponseVisibility::HeadersCommitted,
                    error(),
                )
                .await
        };
        assert_eq!(finish, RequestEvidenceFinish::Submitted);
        let captured = receive(&mut sink).await;
        let input = captured.terminal().input();
        assert_eq!(
            input.record.status,
            if success {
                RequestRecordStatus::Success
            } else if cancelled {
                RequestRecordStatus::Cancelled
            } else {
                RequestRecordStatus::Error
            }
        );
        assert_eq!(input.record.user_id.get(), 7);
        assert_eq!(input.record.api_key_id.get(), 50);
        assert_eq!(input.record.provider_credential_id.unwrap().get(), 3);
        assert_eq!(input.record.upstream_reported_model, None);
        assert_eq!(
            input
                .data
                .primary_usage_flags
                .known(1)
                .then_some(input.data.primary_input_tokens)
                .unwrap()
                .get(),
            100
        );
        assert_eq!(
            input
                .data
                .primary_usage_flags
                .known(4)
                .then_some(input.data.primary_cache_read_input_tokens)
                .unwrap()
                .get(),
            40
        );
        assert_eq!(
            input
                .data
                .primary_usage_flags
                .known(2)
                .then_some(input.data.primary_output_tokens)
                .map(|n| n.get()),
            if success {
                Some(50)
            } else if streaming {
                Some(5)
            } else {
                None
            }
        );
        assert_eq!(
            input.data.primary_usage_flags.request_status(),
            Some(if success {
                UsageStatusV22::FinalComplete
            } else {
                UsageStatusV22::NonFinal
            })
        );
        assert_eq!(
            input
                .data
                .primary_usage_flags
                .contains(UsageFlagsV24::SPEED_OUTPUT_COMPLETE)
                .then_some(input.data.primary_output_tokens)
                .map(|n| n.get()),
            if success { Some(50) } else { None }
        );
        assert_eq!(input.data.first_token_after_ms, streaming.then_some(0));
        assert_eq!(
            input.data.billing_json.rate_card_version_id.unwrap().get(),
            101
        );
        assert_eq!(input.data.primary_amount_picos.get(), 10);
        assert_eq!(input.data.primary_wallet_amount_picos.get(), 0);
        assert!(input.tools.is_empty());
        assert!(input.tools.first().map(|t| &t.billing_json).is_none());
        assert!(
            input
                .data
                .billing_json
                .usage
                .iter()
                .filter(|u| u.measure == UsageMeasure::Token && u.purpose == UsagePurpose::Standard)
                .all(|u| u.modality == UsageModality::All)
        );
        let url = input
            .data
            .detail_json
            .actual_upstream_url
            .as_ref()
            .unwrap()
            .as_str();
        assert!(url.len() > 9000);
        assert!(!url.contains("synthetic"));
        assert!(!url.contains('#'));
        assert_eq!(
            TerminalRecordV24::decode(&captured.terminal().encode().unwrap()).unwrap(),
            captured.terminal().clone()
        );
    }
    writer.flush().await;
    assert!(writer.close_and_drain().await.completed);
    assert_eq!(writer.snapshot().inserted, 0);
    assert_eq!(writer.snapshot().permanent_failures, 4);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn native_patch_capture_distinguishes_empty_blocked_applied_and_the_actual_failed_rule() {
    use crate::proxy::runtime::request_patch::{
        apply_request_patches_with_observer, record_runtime_request_patch_diagnostics,
        runtime_request_patch_trace_from_plan,
    };
    use cyder_domain::request_patch::*;
    let db = TestDatabase::new_sqlite_default("native-patch-capture.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(db.runtime()));
    let mut sink = writer.capture_native_inputs_for_test(4);
    let rules = vec![
        CatalogRequestPatchRule {
            variant_id: 60,
            version_id: 70,
            ordinal: 1,
            placement: RequestPatchPlacement::Body,
            target: "/temperature".into(),
            operation: RequestPatchOperation::Set,
            value_json: Some("0.7".into()),
            description: None,
            created_at: 1,
            updated_at: 1,
        },
        CatalogRequestPatchRule {
            variant_id: 60,
            version_id: 70,
            ordinal: 2,
            placement: RequestPatchPlacement::Body,
            target: "/extra/value".into(),
            operation: RequestPatchOperation::Set,
            value_json: Some("2".into()),
            description: None,
            created_at: 1,
            updated_at: 1,
        },
    ];
    let variant = CatalogRequestPatchVariant {
        id: 60,
        version_id: 70,
        provider_id: 1,
        request_contract: ApiRequestContractId::ChatCompletions,
        model_id: None,
        suffix: None,
        enabled: true,
        expose_in_models: false,
        rules,
    };
    for case in 0..4 {
        let request_id = format!("00000000-0000-0000-0000-{:012}", 1920 + case);
        let handle =
            RequestEvidenceHandle::try_new(writer.clone(), start(&request_id, false)).unwrap();
        assert!(handle.record_target_identity(
            ProviderSnapshot {
                id: 1,
                version_id: 2,
                provider_key: "synthetic".into(),
                name: "Synthetic".into()
            },
            ModelSnapshot {
                id: 10,
                version_id: 11,
                name: "public".into(),
                real_model_name: "native".into()
            }
        ));
        let variants = if case == 0 {
            vec![]
        } else if case == 1 {
            let mut duplicate = variant.clone();
            duplicate.id = 61;
            duplicate.version_id = 71;
            for rule in &mut duplicate.rules {
                rule.variant_id = 61;
                rule.version_id = 71;
            }
            vec![variant.clone(), duplicate]
        } else {
            vec![variant.clone()]
        };
        let plan = crate::service::request_patch::resolve_request_patch_plan(
            &variants,
            1,
            ChannelType::Openai,
            ApiRequestContractId::ChatCompletions,
            Some(10),
            None,
        );
        let trace = runtime_request_patch_trace_from_plan(&plan);
        record_runtime_request_patch_diagnostics(&trace, &handle).unwrap();
        if case != 1 {
            let mut body = if case == 3 {
                serde_json::json!({"model":"native","extra":42})
            } else {
                serde_json::json!({"model":"native","extra":{}})
            };
            let result = apply_request_patches_with_observer(
                &mut body,
                &mut reqwest::Url::parse("https://synthetic.invalid/v1/chat/completions").unwrap(),
                &mut axum::http::HeaderMap::new(),
                &trace.applied_rules,
                RequestPatchProtectionContext {
                    request_contract: ApiRequestContractId::ChatCompletions,
                    operation: RequestOperation::Conversation,
                    multipart: false,
                },
                Some(&handle),
            );
            assert_eq!(result.is_err(), case == 3);
            if case == 2 {
                assert_eq!(body["temperature"], serde_json::json!(0.7));
            }
        }
        assert_eq!(
            handle
                .finish_error_async(
                    ExecutionStage::Materialize,
                    ResponseVisibility::NotVisible,
                    error()
                )
                .await,
            RequestEvidenceFinish::Submitted
        );
        let captured = receive(&mut sink).await;
        let patch = captured
            .terminal()
            .input()
            .data
            .detail_json
            .patch
            .as_ref()
            .unwrap();
        assert_eq!(
            patch.result,
            match case {
                0 => PatchApplicationResultV22::NotNeeded,
                1 => PatchApplicationResultV22::NotApplied,
                2 => PatchApplicationResultV22::Applied,
                _ => PatchApplicationResultV22::Failed,
            }
        );
        match case {
            0 => {
                assert!(patch.version_ids.is_empty());
                assert_eq!(patch.planned_rules, Some(vec![]));
            }
            1 => {
                assert_eq!(
                    patch
                        .version_ids
                        .iter()
                        .map(|n| n.get())
                        .collect::<Vec<_>>(),
                    vec![70]
                );
                assert!(patch.planned_rules.is_none());
                assert_eq!(
                    patch.evaluation_issue.as_ref().unwrap().code,
                    PatchEvaluationIssueCodeV22::DuplicateScope
                );
            }
            _ => {
                assert_eq!(patch.version_ids[0].get(), 70);
                assert_eq!(
                    patch
                        .planned_rules
                        .as_ref()
                        .unwrap()
                        .iter()
                        .map(|r| r.rule_ordinal)
                        .collect::<Vec<_>>(),
                    vec![2, 1]
                );
                assert_eq!(
                    patch.failed_rule.map(|r| r.rule_ordinal),
                    (case == 3).then_some(2)
                );
            }
        }
    }
    writer.flush().await;
    assert!(writer.close_and_drain().await.completed);
    assert_eq!(writer.snapshot().inserted, 0);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn native_error_original_byte_count_exists_only_after_real_utf8_truncation() {
    let db = TestDatabase::new_sqlite_default("native-error-capture.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(db.runtime()));
    let mut sink = writer.capture_native_inputs_for_test(1);
    let handle = RequestEvidenceHandle::try_new(
        writer.clone(),
        start("00000000-0000-0000-0000-000000001930", false),
    )
    .unwrap();
    let message = "合成失败".repeat(4000);
    let error =
        ErrorFacts::try_new(ProxyErrorCode::ServerError, 500, None, None, &message).unwrap();
    assert!(error.summary_truncated());
    handle
        .finish_error_async(ExecutionStage::Parse, ResponseVisibility::NotVisible, error)
        .await;
    let captured = receive(&mut sink).await;
    let detail = &captured.terminal().input().data.detail_json;
    assert_eq!(
        detail.error_summary_original_bytes.unwrap().get(),
        message.len() as i64
    );
    let summary = detail.error_summary.as_ref().unwrap();
    assert!(summary.len() < message.len());
    assert!(message.starts_with(summary));
    writer.flush().await;
    assert!(writer.close_and_drain().await.completed);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn native_configured_tool_requires_real_execution_and_keeps_known_zero_and_image_identities()
{
    let db = TestDatabase::new_sqlite_default("native-tool-capture.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(db.runtime()));
    let mut sink = writer.capture_native_inputs_for_test(3);
    for (index, count) in [None, Some(0), Some(2)].into_iter().enumerate() {
        let request_id = format!("00000000-0000-0000-0000-{:012}", 1940 + index);
        let base = pricing(&request_id);
        let mut owners = base.rating.components().to_vec();
        let tool_identity = UsageComponentIdentity::new(
            2,
            UsageComponentRole::HostedImageTool,
            BillingScene::HostedImageTool,
            1,
            20,
            21,
            "tool",
            "native-tool",
        )
        .unwrap();
        let mut tool = owners[0].clone();
        tool.identity = tool_identity.clone();
        tool.profile.profile_id = 40;
        tool.profile.profile_version_id = 41;
        tool.profile.model_id = 20;
        tool.profile.scene = BillingScene::HostedImageTool;
        tool.profile.rate_card_id = None;
        tool.pricing = ComponentPriceV22::Unavailable(
            cyder_domain::cost::rating::v6::PricingUnavailableReason::MissingBinding,
        );
        owners.push(tool);
        let context = FrozenDispatchPricingV22::try_new(
            request_id.clone(),
            1001,
            owners,
            None,
            None,
            &[],
            base.fx_fact,
        )
        .unwrap();
        let handle =
            RequestEvidenceHandle::try_new(writer.clone(), start(&request_id, false)).unwrap();
        assert!(handle.record_target_identity(
            ProviderSnapshot {
                id: 1,
                version_id: 2,
                provider_key: "synthetic".into(),
                name: "Synthetic".into()
            },
            ModelSnapshot {
                id: 10,
                version_id: 11,
                name: "public".into(),
                real_model_name: "native".into()
            }
        ));
        assert!(handle.record_channel_api(selected()));
        assert!(handle.record_upstream_request(
            Some("POST".into()),
            Some(CapturedUrlV22::capture("https://synthetic.invalid/v1/chat/completions").unwrap())
        ));
        assert!(
            handle
                .begin_dispatch_evidence(
                    context,
                    vec![],
                    WireUsageProfile::OpenAiConversation,
                    0,
                    None
                )
                .unwrap()
        );
        for (meter, quantity) in [
            (WireMeter::TokenUncachedInput, 0),
            (WireMeter::TokenCacheRead, 0),
            (WireMeter::TokenOutput, 50),
        ] {
            assert!(
                handle
                    .observe_usage_meter(meter, quantity, WireEvidenceSource::ProviderReported)
                    .unwrap()
            );
        }
        if let Some(count) = count {
            let mut observation = UsageComponentObservation::new(
                tool_identity,
                UsageProducerProfileV2::HostedImageTool,
            )
            .unwrap();
            observation.observe_execution();
            observation
                .observe_quantity(
                    IMAGE_OUTPUT_FINAL,
                    count,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .unwrap();
            for ordinal in 0..count {
                observation
                    .observe_image_result(
                        ImageResultIdentity::new("synthetic.tool", format!("image-{ordinal}"))
                            .unwrap(),
                        ImageResultClass::Final,
                        ImageResultSource::ProviderResponse,
                        None,
                        true,
                        false,
                    )
                    .unwrap();
            }
            observation.observe_terminal();
            assert!(handle.apply_native_usage_component(observation));
        }
        assert!(handle.record_timing(RequestEvidenceTimingFacts {
            upstream_request_sent_at: Some(1001),
            upstream_request_sent_after_ms: Some(0),
            ..Default::default()
        }));
        assert!(handle.record_upstream_outcome(UpstreamOutcome::Succeeded));
        assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
        handle
            .finish_success_async(ResponseVisibility::BodyStarted)
            .await;
        let captured = receive(&mut sink).await;
        let input = captured.terminal().input();
        assert_eq!(
            input
                .data
                .primary_usage_flags
                .known(1)
                .then_some(input.data.primary_input_tokens)
                .unwrap()
                .get(),
            0
        );
        assert_eq!(input.data.primary_output_tokens.get(), 50);
        assert_eq!(!input.tools.is_empty(), count.is_some());
        assert_eq!(
            input.tools.first().map(|t| &t.billing_json).is_some(),
            count.is_some()
        );
        if let Some(count) = count {
            assert_eq!(
                input.tools.first().unwrap().model_version_id.unwrap().get(),
                21
            );
            assert_eq!(input.tools[0].output_images.get(), count as i64);
            let tool = &input.tools[0].billing_json;
            assert_eq!(tool.images.len(), count as usize);
            for (ordinal, image) in tool.images.iter().enumerate() {
                assert_eq!(image.result_id, format!("14:synthetic.toolimage-{ordinal}"));
                assert!(image.downstream_materialized);
                assert!(image.price.is_none());
            }
        }
    }
    writer.flush().await;
    assert!(writer.close_and_drain().await.completed);
    assert_eq!(writer.snapshot().inserted, 0);
    db.runtime().close_and_drain().await;
}
