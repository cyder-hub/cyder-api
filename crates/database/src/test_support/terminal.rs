//! Native request fixtures built from current producer observations and pricing.
use crate::catalog::rate_card::RateCardPricingRepository as Cards;
use crate::{TestDatabase, terminal::*};
use cyder_domain::{
    cost::{accounting::AccountingMode, rate_card::*, rating::request::*, rating::*},
    fx::FxRatio,
    model::BillingScene,
    request_evidence::{facts::*, *},
    usage::{observation::*, owners::*},
};
fn id(n: i64) -> FactId {
    FactId::try_new(n).unwrap()
}
fn n(n: i64) -> Nonnegative {
    Nonnegative::try_new(n).unwrap()
}
pub fn extend_observations(
    value: TerminalRequestInput,
    source: RequestSource,
    request: TransformStatus,
    response: TransformStatus,
    diagnostic: Option<Diagnostic>,
) -> TerminalRequestInput {
    let mut graph = value.terminal().input().clone();
    graph.record.request_source = source;
    graph.data.request_transform_status = request;
    graph.data.response_transform_status = response;
    graph.data.diagnostic_json = diagnostic;
    TerminalRequestInput::new(
        TerminalRecord::try_new(graph).unwrap(),
        value.rated().clone(),
        value.pricing().cloned().map(Box::new),
        Some(sensitive(value.terminal().input().record.record_id.get())),
    )
}
pub fn rated_input(
    mut graph: TerminalRecordInput,
    usage: NormalizedRequestUsage,
    context: Option<FrozenRequestPricing>,
) -> TerminalRequestInput {
    let rated = rate_request(usage, context.as_ref()).unwrap();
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
    TerminalRequestInput::new(
        TerminalRecord::try_new(graph).unwrap(),
        rated,
        context.map(Box::new),
        None,
    )
}
fn payload() -> ValidatedPricingPayload {
    ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::None,
                base: PriceBand {
                    min_basis_quantity: 0,
                    items: vec![PriceItem {
                        selector: PriceSelector::RequestCount,
                        unit_price: UnitPrice::Flat { amount_picos: 10 },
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

fn tool_payload() -> ValidatedPricingPayload {
    ValidatedPricingPayload::try_new(
        BillingScene::HostedImageTool,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::None,
                base: PriceBand {
                    min_basis_quantity: 0,
                    items: vec![PriceItem {
                        selector: PriceSelector::Usage {
                            key: IMAGE_OUTPUT_FINAL,
                        },
                        unit_price: UnitPrice::Flat { amount_picos: 7 },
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
) -> TerminalRequestInput {
    input_calculator(record, mode, adjustment, 0, 0)
}
pub fn input_with_output(
    record: i64,
    mode: AccountingMode,
    adjustment: Option<(i64, u32)>,
    output: u64,
) -> TerminalRequestInput {
    input_calculator(record, mode, adjustment, output, 0)
}
pub fn input_with_tool(record: i64) -> TerminalRequestInput {
    input_calculator(record, AccountingMode::WalletAndCost, None, 0, 1)
}
pub fn input_with_tools(record: i64, mode: AccountingMode, count: usize) -> TerminalRequestInput {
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
) -> TerminalRequestInput {
    let card =
        FrozenRateCard::try_new(id(101), MoneyCurrency::Usd, payload(), 1, None, 100).unwrap();
    let owner = FrozenOwnerPricing::try_new(OwnerPricingDraft {
        model_version_id: id(11),
        billing_profile_version_id: id(31),
        scene: BillingScene::Conversation,
        mode,
        card: Some(card),
        adjustment: adjustment.map(|(a, f)| FrozenAdjustment::try_new(id(a), f).unwrap()),
        token_contract: TokenPriceContract::WireTotals,
        image_namespaces: ImageSpecNamespaces::default(),
        dispatch_issues: vec![],
    })
    .unwrap();
    let context = FrozenRequestPricing::try_new(
        100,
        owner,
        (0..tool_count)
            .map(|i| {
                (2 + i as u16, {
                    FrozenOwnerPricing::try_new(OwnerPricingDraft {
                        model_version_id: id(21 + 10 * i as i64),
                        billing_profile_version_id: id(41 + 10 * i as i64),
                        scene: BillingScene::HostedImageTool,
                        mode: AccountingMode::WalletAndCost,
                        card: Some(
                            FrozenRateCard::try_new(
                                id(201),
                                MoneyCurrency::Cny,
                                tool_payload(),
                                1,
                                None,
                                100,
                            )
                            .unwrap(),
                        ),
                        adjustment: None,
                        token_contract: TokenPriceContract::NativeDimensions,
                        image_namespaces: ImageSpecNamespaces::default(),
                        dispatch_issues: vec![],
                    })
                    .unwrap()
                })
            })
            .collect(),
        if mode.requires_wallet() || tool_count > 0 {
            Some(MoneyCurrency::Usd)
        } else {
            None
        },
        FrozenRequestFx::try_new(id(500), FxRatio::try_new(7, 1).unwrap(), 1).unwrap(),
    )
    .unwrap();
    let usage = normalized_usage(output, tool_count);
    let rated = rate_request(usage.clone(), Some(&context)).unwrap();
    let record_row = serde_json::from_value(serde_json::json!({"record_id":record.to_string(),"request_id":uuid::Uuid::from_u128(record as u128).hyphenated().to_string(),"user_id":"7","api_key_id":"50","api_key_credential_id":"52","model_id":"10","model_version_id":"11","provider_id":"1","provider_version_id":"2","provider_credential_id":"3","api_id":"chat_completions","requested_model_name":"native-terminal","operation":"CONVERSATION","downstream_protocol":"OPENAI","status":"SUCCESS","visibility":"headers_committed","upstream_outcome":"SUCCEEDED","actual_response_mode":"NON_STREAMING","upstream_http_status":200,"received_at":100,"persisted_at":110,"total_duration_ms":10,"request_source":"STANDARD","upstream_request_sent_after_ms":0})).unwrap();
    let detail = serde_json::from_value(serde_json::json!({"terminal_stage":"DOWNSTREAM_DELIVERY","upstream_request_sent_at":100,"actual_upstream_method":"POST","actual_upstream_url":"https://synthetic.invalid/chat","request_contract":"CHAT_COMPLETIONS","producer_profile":UsageProducerProfile::OpenAiConversation})).unwrap();
    let data = rated.request_data(id(record), Some(0), None, detail);
    let tools = rated.tool_rows(id(record));
    let artifact = RequestArtifactFact {
        request_record_id: id(record),
        artifact_kind: ArtifactKind::DownstreamResponse,
        storage_backend: Some(ArtifactStorageBackend::Local),
        object_state: ArtifactObjectState::Present,
        object_state_updated_at: 110,
        captured_at: 109,
        partial_reason: None,
        failure_code: None,
        content_type: ArtifactContentType::Json,
        content_encoding: ArtifactContentEncoding::Identity,
        original_size_bytes: Some(n(2)),
        stored_size_bytes: Some(n(2)),
        content_sha256: Some("a".repeat(64)),
        object_sha256: Some("b".repeat(64)),
    };
    TerminalRequestInput::new(
        TerminalRecord::try_new(TerminalRecordInput {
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
pub fn normalized_usage(output: u64, tool_count: usize) -> NormalizedRequestUsage {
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
        UsageComponentObservation::new(identity, UsageProducerProfile::OpenAiConversation).unwrap();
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
        let mut c = UsageComponentObservation::new(identity, UsageProducerProfile::HostedImageTool)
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

    normalize_request_usage(&observation.freeze(UsageFactFinality::Final).unwrap()).unwrap()
}

/// Rebuild synthetic producer observations from this fixture's ordinary token
/// disclosures when a test changes timing, identity or frozen pricing inputs.
/// This helper never reads or adapts a persisted terminal or saved JSON.
pub fn token_observations(value: &TerminalRequestInput) -> NormalizedRequestUsage {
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
        UsageProducerProfile::OpenAiConversation,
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
    normalize_request_usage(&observation.freeze(UsageFactFinality::Final).unwrap()).unwrap()
}

pub fn input_with_repeated_tool_units(record: i64, count: usize) -> TerminalRequestInput {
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
                        .map(|ordinal| FxOwnerUse {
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
    TerminalRequestInput::new(
        TerminalRecord::try_new(graph).unwrap(),
        rated,
        base.pricing().cloned().map(Box::new),
        None,
    )
}

pub async fn seed(db: &TestDatabase, mode: AccountingMode, wallet: bool) {
    seed_with_pricing(db, mode, wallet, payload()).await;
}
pub async fn seed_with_pricing(
    db: &TestDatabase,
    mode: AccountingMode,
    wallet: bool,
    p: ValidatedPricingPayload,
) {
    Cards::insert_with_initial_version(
        db,
        RateCardAggregate {
            root: RateCardRoot {
                id: 100,
                name_key: "native terminal".into(),
                name: "Native terminal".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersion {
                id: 101,
                rate_card_id: 100,
                effective_from: 1,
                pricing_payload: p.canonical().into(),
                schedule_id: None,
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
        "decode('1111111111111111111111111111111111111111111111111111111111111111','hex'),decode('222222222222222222222222222222222222222222222222','hex')"
    } else {
        "X'1111111111111111111111111111111111111111111111111111111111111111',X'222222222222222222222222222222222222222222222222'"
    };
    let mode = serde_json::to_value(mode)
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned();
    db.execute_transactional_fixture_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(7,'native-terminal','Native terminal',TRUE,0,1,1,'user','$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture','00000000-0000-4000-8000-000000000001',1);
 INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(50,7,'native-terminal',TRUE,0,1,1);
 INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(52,50,'{}','synthetic-key',1);
 INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES(1,2,'native-terminal','Native terminal',0,1,1);
 INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_json) VALUES(2,1,TRUE,'QUEUE',1,'DEEPSEEK','{{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}}}');
 INSERT INTO provider_credential(id,provider_id,credential_form,key_mask,secret_ciphertext,secret_nonce,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,revision) VALUES(3,1,'API_KEY','synthetic-provider',{secret},'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',TRUE,1,1,1);
 INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(10,1,11,'native-terminal',0,1,1);
 INSERT INTO model_version_capability(model_version_id,capability) VALUES(11,'CONVERSATION');
 INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(11,10,1,'native-terminal','upstream',TRUE,TRUE,1);
 INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES(30,10,'CONVERSATION',31,0,1,1);
 INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(31,30,10,'{mode}',100,1);
 INSERT INTO fx_rate_fact VALUES(500,'CNY',7,1,'MANUAL',NULL,NULL,1);", "a".repeat(64))).await.unwrap();
    if wallet {
        db.execute_batch("INSERT INTO credit_account VALUES(7,'USD',5,0,0,1); INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES(501,7,'OPENING_GRANT',5,1)").await.unwrap();
    }
}
pub fn sensitive(record: i64) -> crate::sensitive_content::PreparedSensitiveContentSummary {
    use cyder_domain::sensitive_content::*;
    let summary = SensitiveContentSummary::try_new(SensitiveContentSummaryInput {
        request_id: RequestRecordId::parse(
            &uuid::Uuid::from_u128(record as u128)
                .hyphenated()
                .to_string(),
        )
        .unwrap(),
        user_id: 7,
        provider_id: Some(1),
        policy_revision: Some(0),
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
    crate::sensitive_content::PreparedSensitiveContentSummary::try_new(&summary).unwrap()
}

pub async fn seed_tool(db: &TestDatabase) {
    let p = tool_payload();
    Cards::insert_with_initial_version(
        db,
        RateCardAggregate {
            root: RateCardRoot {
                id: 200,
                name_key: "native tool".into(),
                name: "Native tool".into(),
                description: None,
                scene: BillingScene::HostedImageTool,
                currency_code: CurrencyCode::parse("CNY").unwrap(),
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersion {
                id: 201,
                rate_card_id: 200,
                effective_from: 1,
                pricing_payload: p.canonical().into(),
                schedule_id: None,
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
