//! Native V24 calculator fixtures. Old frozen fixture modules remain unchanged.
pub use super::phase2_terminal::{seed, seed_tool, seed_with_pricing, sensitive};
use crate::{TestDatabase, terminal_v24::*};
use cyder_domain::{
    cost::{
        accounting::AccountingMode,
        rate_card::{ChargeTrigger, v2::PriceSelectorV2, v5::*},
        rating::{v22::*, v24::*},
    },
    fx::FxRatio,
    model::BillingScene,
    request_evidence::{v22::*, v24::*, *},
    usage::{v2::*, v24::*},
};
fn id(n: i64) -> FactIdV22 {
    FactIdV22::try_new(n).unwrap()
}
fn n(n: i64) -> NonnegativeV22 {
    NonnegativeV22::try_new(n).unwrap()
}
pub fn extend_observations(
    value: TerminalRequestInputV24,
    source: RequestSourceV23,
    request: TransformStatusV23,
    response: TransformStatusV23,
    diagnostic: Option<DiagnosticV24>,
) -> TerminalRequestInputV24 {
    let mut graph = value.terminal().input().clone();
    graph.record.request_source = source;
    graph.data.request_transform_status = request;
    graph.data.response_transform_status = response;
    graph.data.diagnostic_json = diagnostic;
    TerminalRequestInputV24::new(
        TerminalRecordV24::try_new(graph).unwrap(),
        value.rated().clone(),
        value.pricing().cloned().map(Box::new),
        Some(sensitive(value.terminal().input().record.record_id.get())),
    )
}
pub fn rated_input(
    mut graph: TerminalRecordInputV24,
    usage: NormalizedRequestUsageV24,
    context: Option<FrozenRequestPricingV24>,
) -> TerminalRequestInputV24 {
    let rated = rate_request_v24(usage, context.as_ref()).unwrap();
    let old = &graph.data;
    let mut data = rated.request_data(
        graph.record.record_id,
        old.first_response_body_after_ms,
        old.first_token_after_ms,
        old.detail_json.clone(),
    );
    data.request_transform_status = old.request_transform_status;
    data.response_transform_status = old.response_transform_status;
    data.diagnostic_json = old.diagnostic_json.clone();
    graph.data = data;
    graph.tools = rated.tool_rows(graph.record.record_id);
    TerminalRequestInputV24::new(
        TerminalRecordV24::try_new(graph).unwrap(),
        rated,
        context.map(Box::new),
        None,
    )
}
fn payload() -> ValidatedPricingPayloadV5 {
    ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV5 {
                        selector: PriceSelectorV2::RequestCount,
                        unit_price: UnitPriceV5::Flat { amount_picos: 10 },
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap()
}

fn tool_payload() -> ValidatedPricingPayloadV5 {
    ValidatedPricingPayloadV5::try_new(
        BillingScene::HostedImageTool,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV5 {
                        selector: PriceSelectorV2::Usage {
                            key: IMAGE_OUTPUT_FINAL,
                        },
                        unit_price: UnitPriceV5::Flat { amount_picos: 7 },
                        charge_trigger: None,
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap()
}

pub fn input(
    record: i64,
    mode: AccountingMode,
    adjustment: Option<(i64, u32)>,
) -> TerminalRequestInputV24 {
    input_calculator(record, mode, adjustment, 0, 0)
}
pub fn input_with_output(
    record: i64,
    mode: AccountingMode,
    adjustment: Option<(i64, u32)>,
    output: u64,
) -> TerminalRequestInputV24 {
    input_calculator(record, mode, adjustment, output, 0)
}
pub fn input_with_tool(record: i64) -> TerminalRequestInputV24 {
    input_calculator(record, AccountingMode::WalletAndCost, None, 0, 1)
}
pub fn input_with_tools(
    record: i64,
    mode: AccountingMode,
    count: usize,
) -> TerminalRequestInputV24 {
    input_calculator(record, mode, None, 0, count)
}
pub async fn seed_tools(db: &TestDatabase, count: usize) {
    if count == 0 {
        return;
    }
    seed_tool(db).await;
    for i in 1..count {
        let m = 20 + 10 * i;
        let v = m + 1;
        let p = 40 + 10 * i;
        let pv = p + 1;
        db.execute_transactional_fixture_batch(format!("INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES({m},1,{v},'native-tool-{i}',0,1,1); INSERT INTO model_version_capability(model_version_id,capability) VALUES({v},'HOSTED_IMAGE_TOOL'); INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES({v},{m},1,'native-tool-{i}','tool-upstream',TRUE,TRUE,1);  INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES({p},{m},'HOSTED_IMAGE_TOOL',{pv},0,1,1); INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES({pv},{p},{m},'WALLET_AND_COST',200,1)")).await.unwrap();
    }
}
fn input_calculator(
    record: i64,
    mode: AccountingMode,
    adjustment: Option<(i64, u32)>,
    output: u64,
    tool_count: usize,
) -> TerminalRequestInputV24 {
    let card =
        FrozenRateCardV5::try_new(id(101), MoneyCurrencyV22::Usd, payload(), 1, None, 100).unwrap();
    let owner = FrozenOwnerPricingV22::try_new(OwnerPricingDraftV22 {
        model_version_id: id(11),
        billing_profile_version_id: id(31),
        scene: BillingScene::Conversation,
        mode,
        card: Some(card),
        adjustment: adjustment.map(|(a, f)| FrozenAdjustmentV22::try_new(id(a), f).unwrap()),
        token_contract: TokenPriceContractV22::WireTotals,
        image_namespaces: ImageSpecNamespacesV22::default(),
        dispatch_issues: vec![],
    })
    .unwrap();
    let context = FrozenRequestPricingV24::try_new(
        100,
        owner,
        (0..tool_count)
            .map(|i| {
                (2 + i as u16, {
                    FrozenOwnerPricingV22::try_new(OwnerPricingDraftV22 {
                        model_version_id: id(21 + 10 * i as i64),
                        billing_profile_version_id: id(41 + 10 * i as i64),
                        scene: BillingScene::HostedImageTool,
                        mode: AccountingMode::WalletAndCost,
                        card: Some(
                            FrozenRateCardV5::try_new(
                                id(201),
                                MoneyCurrencyV22::Cny,
                                tool_payload(),
                                1,
                                None,
                                100,
                            )
                            .unwrap(),
                        ),
                        adjustment: None,
                        token_contract: TokenPriceContractV22::NativeDimensions,
                        image_namespaces: ImageSpecNamespacesV22::default(),
                        dispatch_issues: vec![],
                    })
                    .unwrap()
                })
            })
            .collect(),
        if mode.requires_wallet() || tool_count > 0 {
            Some(MoneyCurrencyV22::Usd)
        } else {
            None
        },
        FrozenRequestFxV22::try_new(id(500), FxRatio::try_new(7, 1).unwrap(), 1).unwrap(),
    )
    .unwrap();
    let usage = normalized_usage(output, tool_count);
    let rated = rate_request_v24(usage.clone(), Some(&context)).unwrap();
    let record_row = serde_json::from_value(serde_json::json!({"record_id":record.to_string(),"request_id":uuid::Uuid::from_u128(record as u128).hyphenated().to_string(),"user_id":"7","api_key_id":"50","api_key_credential_id":"52","model_id":"10","model_version_id":"11","provider_id":"1","provider_version_id":"2","provider_credential_id":"3","api_id":"chat_completions","requested_model_name":"native-terminal","operation":"CONVERSATION","downstream_protocol":"OPENAI","status":"SUCCESS","visibility":"headers_committed","upstream_outcome":"SUCCEEDED","actual_response_mode":"NON_STREAMING","upstream_http_status":200,"received_at":100,"persisted_at":110,"total_duration_ms":10,"request_source":"STANDARD","upstream_request_sent_after_ms":0})).unwrap();
    let detail = serde_json::from_value(serde_json::json!({"terminal_stage":"DOWNSTREAM_DELIVERY","upstream_request_sent_at":100,"actual_upstream_method":"POST","actual_upstream_url":"https://synthetic.invalid/chat","request_contract":"CHAT_COMPLETIONS","rules_version":6,"producer_profile":UsageProducerProfileV2::OpenAiConversation})).unwrap();
    let data = rated.request_data(id(record), Some(0), None, detail);
    let tools = rated.tool_rows(id(record));
    let artifact = RequestArtifactV24 {
        request_record_id: id(record),
        artifact_kind: ArtifactKindV4::DownstreamResponse,
        storage_backend: Some(ArtifactStorageBackendV4::Local),
        object_state: ArtifactObjectStateV4::Present,
        object_state_updated_at: 110,
        captured_at: 109,
        partial_reason: None,
        failure_code: None,
        content_type: ArtifactContentTypeV4::Json,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: Some(n(2)),
        stored_size_bytes: Some(n(2)),
        content_sha256: Some("a".repeat(64)),
        object_sha256: Some("b".repeat(64)),
    };
    TerminalRequestInputV24::new(
        TerminalRecordV24::try_new(TerminalRecordInputV24 {
            record: record_row,
            data,
            tools,
            artifacts: vec![artifact],
        })
        .unwrap(),
        rated,
        Some(Box::new(context)),
        Some(sensitive(record)),
    )
}

/// Actual producer observations for synthetic re-rating/reference probes.
pub fn normalized_usage(output: u64, tool_count: usize) -> NormalizedRequestUsageV24 {
    let identity = UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::Conversation,
        1,
        10,
        11,
        "native-terminal",
        "upstream",
    )
    .unwrap();
    let mut c =
        UsageComponentObservation::new(identity, UsageProducerProfileV2::OpenAiConversation)
            .unwrap();
    for key in [TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD] {
        c.observe_quantity(
            key,
            if key == TOKEN_OUTPUT_STANDARD {
                output
            } else {
                0
            },
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
    }
    c.observe_terminal();
    let mut observation = RequestUsageObservation::default();
    observation.add_component(c).unwrap();
    for i in 0..tool_count {
        let identity = UsageComponentIdentity::new(
            2 + i as u16,
            UsageComponentRole::HostedImageTool,
            BillingScene::HostedImageTool,
            1,
            20 + 10 * i as i64,
            21 + 10 * i as i64,
            "native-tool",
            "tool-upstream",
        )
        .unwrap();
        let mut c =
            UsageComponentObservation::new(identity, UsageProducerProfileV2::HostedImageTool)
                .unwrap();
        c.observe_quantity(
            IMAGE_OUTPUT_FINAL,
            1,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
        c.observe_image_result(
            ImageResultIdentity::new("owned-native-tool", "image-1").unwrap(),
            ImageResultClass::Final,
            ImageResultSource::ProviderResponse,
            None,
            true,
            true,
        )
        .unwrap();
        c.observe_execution();
        c.observe_terminal();
        observation.add_component(c).unwrap();
    }

    normalize_request_usage_v24(&observation.freeze(UsageFactFinality::Final).unwrap()).unwrap()
}

/// Rebuild synthetic producer observations from this fixture's ordinary token
/// disclosures when a test changes timing, identity or frozen pricing inputs.
/// This helper never reads or adapts a persisted terminal or saved JSON.
pub fn token_observations(value: &TerminalRequestInputV24) -> NormalizedRequestUsageV24 {
    assert!(value.rated().tools.is_empty());
    let r = &value.terminal().input().record;
    let summary = value.rated().primary.usage;
    let identity = UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::Conversation,
        r.provider_id.unwrap().get(),
        r.model_id.unwrap().get(),
        r.model_version_id.unwrap().get(),
        "synthetic-observed",
        "upstream",
    )
    .unwrap();
    let mut component = UsageComponentObservation::new_all_modality_token_totals(
        identity,
        UsageProducerProfileV2::OpenAiConversation,
    )
    .unwrap();
    for (key, index) in [
        (TOKEN_INPUT_TOTAL, 1),
        (TOKEN_INPUT_STANDARD, 3),
        (
            UsageQuantityKey {
                cache: UsageCache::Read,
                ..TOKEN_INPUT_STANDARD
            },
            4,
        ),
        (
            UsageQuantityKey {
                cache: UsageCache::Write,
                ..TOKEN_INPUT_STANDARD
            },
            5,
        ),
        (TOKEN_OUTPUT_STANDARD, 2),
    ] {
        if summary.flags.known(index) {
            component
                .observe_quantity(
                    UsageQuantityKey {
                        modality: UsageModality::All,
                        ..key
                    },
                    summary.values[index].get() as u64,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .unwrap();
        }
    }
    component.observe_terminal();
    let mut observation = RequestUsageObservation::default();
    observation.add_component(component).unwrap();
    normalize_request_usage_v24(&observation.freeze(UsageFactFinality::Final).unwrap()).unwrap()
}

pub fn input_with_repeated_tool_units(record: i64, count: usize) -> TerminalRequestInputV24 {
    assert!((1..=4096).contains(&count), "bounded native test units");
    // Independent copies of one actual calculated unit; no historical terminal adapter.
    let base = input_with_tool(record);
    let mut rated = base.rated().clone();
    let unit = rated.tools[0].clone();
    rated.tools = (0..count)
        .map(|ordinal| {
            let mut t = unit.clone();
            t.tool_ordinal = ordinal as u32;
            t
        })
        .collect();
    for fx in &mut rated.fx {
        let uses = std::mem::take(&mut fx.uses);
        fx.uses = uses
            .into_iter()
            .flat_map(|u| {
                if u.tool_ordinal.is_some() {
                    (0..count)
                        .map(|ordinal| FxOwnerUseV24 {
                            tool_ordinal: Some(ordinal as u32),
                            usage: u.usage,
                        })
                        .collect::<Vec<_>>()
                } else {
                    vec![u]
                }
            })
            .collect();
    }
    rated.cost_debit_picos = Some(
        -(rated.primary.money.wallet_amount_picos.get()
            + count as i64 * unit.owner.money.wallet_amount_picos.get()),
    );
    let mut graph = base.terminal().input().clone();
    graph.data = rated.request_data(
        graph.record.record_id,
        Some(0),
        None,
        graph.data.detail_json.clone(),
    );
    graph.tools = rated.tool_rows(graph.record.record_id);
    TerminalRequestInputV24::new(
        TerminalRecordV24::try_new(graph).unwrap(),
        rated,
        base.pricing().cloned().map(Box::new),
        None,
    )
}
