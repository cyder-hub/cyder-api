fn assert_generation_downstream_usage_projection(
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    is_stream: bool,
    body: &[u8],
    cell_name: &str,
) {
    let non_stream = (!is_stream).then(|| {
        serde_json::from_slice::<Value>(body)
            .expect("usage matrix non-stream response should be JSON")
    });
    let stream_events = if is_stream {
        parse_downstream_events(downstream_protocol, body)
    } else {
        Vec::new()
    };

    match downstream_protocol {
        DownstreamProtocol::Openai => {
            let usage = non_stream
                .as_ref()
                .and_then(|value| value.get("usage"))
                .or_else(|| {
                    stream_events
                        .iter()
                        .find_map(|event| event.data.get("usage"))
                })
                .expect("OpenAI projection must expose exact representable usage");
            let (input, output, total, cached, reasoning) = match upstream_protocol {
                UpstreamProtocol::Openai => (11, 7, 18, None, None),
                UpstreamProtocol::Responses => (11, 7, 18, Some(3), Some(2)),
                UpstreamProtocol::Anthropic => (16, 7, 23, Some(3), None),
                UpstreamProtocol::Gemini => (12, 9, 21, Some(3), Some(2)),
            };
            assert_projected_number(usage, "/prompt_tokens", Some(input), cell_name);
            assert_projected_number(usage, "/completion_tokens", Some(output), cell_name);
            assert_projected_number(usage, "/total_tokens", Some(total), cell_name);
            assert_projected_number(
                usage,
                "/prompt_tokens_details/cached_tokens",
                cached,
                cell_name,
            );
            assert_projected_number(
                usage,
                "/completion_tokens_details/reasoning_tokens",
                reasoning,
                cell_name,
            );
        }
        DownstreamProtocol::Responses => {
            let usage = non_stream
                .as_ref()
                .and_then(|value| value.get("usage"))
                .or_else(|| {
                    stream_events.iter().find_map(|event| {
                        event
                            .data
                            .pointer("/response/usage")
                            .filter(|value| value.is_object())
                    })
                })
                .unwrap_or_else(|| {
                    panic!("{cell_name}: Responses projection must expose exact usage")
                });
            let (input, output, total, cached, reasoning) = match upstream_protocol {
                UpstreamProtocol::Openai => (11, 7, 18, None, None),
                UpstreamProtocol::Responses => (11, 7, 18, Some(3), Some(2)),
                UpstreamProtocol::Anthropic => (16, 7, 23, Some(3), None),
                UpstreamProtocol::Gemini => (12, 9, 21, Some(3), Some(2)),
            };
            assert_projected_number(usage, "/input_tokens", Some(input), cell_name);
            assert_projected_number(usage, "/output_tokens", Some(output), cell_name);
            assert_projected_number(usage, "/total_tokens", Some(total), cell_name);
            assert_projected_number(
                usage,
                "/input_tokens_details/cached_tokens",
                cached,
                cell_name,
            );
            assert_projected_number(
                usage,
                "/output_tokens_details/reasoning_tokens",
                reasoning,
                cell_name,
            );
        }
        DownstreamProtocol::Anthropic => {
            if upstream_protocol == UpstreamProtocol::Anthropic {
                if let Some(value) = non_stream.as_ref() {
                    let usage = value
                        .get("usage")
                        .expect("native Anthropic response must retain usage");
                    for (pointer, expected) in [
                        ("/input_tokens", 11),
                        ("/cache_creation_input_tokens", 2),
                        ("/cache_read_input_tokens", 3),
                        ("/output_tokens", 7),
                    ] {
                        assert_projected_number(usage, pointer, Some(expected), cell_name);
                    }
                } else {
                    let start = stream_events
                        .iter()
                        .find_map(|event| event.data.pointer("/message/usage"))
                        .expect("native Anthropic message_start must retain input usage");
                    for (pointer, expected) in [
                        ("/input_tokens", 11),
                        ("/cache_creation_input_tokens", 2),
                        ("/cache_read_input_tokens", 3),
                        ("/output_tokens", 0),
                    ] {
                        assert_projected_number(start, pointer, Some(expected), cell_name);
                    }
                    let delta = stream_events
                        .iter()
                        .find_map(|event| event.data.get("usage"))
                        .expect("native Anthropic message_delta must retain output usage");
                    assert_projected_number(delta, "/output_tokens", Some(7), cell_name);
                }
            } else {
                assert!(
                    non_stream
                        .as_ref()
                        .is_none_or(|value| value.get("usage").is_none())
                        && stream_events.iter().all(|event| {
                            event.data.get("usage").is_none()
                                && event.data.pointer("/message/usage").is_none()
                        }),
                    "{cell_name}: inexact Anthropic cross-wire usage must be omitted",
                );
            }
        }
        DownstreamProtocol::Gemini => {
            let usage = non_stream
                .as_ref()
                .and_then(|value| value.get("usageMetadata"))
                .or_else(|| {
                    stream_events
                        .iter()
                        .find_map(|event| event.data.get("usageMetadata"))
                });
            match upstream_protocol {
                UpstreamProtocol::Responses => {
                    let usage = usage.expect("Responses usage can project exactly to Gemini");
                    for (pointer, expected) in [
                        ("/promptTokenCount", 11),
                        ("/cachedContentTokenCount", 3),
                        ("/candidatesTokenCount", 5),
                        ("/thoughtsTokenCount", 2),
                        ("/totalTokenCount", 18),
                    ] {
                        assert_projected_number(usage, pointer, Some(expected), cell_name);
                    }
                }
                UpstreamProtocol::Gemini => {
                    let usage = usage.expect("native Gemini response must retain usageMetadata");
                    for (pointer, expected) in [
                        ("/promptTokenCount", 11),
                        ("/toolUsePromptTokenCount", 1),
                        ("/cachedContentTokenCount", 3),
                        ("/candidatesTokenCount", 7),
                        ("/thoughtsTokenCount", 2),
                        ("/totalTokenCount", 21),
                    ] {
                        assert_projected_number(usage, pointer, Some(expected), cell_name);
                    }
                }
                UpstreamProtocol::Openai | UpstreamProtocol::Anthropic => {
                    assert!(
                        usage.is_none(),
                        "{cell_name}: inexact Gemini cross-wire usage must be omitted",
                    );
                }
            }
        }
    }
}

