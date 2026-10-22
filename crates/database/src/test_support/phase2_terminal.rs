//! Shared owned Current29 fixtures for native Store and Writer tests.
use crate::{
    TestDatabase, catalog_v2::rate_card_json::v5::RateCardPricingRepositoryV5 as Cards,
    terminal_v22::*,
};
use cyder_domain::{
    cost::{
        accounting::AccountingMode,
        rate_card::{ChargeTrigger, CurrencyCode, v2::PriceSelectorV2, v5::*},
        rating::v22::*,
    },
    fx::FxRatio,
    model::BillingScene,
    request_evidence::{v22::*, *},
    usage::{v2::*, v22::*},
};
fn id(n: i64) -> FactIdV22 {
    FactIdV22::try_new(n).unwrap()
}
fn amount(n: Option<i64>) -> Option<NonnegativeV22> {
    n.map(|n| NonnegativeV22::try_new(n).unwrap())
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
pub async fn seed(db: &TestDatabase, mode: AccountingMode, wallet: bool) {
    seed_with_pricing(db, mode, wallet, payload()).await;
}
pub async fn seed_with_pricing(
    db: &TestDatabase,
    mode: AccountingMode,
    wallet: bool,
    p: ValidatedPricingPayloadV5,
) {
    Cards::insert_with_initial_version(
        db,
        RateCardAggregateV5 {
            root: RateCardRootV5 {
                id: 100,
                name_key: "native terminal".into(),
                name: "Native terminal".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                revision: 0,
                archived_at: None,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersionV5 {
                id: 101,
                rate_card_id: 100,
                effective_from: 1,
                pricing_schema_version: 5,
                pricing_payload: p.canonical().into(),
                schedule_id: None,
                payload_hash: p.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            }],
        },
        1,
    )
    .await
    .unwrap();
    let secret = if db.database_url().starts_with("postgres") {
        "decode('01','hex'),decode('02','hex')"
    } else {
        "X'01',X'02'"
    };
    let mode = serde_json::to_value(mode)
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned();
    db.execute_transactional_fixture_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(7,'native-terminal','Native terminal',TRUE,0,1,1,'user',NULL,'00000000-0000-4000-8000-000000000001',0);
 INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(50,7,'native-terminal',TRUE,0,1,1);
 INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(52,50,'{}','synthetic-key',1);
 INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES(1,2,'native-terminal','Native terminal',0,1,1);
 INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(2,1,TRUE,'QUEUE',1,'DEEPSEEK',2,'{{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}}}');
 INSERT INTO provider_credential(id,provider_id,credential_form,key_mask,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,revision) VALUES(3,1,'API_KEY','synthetic-provider',{secret},1,'fixture-fingerprint','fixture-hmac',TRUE,1,1,1);
 INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(10,1,11,'native-terminal',0,1,1);
 INSERT INTO model_version_capability(model_version_id,capability) VALUES(11,'CONVERSATION');
 INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(11,10,1,'native-terminal','upstream',TRUE,TRUE,1);
 INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES(30,10,'CONVERSATION',31,0,1,1);
 INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(31,30,10,'{mode}',100,1);
 INSERT INTO fx_rate_fact VALUES(500,'USD','CNY',7,1,'MANUAL',NULL,NULL,1);", "a".repeat(64))).await.unwrap();
    if wallet {
        db.execute_batch("INSERT INTO credit_account VALUES(7,'USD',5,0,0,0,1); INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES(501,7,'OPENING_GRANT',5,1)").await.unwrap();
    }
}
pub fn input(
    record: i64,
    mode: AccountingMode,
    adjustment: Option<(i64, u32)>,
) -> TerminalRequestInputV22 {
    input_with_output(record, mode, adjustment, 0)
}
pub fn input_with_output(
    record: i64,
    mode: AccountingMode,
    adjustment: Option<(i64, u32)>,
    output: u64,
) -> TerminalRequestInputV22 {
    input_calculator(record, mode, adjustment, output, false)
}
pub fn input_with_tool(record: i64) -> TerminalRequestInputV22 {
    input_calculator(record, AccountingMode::WalletAndCost, None, 0, true)
}
/// Build a fixture from actual normalized observations and its frozen pricing.
/// The native Store independently recomputes these summaries before committing.
pub fn rated_input(
    mut graph: TerminalRecordInputV22,
    usage: NormalizedRequestUsageV22,
    context: Option<FrozenRequestPricingV22>,
) -> TerminalRequestInputV22 {
    let r = rate_request_v22(usage.clone(), context.as_ref()).unwrap();
    let d = &mut graph.data;
    d.usage_status = r.usage_summary.usage_status;
    d.known_token_lower_bound = r.usage_summary.known_token_lower_bound;
    d.known_input_tokens = r.usage_summary.known_input_tokens;
    d.known_cache_read_input_tokens = r.usage_summary.known_cache_read_input_tokens;
    d.known_output_tokens = r.usage_summary.known_output_tokens;
    d.known_input_images = r.usage_summary.known_input_images;
    d.known_output_images = r.usage_summary.known_output_images;
    d.primary_output_tokens = r.usage_summary.primary_output_tokens;
    d.pricing_currency_code = r.money.pricing_currency_code;
    d.wallet_currency_code = r.money.wallet_currency_code;
    d.pricing_amount_picos = amount(r.money.pricing_amount_picos);
    d.cost_amount_picos = amount(r.money.cost_amount_picos);
    d.wallet_amount_picos = amount(Some(r.money.wallet_amount_picos)).unwrap();
    d.pricing_usd_amount_picos = amount(r.money.pricing_usd_amount_picos);
    d.cost_usd_amount_picos = amount(r.money.cost_usd_amount_picos);
    d.wallet_usd_amount_picos = amount(r.money.wallet_usd_amount_picos);
    d.pricing_status = r.money.pricing_status;
    d.cost_status = r.money.cost_status;
    d.wallet_settlement_status = r.money.wallet_settlement_status;
    d.has_pricing_adjustment = r.money.has_pricing_adjustment;
    d.primary_pricing_issue_flags = r.money.primary_pricing_issue_flags;
    d.billing_json = r.billing;
    graph.tool = r.tool.map(|t| RequestRecordToolV22 {
        request_record_id: graph.record.record_id,
        tool_model_version_id: t.tool_model_version_id,
        tool_pricing_usd_amount_picos: amount(t.tool_pricing_usd_amount_picos),
        tool_cost_usd_amount_picos: amount(t.tool_cost_usd_amount_picos),
        tool_wallet_usd_amount_picos: amount(t.tool_wallet_usd_amount_picos),
        primary_pricing_status: t.primary_pricing_status,
        tool_pricing_status: t.tool_pricing_status,
        primary_cost_status: t.primary_cost_status,
        tool_cost_status: t.tool_cost_status,
        primary_wallet_settlement_status: t.primary_wallet_settlement_status,
        tool_wallet_settlement_status: t.tool_wallet_settlement_status,
        tool_pricing_issue_flags: t.tool_pricing_issue_flags,
    });
    TerminalRequestInputV22::new(
        TerminalRecordV22::try_new(graph).unwrap(),
        usage,
        context.map(Box::new),
        None,
        None,
    )
}
fn input_calculator(
    record: i64,
    mode: AccountingMode,
    adjustment: Option<(i64, u32)>,
    output: u64,
    tool: bool,
) -> TerminalRequestInputV22 {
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
    let context = FrozenRequestPricingV22::try_new(
        100,
        owner,
        tool.then(|| {
            FrozenOwnerPricingV22::try_new(OwnerPricingDraftV22 {
                model_version_id: id(21),
                billing_profile_version_id: id(41),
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
        }),
        if mode.requires_wallet() || tool {
            Some(MoneyCurrencyV22::Usd)
        } else {
            None
        },
        FrozenRequestFxV22::try_new(id(500), FxRatio::try_new(7, 1).unwrap(), 1).unwrap(),
    )
    .unwrap();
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
    if tool {
        let identity = UsageComponentIdentity::new(
            2,
            UsageComponentRole::HostedImageTool,
            BillingScene::HostedImageTool,
            1,
            20,
            21,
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

    let usage = normalize_request_usage_v22(&observation.freeze(UsageFactFinality::Final).unwrap())
        .unwrap();
    let rated = rate_request_v22(usage.clone(), Some(&context)).unwrap();
    let r = &rated;
    let record_row=serde_json::from_value(serde_json::json!({"record_id":record.to_string(),"request_id":uuid::Uuid::from_u128(record as u128).hyphenated().to_string(),"user_id":"7","api_key_id":"50","api_key_credential_id":"52","model_id":"10","model_version_id":"11","provider_id":"1","provider_version_id":"2","provider_credential_id":"3","api_id":"chat_completions","requested_model_name":"native-terminal","operation":"CONVERSATION","downstream_protocol":"OPENAI","status":"SUCCESS","visibility":"headers_committed","upstream_outcome":"SUCCEEDED","actual_response_mode":"NON_STREAMING","upstream_http_status":200,"received_at":100,"persisted_at":110,"total_duration_ms":10})).unwrap();
    let data=serde_json::from_value(serde_json::json!({"request_record_id":record.to_string(),"record_format_version":22,"upstream_request_sent_after_ms":0,"first_response_body_after_ms":0,
 "usage_status":r.usage_summary.usage_status,"known_token_lower_bound":r.usage_summary.known_token_lower_bound,"known_input_tokens":r.usage_summary.known_input_tokens,"known_cache_read_input_tokens":r.usage_summary.known_cache_read_input_tokens,"known_output_tokens":r.usage_summary.known_output_tokens,"known_input_images":r.usage_summary.known_input_images,"known_output_images":r.usage_summary.known_output_images,"primary_output_tokens":r.usage_summary.primary_output_tokens,
 "pricing_currency_code":r.money.pricing_currency_code,"wallet_currency_code":r.money.wallet_currency_code,"pricing_amount_picos":amount(r.money.pricing_amount_picos),"cost_amount_picos":amount(r.money.cost_amount_picos),"wallet_amount_picos":amount(Some(r.money.wallet_amount_picos)),"pricing_usd_amount_picos":amount(r.money.pricing_usd_amount_picos),"cost_usd_amount_picos":amount(r.money.cost_usd_amount_picos),"wallet_usd_amount_picos":amount(r.money.wallet_usd_amount_picos),"pricing_status":r.money.pricing_status,"cost_status":r.money.cost_status,"wallet_settlement_status":r.money.wallet_settlement_status,"has_pricing_adjustment":r.money.has_pricing_adjustment,"primary_pricing_issue_flags":r.money.primary_pricing_issue_flags,
 "detail_json":{"terminal_stage":"DOWNSTREAM_DELIVERY","upstream_request_sent_at":100,"actual_upstream_method":"POST","actual_upstream_url":"https://synthetic.invalid/chat","request_contract":"CHAT_COMPLETIONS","rules_version":6,"producer_profile":UsageProducerProfileV2::OpenAiConversation},"billing_json":r.billing})).unwrap();
    let artifact = RequestArtifactV22 {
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
        original_size_bytes: amount(Some(2)),
        stored_size_bytes: amount(Some(2)),
        content_sha256: Some("a".repeat(64)),
        object_sha256: Some("b".repeat(64)),
    };
    let tool = r.tool.as_ref().map(|t| RequestRecordToolV22 {
        request_record_id: id(record),
        tool_model_version_id: t.tool_model_version_id,
        tool_pricing_usd_amount_picos: amount(t.tool_pricing_usd_amount_picos),
        tool_cost_usd_amount_picos: amount(t.tool_cost_usd_amount_picos),
        tool_wallet_usd_amount_picos: amount(t.tool_wallet_usd_amount_picos),
        primary_pricing_status: t.primary_pricing_status,
        tool_pricing_status: t.tool_pricing_status,
        primary_cost_status: t.primary_cost_status,
        tool_cost_status: t.tool_cost_status,
        primary_wallet_settlement_status: t.primary_wallet_settlement_status,
        tool_wallet_settlement_status: t.tool_wallet_settlement_status,
        tool_pricing_issue_flags: t.tool_pricing_issue_flags,
    });
    TerminalRequestInputV22::new(
        TerminalRecordV22::try_new(TerminalRecordInputV22 {
            record: record_row,
            data,
            tool,
            artifacts: vec![artifact],
        })
        .unwrap(),
        usage,
        Some(Box::new(context)),
        Some(diagnostic(record)),
        Some(sensitive(record)),
    )
}

pub fn diagnostic(record: i64) -> crate::model_diagnostics::PreparedRequestDiagnosticContextV1 {
    use cyder_domain::{channel::*, enums::RequestOperation, model_diagnostics::*};
    let identity = FrozenChannelApiIdentity::try_new_current(FrozenChannelApiIdentityInput {
        provider_id: 1,
        provider_version_id: 2,
        model_id: 10,
        model_version_id: 11,
        api: ChannelApiIdentity {
            channel_type: ChannelType::Deepseek,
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
            ChannelType::Deepseek,
            GenerationApiPolicy::initial(ChannelType::Deepseek),
        )
        .unwrap(),
    )
    .unwrap();
    let context = DiagnosticRequestContext::try_new(DiagnosticRequestContextInput {
        schema_version: DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION,
        request_id: RequestRecordId::parse(
            &uuid::Uuid::from_u128(record as u128)
                .hyphenated()
                .to_string(),
        )
        .unwrap(),
        entry_kind: DiagnosticEntryKind::ModelAdvanced,
        case_id: DiagnosticCaseId::ConversationTextNonStreaming,
        template_version: DIAGNOSTIC_TEMPLATE_VERSION,
        step_ordinal: 1,
        selection,
    })
    .unwrap();
    crate::model_diagnostics::PreparedRequestDiagnosticContextV1::try_new(&context, 110).unwrap()
}
pub fn sensitive(record: i64) -> crate::sensitive_content::PreparedSensitiveContentSummaryV1 {
    use cyder_domain::sensitive_content::*;
    let summary = SensitiveContentSummaryV1::try_new(SensitiveContentSummaryInputV1 {
        schema_version: 1,
        request_id: RequestRecordId::parse(
            &uuid::Uuid::from_u128(record as u128)
                .hyphenated()
                .to_string(),
        )
        .unwrap(),
        user_id: 7,
        provider_id: Some(1),
        policy_revision: Some(0),
        catalog_version: 1,
        status: EvaluationStatus::Evaluated,
        candidates: 1,
        replacements: 1,
        mappings: 1,
        restorations: 0,
        failure_reason: None,
        rules: vec![RuleSummary {
            rule_id: RuleId::Preset(PresetId::PrivateKey),
            action: RuleAction::Replace,
            candidates: 1,
            replacements: 1,
        }],
    })
    .unwrap();
    crate::sensitive_content::PreparedSensitiveContentSummaryV1::try_new(&summary).unwrap()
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
pub async fn seed_tool(db: &TestDatabase) {
    let p = tool_payload();
    Cards::insert_with_initial_version(
        db,
        RateCardAggregateV5 {
            root: RateCardRootV5 {
                id: 200,
                name_key: "native tool".into(),
                name: "Native tool".into(),
                description: None,
                scene: BillingScene::HostedImageTool,
                currency_code: CurrencyCode::parse("CNY").unwrap(),
                revision: 0,
                archived_at: None,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersionV5 {
                id: 201,
                rate_card_id: 200,
                effective_from: 1,
                pricing_schema_version: 5,
                pricing_payload: p.canonical().into(),
                schedule_id: None,
                payload_hash: p.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            }],
        },
        1,
    )
    .await
    .unwrap();
    db.execute_transactional_fixture_batch("INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(20,1,21,'native-tool',0,1,1); INSERT INTO model_version_capability(model_version_id,capability) VALUES(21,'HOSTED_IMAGE_TOOL'); INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(21,20,1,'native-tool','tool-upstream',TRUE,TRUE,1); INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES(40,20,'HOSTED_IMAGE_TOOL',41,0,1,1); INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(41,40,20,'WALLET_AND_COST',200,1)").await.unwrap();
}