async fn configure_metered_ready_router(
    router: &RouterFixture,
) -> cyder_database::credit_account::CreditAccountSnapshot {
    configure_metered_ready_router_with_rate_currency(router, "USD").await
}

async fn configure_metered_ready_router_with_rate_currency(
    router: &RouterFixture,
    rate_currency: &str,
) -> cyder_database::credit_account::CreditAccountSnapshot {
    configure_metered_ready_router_with_fixtures(router, rate_currency, "USD", "CNY").await
}

async fn configure_metered_ready_router_with_fixtures(
    router: &RouterFixture,
    rate_currency: &str,
    fx_base_currency: &str,
    fx_quote_currency: &str,
) -> cyder_database::credit_account::CreditAccountSnapshot {
    configure_metered_ready_router_with_request_price(
        router, rate_currency, fx_base_currency, fx_quote_currency, None,
    ).await
}

async fn configure_metered_ready_router_with_request_price(
    router: &RouterFixture,
    rate_currency: &str,
    fx_base_currency: &str,
    fx_quote_currency: &str,
    request_price_picos: Option<i64>,
) -> cyder_database::credit_account::CreditAccountSnapshot {
    configure_metered_ready_router_with_image_price(router, rate_currency, fx_base_currency, fx_quote_currency, request_price_picos, None).await
}

async fn configure_metered_ready_router_with_image_price(
    router: &RouterFixture,
    rate_currency: &str,
    fx_base_currency: &str,
    fx_quote_currency: &str,
    request_price_picos: Option<i64>,
    image_price_picos: Option<i64>,
) -> cyder_database::credit_account::CreditAccountSnapshot {
    let account = CreditAccountRepository::load_by_api_key(
        &router.app_state.database(),
        router.downstream_api_key_id,
    )
    .await
    .expect("direct metered CreditAccount should load")
    .expect("direct metered CreditAccount should exist");
    router
        .app_state
        .admin()
        .credit_account
        .adjust(
            account.id,
            uuid::Uuid::new_v4(),
            CreditAdjustmentOperation::Add,
            ManagerAmountMicros::try_new(1_000_000).unwrap(),
            "direct metered settlement credit".to_string(),
        )
        .await
        .expect("direct metered credit should be added");
    router
        .app_state
        .admin()
        .fx_rate
        .record_manual(RecordManualFxRateCommand {
            operation_id: uuid::Uuid::new_v4(),
            base_currency: CurrencyCode::parse(fx_base_currency).unwrap(),
            quote_currency: CurrencyCode::parse(fx_quote_currency).unwrap(),
            rate_picos: 7_000_000_000_000,
            reason: "direct metered settlement FX fixture".to_string(),
        })
        .await
        .expect("direct metered FX should publish");
    let card = router
        .app_state
        .admin()
        .rate_card
        .create(CreateRateCardInput {
            name: format!("direct-metered-{}", router.model_id),
            description: Some("direct metered settlement fixture".to_string()),
            model_kind: ModelKind::Chat,
            currency_code: rate_currency.to_string(),
        })
        .await
        .expect("direct metered Rate Card Root should create");
    let card = router
        .app_state
        .admin()
        .rate_card
        .create_version_effective_now_for_test(
            card.summary.id,
            card.summary.revision,
            PRICING_SCHEMA_VERSION,
            PricingPayloadV1 {
                standard: Some(PriceProfileV1 {
                    base: PriceBandV1 {
                        min_total_input_tokens: 0,
                        items: [
                            UsageMeter::TokenUncachedInput,
                            UsageMeter::TokenOutput,
                            UsageMeter::TokenCacheWrite,
                            UsageMeter::TokenCacheRead,
                        ]
                        .into_iter()
                        .map(|meter| PriceItemV1 {
                            meter,
                            amount_picos: 1_000_000_000_000,
                            pricing_quantity: 1,
                            charge_trigger: None,
                        })
                        .chain(request_price_picos.map(|amount_picos| PriceItemV1 {
                            meter: UsageMeter::RequestCount,
                            amount_picos,
                            pricing_quantity: 1,
                            charge_trigger: Some(cyder_domain::cost::rate_card::ChargeTrigger::UpstreamSuccess),
                        }))
                        .chain(image_price_picos.map(|amount_picos| PriceItemV1 {
                            meter: UsageMeter::ImageInputCount,
                            amount_picos,
                            pricing_quantity: 1,
                            charge_trigger: None,
                        }))
                        .collect(),
                    },
                    tiers: Vec::new(),
                }),
                scheduled: None,
            },
        )
        .await
        .expect("direct metered Rate Card Version should create");
    assert!(
        card.summary.current_version.is_some(),
        "direct metered fixture must publish a current Rate Card Version"
    );
    let model = cyder_database::model::ModelVersionedRepository::get(
        &router.app_state.database(),
        router.model_id,
    )
    .await
    .expect("direct metered Model should load");
    let mutation = router
        .app_state
        .admin()
        .model
        .update_rate_card_governance(
            router.model_id,
            model.root.revision,
            cyder_domain::enums::BillingMode::Metered,
            Some(card.summary.id),
        )
        .await
        .expect("direct metered Rate Card should bind");
    assert!(
        mutation.warnings.is_empty(),
        "direct metered fixture must be ready before it returns: {:?}",
        mutation.warnings
    );
    assert!(
        mutation
            .rate_card
            .as_ref()
            .and_then(|summary| summary.current_version.as_ref())
            .is_some(),
        "direct metered fixture binding must expose a current Rate Card Version"
    );
    CreditAccountRepository::load(&router.app_state.database(), account.id)
        .await
        .unwrap()
        .unwrap()
}

async fn assert_usd_evidence_for_terminal(
    router: &RouterFixture,
    record: &cyder_database::request_record::RequestRecordRow,
) -> cyder_database::request_record::RequestUsdEvidence {
    let evidence = RequestRecordRepository::get_usd_evidence_by_request_id(
        &router.app_state.database(),
        &record.request_id,
    )
    .await
    .expect("terminal request should expose USD evidence");
    let initial = evidence
        .initial_payload
        .as_ref()
        .expect("terminal request should persist its USD initial payload");
    if let Some(fact) = evidence.fact.as_ref() {
        assert_eq!(fact.request_record_id, initial.request_record_id);
        assert_eq!(fact.fact.source(), initial.payload.source());
        assert_eq!(fact.fact.fx().source_currency(), initial.payload.source().currency().unwrap());
        assert!(initial.payload.valuation().available().is_some());
    }
    evidence
}

async fn assert_metered_terminal_settlement_applied(
    router: &RouterFixture,
    record: &cyder_database::request_record::RequestRecordRow,
    before: &cyder_database::credit_account::CreditAccountSnapshot,
) {
    let _ = assert_usd_evidence_for_terminal(router, record).await;
    let settlement = CreditAccountRepository::load_settlement_by_request(
        &router.app_state.database(),
        record.internal_record_id(),
    )
    .await
    .expect("terminal metered CreditSettlement should load")
    .expect("every dispatched metered terminal should have one CreditSettlement");
    assert_eq!(settlement.credit_account_id, before.id);
    let is_unsettled = settlement.status
        == cyder_domain::enums::CreditSettlementStatus::Unsettled;
    assert_eq!(settlement.converted_amount_picos.is_none(), is_unsettled);
    assert_eq!(settlement.failure_reason.is_some(), is_unsettled);
    let converted = settlement.converted_amount_picos.unwrap_or_default();

    let after = CreditAccountRepository::load(&router.app_state.database(), before.id)
        .await
        .expect("terminal metered CreditAccount should load")
        .expect("terminal metered CreditAccount should exist");
    assert_eq!(after.projection.revision, before.projection.revision + 1);
    assert_eq!(
        after.projection.available_amount_picos,
        before.projection.available_amount_picos - converted,
    );
    assert_eq!(
        after.projection.consumed_amount_picos,
        before.projection.consumed_amount_picos + converted,
    );
    assert_eq!(
        after.projection.unknown_exposure_count,
        before.projection.unknown_exposure_count
            + u64::from(
                settlement.status != cyder_domain::enums::CreditSettlementStatus::Settled,
            ),
    );

    let deadline = Instant::now() + WAIT_TIMEOUT;
    loop {
        let runtime = router
            .app_state
            .credit_runtime()
            .snapshot(before.id)
            .await
            .expect("terminal metered runtime snapshot should load")
            .expect("terminal metered runtime snapshot should exist");
        if runtime.facts.revision.projection == after.projection.revision
            && runtime.in_flight_count == 0
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "committed projection must publish before the terminal credit lease is released",
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn assert_openai_compatible_terminal_choice_usage(
    case_name: &'static str,
    terminal_data: Value,
    expected_uncached_input: i64,
    expected_output: i64,
    expected_reasoning: i64,
) {
    let (_, mut fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI direct execution fixture");
    fixture.channel_type = ChannelType::OpenaiCompatible;
    fixture
        .stream
        .upstream_events
        .retain(|event| event.data.get("usage").is_none());
    let terminal_event = fixture
        .stream
        .upstream_events
        .iter_mut()
        .find(|event| {
            event
                .data
                .pointer("/choices/0/finish_reason")
                .and_then(Value::as_str)
                == Some("stop")
        })
        .expect("OpenAI stream fixture terminal choice event");
    let expected_total = terminal_data["usage"]["total_tokens"]
        .as_i64()
        .expect("terminal Usage total_tokens");
    terminal_event.data = terminal_data;

    run_case(case_name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Sse {
            events: fixture.stream.upstream_events.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let response = router
            .send(&fixture, true, &fixture.stream.downstream_request)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("OpenAI-compatible stream should complete");
        let response_events = parse_downstream_events(fixture.protocol, &response_body);
        assert!(
            response_events
                .iter()
                .any(|event| event.data["usage"]["total_tokens"] == expected_total),
            "the terminal Usage frame must remain visible downstream",
        );

        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(
            log.target
                .as_ref()
                .and_then(|target| target.channel_api.as_ref())
                .map(|api| api.identity.api().channel_type),
            Some(ChannelType::OpenaiCompatible)
        );
        let usage_fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            log.internal_record_id(),
        )
        .await
        .expect("OpenAI-compatible stream UsageFact should load")
        .expect("terminal choice Usage must produce a UsageFact");
        assert_eq!(
            usage_fact.meters().get(UsageMeter::TokenUncachedInput),
            UsageValue::known(expected_uncached_input, UsageEvidenceSource::DerivedExact).unwrap(),
        );
        assert_eq!(
            usage_fact.meters().get(UsageMeter::TokenCacheRead),
            UsageValue::known(0, UsageEvidenceSource::ProviderReported).unwrap(),
        );
        assert_eq!(
            usage_fact.meters().get(UsageMeter::TokenOutput),
            UsageValue::known(expected_output, UsageEvidenceSource::ProviderReported).unwrap(),
        );
        assert_eq!(
            usage_fact.details().get(UsageDetail::ReasoningOutputTokens),
            UsageValue::known(expected_reasoning, UsageEvidenceSource::ProviderReported).unwrap(),
        );
        assert_initial_cost_evidence(
            &router.app_state,
            &log,
            RatingStatus::NotBillable,
            case_name,
        )
        .await;
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[derive(Clone, Copy, Debug)]
enum ResponsesAdvancedCellCapability {
    Tools,
    Reasoning,
    Multimodal,
    StructuredOutput,
}

fn advanced_responses_cell_request(
    fixture: &DirectExecutionFixture,
    capability: ResponsesAdvancedCellCapability,
) -> Value {
    let mut request = fixture.request.downstream.clone();
    match (fixture.protocol, capability) {
        (DownstreamProtocol::Openai, ResponsesAdvancedCellCapability::Tools) => {
            request["messages"] = json!([
                {"role":"assistant","content":null,"tool_calls":[{
                    "id":"call_lookup","type":"function",
                    "function":{"name":"lookup","arguments":"{\"city\":\"Paris\"}"}
                }]},
                {"role":"tool","tool_call_id":"call_lookup","content":"{\"ok\":true}"}
            ]);
            request["tools"] = json!([{"type":"function","function":{
                "name":"lookup","parameters":{"type":"object"},"strict":true
            }}]);
            request["tool_choice"] = json!({"type":"function","function":{"name":"lookup"}});
            request["parallel_tool_calls"] = json!(false);
        }
        (DownstreamProtocol::Responses, ResponsesAdvancedCellCapability::Tools) => {
            request["input"] = json!([
                {"type":"function_call","call_id":"call_lookup","name":"lookup","arguments":"{\"city\":\"Paris\"}"},
                {"type":"function_call_output","call_id":"call_lookup","output":"{\"ok\":true}"}
            ]);
            request["tools"] = json!([{
                "type":"function","name":"lookup","parameters":{"type":"object"},"strict":true
            }]);
            request["tool_choice"] = json!({"type":"function","name":"lookup"});
            request["parallel_tool_calls"] = json!(false);
        }
        (DownstreamProtocol::Anthropic, ResponsesAdvancedCellCapability::Tools) => {
            request["messages"] = json!([
                {"role":"assistant","content":[{"type":"tool_use","id":"call_lookup","name":"lookup","input":{"city":"Paris"}}]},
                {"role":"user","content":[{"type":"tool_result","tool_use_id":"call_lookup","content":{"ok":true}}]}
            ]);
            request["tools"] = json!([{
                "name":"lookup","input_schema":{"type":"object"}
            }]);
            request["tool_choice"] =
                json!({"type":"tool","name":"lookup","disable_parallel_tool_use":true});
        }
        (DownstreamProtocol::Gemini, ResponsesAdvancedCellCapability::Tools) => {
            request["contents"] = json!([
                {"role":"model","parts":[{"functionCall":{"name":"lookup","args":{"city":"Paris"}}}]},
                {"role":"user","parts":[{"functionResponse":{"name":"lookup","response":{"ok":true}}}]}
            ]);
            request["tools"] = json!([{"functionDeclarations":[{
                "name":"lookup","parameters":{"type":"object"}
            }]}]);
            request["toolConfig"] = json!({"functionCallingConfig":{
                "mode":"ANY","allowedFunctionNames":["lookup"]
            }});
        }
        (DownstreamProtocol::Openai, ResponsesAdvancedCellCapability::Reasoning) => {
            request["reasoning_effort"] = json!("medium");
        }
        (DownstreamProtocol::Responses, ResponsesAdvancedCellCapability::Reasoning) => {
            request["reasoning"] = json!({"effort":"xhigh","summary":"detailed"});
        }
        (DownstreamProtocol::Anthropic, ResponsesAdvancedCellCapability::Reasoning) => {
            request["thinking"] = json!({"type":"adaptive"});
            request["output_config"] = json!({"effort":"high"});
        }
        (DownstreamProtocol::Gemini, ResponsesAdvancedCellCapability::Reasoning) => {
            request["generationConfig"]["thinkingConfig"] =
                json!({"thinkingLevel":"low","includeThoughts":true});
        }
        (DownstreamProtocol::Openai, ResponsesAdvancedCellCapability::Multimodal) => {
            request["messages"] = json!([{"role":"user","content":[
                {"type":"image_url","image_url":{"url":"https://example.com/image.png","detail":"high"}},
                {"type":"file","file":{"filename":"report.pdf","file_data":"JVBERi0="}}
            ]}]);
        }
        (DownstreamProtocol::Responses, ResponsesAdvancedCellCapability::Multimodal) => {
            request["input"] = json!([{"role":"user","content":[
                {"type":"input_image","image_url":"data:image/png;base64,ZmFrZQ==","detail":"high"},
                {"type":"input_file","filename":"report.pdf","file_data":"JVBERi0="}
            ]}]);
        }
        (DownstreamProtocol::Anthropic, ResponsesAdvancedCellCapability::Multimodal) => {
            request["messages"] = json!([{"role":"user","content":[
                {"type":"image","source":{"type":"base64","media_type":"image/png","data":"ZmFrZQ=="}},
                {"type":"document","source":{"type":"base64","media_type":"application/pdf","data":"JVBERi0="},"title":"report.pdf"}
            ]}]);
        }
        (DownstreamProtocol::Gemini, ResponsesAdvancedCellCapability::Multimodal) => {
            request["contents"] = json!([{"role":"user","parts":[
                {"inlineData":{"mimeType":"image/png","data":"ZmFrZQ==","displayName":"preview.png"}},
                {"inlineData":{"mimeType":"application/pdf","data":"JVBERi0=","displayName":"report.pdf"}}
            ]}]);
        }
        (DownstreamProtocol::Openai, ResponsesAdvancedCellCapability::StructuredOutput) => {
            request["response_format"] = json!({"type":"json_schema","json_schema":{
                "name":"answer_contract","description":"An answer","strict":true,
                "schema":{"type":"object","properties":{"answer":{"type":"string","minLength":2}}}
            }});
        }
        (DownstreamProtocol::Responses, ResponsesAdvancedCellCapability::StructuredOutput) => {
            request["text"] = json!({"format":{
                "type":"json_schema","name":"answer_contract","description":"An answer","strict":true,
                "schema":{"type":"object","properties":{"answer":{"type":"string","minLength":2}}}
            }});
        }
        (DownstreamProtocol::Anthropic, ResponsesAdvancedCellCapability::StructuredOutput) => {
            request["output_config"] = json!({"format":{
                "type":"json_schema","schema":{"type":"object","properties":{"answer":{"type":"string","minLength":2}}}
            }});
        }
        (DownstreamProtocol::Gemini, ResponsesAdvancedCellCapability::StructuredOutput) => {
            request["generationConfig"] = json!({"responseFormat":{"text":{
                "mimeType":"application/json","schema":{"type":"object","propertyOrdering":["answer"],
                    "properties":{"answer":{"type":"string","minLength":2}}}
            }}});
        }
    }
    request
}

fn assert_responses_advanced_cell(
    test_name: &'static str,
    protocol: DownstreamProtocol,
    capability: ResponsesAdvancedCellCapability,
    expects_controlled_loss: bool,
) {
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == protocol)
        .expect("Responses target fixture for protocol");

    run_case(test_name, move |context| async move {
        let upstream = TestUpstream::spawn_json(
            StatusCode::OK,
            responses_target_golden().non_stream_response,
        )
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let request = advanced_responses_cell_request(&fixture, capability);

        let transformed = cyder_transform::transform_request_data(
            router.app_state.transform_context(),
            request.clone(),
            protocol,
            UpstreamProtocol::Responses,
            false,
        )
        .expect("advanced cell transform must be sendable");
        let controlled_facts = transformed
            .summary
            .facts
            .iter()
            .filter(|fact| {
                matches!(
                    fact.outcome,
                    TransformOutcomeKind::ControlledLossMinor
                        | TransformOutcomeKind::ControlledLossMajor
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            !controlled_facts.is_empty(),
            expects_controlled_loss,
            "{protocol:?}/{capability:?}"
        );
        assert!(
            controlled_facts
                .iter()
                .all(|fact| fact.safe_summary.is_none()),
            "{protocol:?}/{capability:?}: diagnostics must be payload-free"
        );

        let response = router.send(&fixture, false, &request).await;
        if response.status() != StatusCode::OK {
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
            panic!("{protocol:?}/{capability:?}: HTTP {status}: {}", String::from_utf8_lossy(&body));
        }
        assert_no_public_transform_diagnostics(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("advanced response should complete");
        let captured = upstream.requests().await;
        assert_eq!(captured.len(), 1, "one direct Responses call");
        assert_eq!(captured[0].path, "/v1/responses");
        let body: Value = serde_json::from_slice(&captured[0].body).expect("Responses JSON");
        assert_eq!(body["store"], false);
        match capability {
            ResponsesAdvancedCellCapability::Tools => {
                assert_eq!(body["tools"][0]["type"], "function");
                assert!(
                    body["input"]
                        .as_array()
                        .is_some_and(|items| items.iter().any(|item| {
                            item["type"] == "function_call"
                                || item["type"] == "function_call_output"
                        }))
                );
            }
            ResponsesAdvancedCellCapability::Reasoning => {
                assert!(body["reasoning"]["effort"].is_string());
            }
            ResponsesAdvancedCellCapability::Multimodal => {
                let serialized = body["input"].to_string();
                assert!(serialized.contains("input_image"));
                assert!(serialized.contains("input_file"));
            }
            ResponsesAdvancedCellCapability::StructuredOutput => {
                assert_eq!(body["text"]["format"]["type"], "json_schema");
                assert!(body["text"]["format"]["name"].is_string());
            }
        }
        router.wait_for_record(RequestRecordStatus::Success).await;
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

macro_rules! responses_advanced_cell_test {
    ($name:ident, $protocol:expr, $capability:expr, $loss:expr) => {
        #[test]
        fn $name() {
            assert_responses_advanced_cell(stringify!($name), $protocol, $capability, $loss);
        }
    };
}

responses_advanced_cell_test!(
    openai_to_responses_tools_cell_is_full,
    DownstreamProtocol::Openai,
    ResponsesAdvancedCellCapability::Tools,
    false
);
responses_advanced_cell_test!(
    responses_to_responses_tools_cell_is_full,
    DownstreamProtocol::Responses,
    ResponsesAdvancedCellCapability::Tools,
    false
);
responses_advanced_cell_test!(
    anthropic_to_responses_tools_cell_is_full,
    DownstreamProtocol::Anthropic,
    ResponsesAdvancedCellCapability::Tools,
    false
);
responses_advanced_cell_test!(
    gemini_to_responses_tools_cell_has_typed_controlled_loss,
    DownstreamProtocol::Gemini,
    ResponsesAdvancedCellCapability::Tools,
    true
);
responses_advanced_cell_test!(
    openai_to_responses_reasoning_cell_has_typed_controlled_loss,
    DownstreamProtocol::Openai,
    ResponsesAdvancedCellCapability::Reasoning,
    true
);
responses_advanced_cell_test!(
    responses_to_responses_reasoning_cell_is_full,
    DownstreamProtocol::Responses,
    ResponsesAdvancedCellCapability::Reasoning,
    false
);
responses_advanced_cell_test!(
    anthropic_to_responses_reasoning_cell_has_typed_controlled_loss,
    DownstreamProtocol::Anthropic,
    ResponsesAdvancedCellCapability::Reasoning,
    true
);
responses_advanced_cell_test!(
    gemini_to_responses_reasoning_cell_has_typed_controlled_loss,
    DownstreamProtocol::Gemini,
    ResponsesAdvancedCellCapability::Reasoning,
    true
);
responses_advanced_cell_test!(
    openai_to_responses_multimodal_cell_is_full,
    DownstreamProtocol::Openai,
    ResponsesAdvancedCellCapability::Multimodal,
    false
);
responses_advanced_cell_test!(
    responses_to_responses_multimodal_cell_is_full,
    DownstreamProtocol::Responses,
    ResponsesAdvancedCellCapability::Multimodal,
    false
);
responses_advanced_cell_test!(
    anthropic_to_responses_multimodal_cell_is_full,
    DownstreamProtocol::Anthropic,
    ResponsesAdvancedCellCapability::Multimodal,
    false
);
responses_advanced_cell_test!(
    gemini_to_responses_multimodal_cell_has_typed_controlled_loss,
    DownstreamProtocol::Gemini,
    ResponsesAdvancedCellCapability::Multimodal,
    true
);
responses_advanced_cell_test!(
    openai_to_responses_structured_output_cell_is_full,
    DownstreamProtocol::Openai,
    ResponsesAdvancedCellCapability::StructuredOutput,
    false
);
responses_advanced_cell_test!(
    responses_to_responses_structured_output_cell_is_full,
    DownstreamProtocol::Responses,
    ResponsesAdvancedCellCapability::StructuredOutput,
    false
);
responses_advanced_cell_test!(
    anthropic_to_responses_structured_output_cell_has_typed_controlled_loss,
    DownstreamProtocol::Anthropic,
    ResponsesAdvancedCellCapability::StructuredOutput,
    true
);
responses_advanced_cell_test!(
    gemini_to_responses_structured_output_cell_has_typed_controlled_loss,
    DownstreamProtocol::Gemini,
    ResponsesAdvancedCellCapability::StructuredOutput,
    true
);
