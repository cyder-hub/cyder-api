use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[path = "../../../../../crates/database/tests/fixtures/user_foundation_baseline/mod.rs"]
#[allow(dead_code)]
mod user_foundation_baseline;
#[path = "../../../../../crates/database/tests/fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod user_foundation_transition;

use cyder_database::{
    TestDatabase,
    catalog_v2::CatalogV2Repository,
    model_diagnostics::PreparedRequestDiagnosticContextV1,
    pricing_schedule::historical::PricingScheduleRepository,
    terminal_v17::{BillingProfileSnapshotV17, ChannelSnapshotInputV17, TerminalRequestInputV17},
    terminal_v18::TerminalRequestInputV18,
};
use cyder_domain::{
    channel::{
        ApiRequestContractId, ChannelApiId, ChannelApiIdentity, ChannelRulesVersion, ChannelType,
        FrozenChannelApiIdentity, FrozenChannelApiIdentityInput, GenerationApiPolicy,
    },
    cost::{
        preflight::FrozenDispatchPricingV3,
        pricing_schedule::{
            BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PricingSchedulePayloadV1,
            PricingScheduleRootV1, ValidatedPricingScheduleV1,
        },
        rate_card::CurrencyCode,
        rate_card::{
            ChargeTrigger,
            v2::{
                DaySelectorV2, PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2,
                PricingPayloadV2, RateCardAggregateV2, RateCardRootV2, RateCardVersionV2,
                ScheduleWindowV2, ScheduledPricingV2, UnitPriceV2, ValidatedPricingPayloadV2,
            },
            v3::{
                PricingPayloadV3, RateCardAggregateMixed, RateCardVersionAny, RateCardVersionV3,
                ScheduledPricingV3, ValidatedPricingPayloadV3,
            },
        },
        rating::v4::{
            ComponentBillingContextV3, ComponentRatingContextV3, FrozenRateCardV2, RatingContextV3,
            rate_cost_fact_v4,
        },
        rating::v5::{
            ComponentBillingContextV4, ComponentRatingContextV4, FrozenRateCardAny,
            FrozenRateCardV3, RatingContextV4, rate_cost_fact_v5,
        },
    },
    credit::{AccountCurrency, settlement_v2::TerminalCreditSettlementDraftV2},
    enums::{DownstreamProtocol, RequestOperation},
    model::BillingScene,
    model_diagnostics::{
        DIAGNOSTIC_REQUEST_CONTEXT_SCHEMA_VERSION, DIAGNOSTIC_TEMPLATE_VERSION, DiagnosticCaseId,
        DiagnosticEntryKind, DiagnosticRequestContext, DiagnosticRequestContextInput,
    },
    request_evidence::{
        DiagnosticApiSelectionProof, FrozenGenerationApiPolicy, RequestRecordId,
        v17::{
            CreditAccountSnapshotV17, EvidenceEnvelopeV17, EvidenceEnvelopeV17Input,
            EvidenceTerminalStageV17, EvidenceTerminalStatusV17, EvidenceTerminalV17,
            ExecutionSnapshotV17, RequestRecordV17,
        },
        v18::{EvidenceEnvelopeV18, EvidenceEnvelopeV18Input},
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

fn terminal_input_v18(request_id: &str, record_id: i64) -> TerminalRequestInputV18 {
    let old = terminal_input(request_id, record_id);
    let identity = old
        .envelope
        .request_record()
        .execution
        .as_ref()
        .unwrap()
        .components[0]
        .clone();
    let rating = RatingContextV4::try_new(
        request_id,
        100,
        CurrencyCode::parse("USD").unwrap(),
        vec![ComponentRatingContextV4 {
            identity,
            billing: ComponentBillingContextV4::Free {
                retained_rate_card_id: None,
                retained_rate_card_version_id: None,
            },
            fx: None,
        }],
    )
    .unwrap();
    let cost = rate_cost_fact_v5(old.envelope.usage_fact(), &rating).unwrap();
    let envelope = EvidenceEnvelopeV18::try_new(EvidenceEnvelopeV18Input {
        request_record: old.envelope.request_record().clone(),
        usage_fact: old.envelope.usage_fact().clone(),
        rating_context: Some(rating),
        cost_fact: Some(cost),
        terminal_credit: None,
        diagnostics: Vec::new(),
        artifact_initial_manifests: Vec::new(),
    })
    .unwrap();
    TerminalRequestInputV18 {
        record_id: old.record_id,
        api_key_version_id: old.api_key_version_id,
        api_key_credential_id: old.api_key_credential_id,
        client_request_id: old.client_request_id,
        client_ip: old.client_ip,
        logical_model_id: old.logical_model_id,
        logical_model_version_id: old.logical_model_version_id,
        requested_model_name: old.requested_model_name,
        base_requested_model_name: old.base_requested_model_name,
        resolved_patch_suffix: old.resolved_patch_suffix,
        requested_model_namespace: old.requested_model_namespace,
        requested_model_variant: old.requested_model_variant,
        visibility: old.visibility,
        upstream_outcome: old.upstream_outcome,
        actual_response_mode: old.actual_response_mode,
        error_code: old.error_code,
        received_at: old.received_at,
        persisted_at: old.persisted_at,
        total_duration_ms: old.total_duration_ms,
        upstream_request_sent_after_ms: old.upstream_request_sent_after_ms,
        first_response_body_after_ms: old.first_response_body_after_ms,
        first_token_after_ms: old.first_token_after_ms,
        upstream_request_sent_at: old.upstream_request_sent_at,
        upstream_response_headers_after_ms: old.upstream_response_headers_after_ms,
        upstream_first_body_chunk_after_ms: old.upstream_first_body_chunk_after_ms,
        max_upstream_response_idle_ms: old.max_upstream_response_idle_ms,
        downstream_route_id: old.downstream_route_id,
        upstream_http_status: old.upstream_http_status,
        downstream_http_status: old.downstream_http_status,
        error_http_status: old.error_http_status,
        timeout_phase: old.timeout_phase,
        retry_after_seconds: old.retry_after_seconds,
        error_summary: old.error_summary,
        error_summary_truncated: old.error_summary_truncated,
        error_summary_original_bytes: old.error_summary_original_bytes,
        channel: old.channel,
        diagnostic_context: old.diagnostic_context,
        billing_profiles: old.billing_profiles,
        envelope,
    }
}

fn test_price_profile(amount_picos: i64) -> PriceProfileV2 {
    PriceProfileV2 {
        tier_basis: None,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![PriceItemV2 {
                selector: PriceSelectorV2::RequestCount,
                unit_price: UnitPriceV2::Flat {
                    amount_picos,
                    pricing_quantity: 1,
                },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: Vec::new(),
    }
}

async fn seed_v3_schedule_card(
    database: &TestDatabase,
) -> (
    ValidatedPricingPayloadV3,
    cyder_domain::cost::pricing_schedule::PricingScheduleVersionV1,
) {
    let runtime = database.runtime();
    let schedule_root = PricingScheduleRootV1 {
        id: 1200,
        name_key: "writer-schedule".into(),
        name: "Writer schedule".into(),
        description: None,
        current_version_id: None,
        revision: 0,
        created_at: 1,
        updated_at: 1,
        archived_at: None,
    };
    PricingScheduleRepository::insert_root(&runtime, schedule_root, 10)
        .await
        .unwrap();
    let schedule = PricingScheduleRepository::get(&runtime, 1200, 10)
        .await
        .unwrap();
    let payload = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "UTC".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "all".into(),
            name: "All".into(),
            day_kind: BaseDayKindV1::EveryDay,
            intervals: vec![MinuteIntervalV1 {
                start_minute: 0,
                end_minute: 1440,
            }],
        }],
        include_dates: Vec::new(),
        exclude_dates: Vec::new(),
    })
    .unwrap();
    let plan = schedule.plan_version(0, 1201, 20, payload, 10).unwrap();
    PricingScheduleRepository::commit_version(&runtime, 1200, plan, 10)
        .await
        .unwrap();
    let schedule = PricingScheduleRepository::get(&runtime, 1200, 100)
        .await
        .unwrap()
        .versions[0]
        .clone();
    let pricing = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile: test_price_profile(20),
                alternate_profile: test_price_profile(30),
                schedule_id: 1200,
            }),
        },
    )
    .unwrap();
    CatalogV2Repository::insert_rate_card_v3(
        &runtime,
        RateCardAggregateMixed {
            root: RateCardRootV2 {
                id: 1300,
                name_key: "writer-card".into(),
                name: "Writer card".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                archived_at: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            current_version_id: 1301,
            versions: vec![RateCardVersionAny::V3(RateCardVersionV3 {
                id: 1301,
                rate_card_id: 1300,
                version_no: 1,
                effective_from: 30,
                pricing_schema_version: 3,
                pricing_payload: pricing.canonical().into(),
                payload_hash: pricing.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            })],
        },
        10,
    )
    .await
    .unwrap();
    (pricing, schedule)
}

async fn seed_v2_card(database: &TestDatabase, periodic: bool) -> FrozenRateCardV2 {
    let currency = CurrencyCode::parse("USD").unwrap();
    let pricing = ValidatedPricingPayloadV2::try_new(
        BillingScene::Conversation,
        if periodic {
            PricingPayloadV2 {
                standard: None,
                scheduled: Some(ScheduledPricingV2 {
                    default_profile: test_price_profile(20),
                    alternate_profile: test_price_profile(40),
                    timezone: "UTC".into(),
                    windows: vec![ScheduleWindowV2 {
                        day_selector: DaySelectorV2::EveryDay,
                        start_minute: 0,
                        end_minute: 1440,
                    }],
                }),
            }
        } else {
            PricingPayloadV2 {
                standard: Some(test_price_profile(15)),
                scheduled: None,
            }
        },
    )
    .unwrap();
    CatalogV2Repository::insert_rate_card(
        &database.runtime(),
        RateCardAggregateV2 {
            root: RateCardRootV2 {
                id: 1400,
                name_key: "writer-v2-card".into(),
                name: "Writer V2".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: currency.clone(),
                archived_at: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersionV2 {
                id: 1401,
                rate_card_id: 1400,
                version_no: 1,
                effective_from: 30,
                pricing_schema_version: 2,
                pricing_payload: pricing.canonical().into(),
                payload_hash: pricing.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            }],
        },
        10,
    )
    .await
    .unwrap();
    FrozenRateCardV2::try_new(
        1400,
        1401,
        1,
        30,
        currency,
        pricing,
        BillingScene::Conversation,
    )
    .unwrap()
}

fn metered_v18_input(
    request_id: &str,
    record_id: i64,
    rate_card: FrozenRateCardAny,
) -> TerminalRequestInputV18 {
    let mut input = terminal_input_v18(request_id, record_id);
    let mut record = input.envelope.request_record().clone();
    record.execution.as_mut().unwrap().credit = Some(CreditAccountSnapshotV17 {
        api_key_id: 50,
        credit_account_id: 70,
        account_currency: AccountCurrency::Usd,
        verified_at: 90,
    });
    let currency = CurrencyCode::parse("USD").unwrap();
    let rating = RatingContextV4::try_new(
        request_id,
        100,
        currency.clone(),
        vec![ComponentRatingContextV4 {
            identity: record.execution.as_ref().unwrap().components[0].clone(),
            billing: ComponentBillingContextV4::Metered {
                rate_card: Some(rate_card),
                adjustment: None,
            },
            fx: Some(cyder_domain::cost::rating::v4::FrozenFxConversionV2::identity(currency)),
        }],
    )
    .unwrap();
    let usage = input.envelope.usage_fact().clone();
    let cost = rate_cost_fact_v5(&usage, &rating).unwrap();
    let settlement = TerminalCreditSettlementDraftV2::from_cost_fact(
        50,
        70,
        AccountCurrency::Usd,
        cost.calculation_fact(),
        rating.calculation_context(),
    )
    .unwrap();
    input.envelope = EvidenceEnvelopeV18::try_new(EvidenceEnvelopeV18Input {
        request_record: record,
        usage_fact: usage,
        rating_context: Some(rating),
        cost_fact: Some(cost),
        terminal_credit: settlement,
        diagnostics: Vec::new(),
        artifact_initial_manifests: Vec::new(),
    })
    .unwrap();
    input
}

// Historical V17 diagnostics stay within Source16’s frozen Rules6 CHECK.
fn diagnostic_terminal_input(
    request_id: &str,
    record_id: i64,
    case_id: DiagnosticCaseId,
) -> TerminalRequestInputV17 {
    let mut input = terminal_input(request_id, record_id);
    input.channel.as_mut().unwrap().selection_reason = "ADMIN_DIAGNOSTIC".into();
    input.channel.as_mut().unwrap().rules_version = 6;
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
    let identity = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: 1,
        provider_version_id: 2,
        model_id: 10,
        model_version_id: 11,
        api,
        request_contract: ApiRequestContractId::ChatCompletions,
        rules_version: ChannelRulesVersion(6),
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
        FrozenGenerationApiPolicy::try_from(
            cyder_domain::request_evidence::FrozenGenerationApiPolicyInput {
                schema_version: 1,
                provider_id: 1,
                provider_version_id: 2,
                channel_type: ChannelType::Openai,
                rules_version: ChannelRulesVersion(6),
                policy: GenerationApiPolicy::initial(ChannelType::Openai),
            },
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

struct FixedPersister(Result<TerminalPersistOutcome, TerminalPersistenceError>);

#[async_trait::async_trait]
impl EvidencePersister for FixedPersister {
    async fn persist(
        &self,
        _input: &TerminalRequestInput,
    ) -> Result<TerminalPersistOutcome, TerminalPersistenceError> {
        self.0.clone()
    }
}

struct PanickingPersister;

#[async_trait::async_trait]
impl EvidencePersister for PanickingPersister {
    async fn persist(
        &self,
        _input: &TerminalRequestInput,
    ) -> Result<TerminalPersistOutcome, TerminalPersistenceError> {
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
        input: &TerminalRequestInput,
    ) -> Result<TerminalPersistOutcome, TerminalPersistenceError> {
        assert_eq!(input.schema_version(), 17);
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst);
        if self.fail_first && attempt == 0 {
            return Err(TerminalPersistenceError {
                category: EvidenceErrorCategory::Execution,
                transient: true,
            });
        }
        Ok(TerminalPersistOutcome::Inserted {
            request_record_id: input.record_id(),
            credit_account: None,
            user_account: None,
        })
    }
}

#[test]
fn persistence_concurrency_remains_single_writer_for_sqlite() {
    assert_eq!(persistence_concurrency(DatabaseBackendKind::Sqlite, 32), 1);
    assert_eq!(persistence_concurrency(DatabaseBackendKind::Postgres, 3), 3);
}

use cyder_database::test_support::{
    v24_terminal as native_fixture, v24_terminal_read::load_terminal,
};
use cyder_domain::cost::accounting::AccountingMode;

// These seven cases exercise the retained V17/V18 historical contracts. Their
// Source16 schema is explicit; current Writer coverage below uses Current30/V23.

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
            Arc::new(FixedPersister(Ok(TerminalPersistOutcome::AlreadyPersisted)))
                as Arc<dyn EvidencePersister>,
            RequestCompletionPersistence::AlreadyPersisted,
        ),
        (
            "failure",
            Arc::new(FixedPersister(Err(TerminalPersistenceError {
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
        Arc::new(FixedPersister(Ok(TerminalPersistOutcome::Inserted {
            request_record_id: 1022,
            credit_account: None,
            user_account: None,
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
async fn inserted_receipt_follows_commit_while_owned_notification_still_drains() {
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
        Arc::new(FixedPersister(Ok(TerminalPersistOutcome::Inserted {
            request_record_id: 1023,
            credit_account: None,
            user_account: None,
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
    let receipt = receipt_task.await.unwrap().unwrap();
    assert_eq!(receipt.persistence, RequestCompletionPersistence::Inserted);
    assert_eq!(writer.snapshot().notification_pending, 1);
    release.notify_one();
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn full_notification_queue_defers_only_the_observer_and_preserves_inserted_receipts() {
    let database = TestDatabase::new_sqlite_default("v17-notification-queue-full.sqlite").await;
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let persister = Arc::new(CountingPersister {
        attempts: AtomicUsize::new(0),
        fail_first: false,
    });
    let writer = EvidenceWriter::with_test_dependencies_and_sink(
        database.runtime(),
        EvidenceWriterConfig {
            queue_capacity: 1,
            ..EvidenceWriterConfig::default()
        },
        persister.clone(),
        Arc::new(TokioRetrySleeper),
        Arc::new(BlockingPersistedSink {
            started: Arc::clone(&started),
            release: Arc::clone(&release),
        }),
    );
    let first = writer.allocate_submission_sequence();
    assert!(
        writer
            .admit_submission(EvidenceSubmission::new(
                first,
                terminal_input("12000000-0000-4000-8000-000000000031", 1031),
            ))
            .await
            .accepted()
    );
    tokio::time::timeout(std::time::Duration::from_secs(2), started.notified())
        .await
        .unwrap();

    let second = writer.allocate_submission_sequence();
    assert!(
        writer
            .admit_submission(EvidenceSubmission::new(
                second,
                terminal_input("12000000-0000-4000-8000-000000000032", 1032),
            ))
            .await
            .accepted()
    );
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while writer.snapshot().notification_pending != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    let third = writer.allocate_submission_sequence();
    let (submission, receiver) = submission_with_receipt(
        third,
        terminal_input("12000000-0000-4000-8000-000000000033", 1033),
    );
    assert!(writer.admit_submission(submission).await.accepted());
    let receipt = receiver
        .wait_until(tokio::time::Instant::now() + std::time::Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(receipt.persistence, RequestCompletionPersistence::Inserted);
    assert_eq!(writer.snapshot().notification_deferred, 1);
    assert_eq!(writer.snapshot().notification_pending, 2);
    assert_eq!(persister.attempts.load(Ordering::SeqCst), 3);

    release.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while writer.snapshot().notification_completed != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    release.notify_one();
    let flush = tokio::time::timeout(std::time::Duration::from_secs(2), writer.flush())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(flush.inserted, 3);
    assert_eq!(flush.notification_completed, 2);
    assert_eq!(flush.notification_deferred, 1);
    assert_eq!(flush.notification_failed, 0);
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
async fn repository_writer_persists_current_v23_graph_visible_to_manager_queries() {
    let database = TestDatabase::new_sqlite_default("v21-writer-repository.sqlite").await;
    native_fixture::seed(&database, AccountingMode::CostOnly, false).await;
    let existing = native_fixture::input(23000, AccountingMode::CostOnly, None);
    assert!(matches!(
        cyder_database::terminal_v24::TerminalStoreV24::persist(&database, existing.clone())
            .await
            .unwrap(),
        cyder_database::terminal_v24::TerminalPersistOutcomeV24::Inserted(_)
    ));
    let restarted = EvidenceWriter::new(database.runtime());
    assert!(restarted.admit_input(existing).await.accepted());
    let restart_flush = restarted.flush().await.unwrap();
    assert_eq!(restart_flush.inserted, 0, "{restart_flush:?}");
    assert_eq!(restart_flush.already_persisted, 1, "{restart_flush:?}");
    assert!(restarted.close_and_drain().await.completed);

    let writer = EvidenceWriter::new(database.runtime());
    let next = native_fixture::input(23001, AccountingMode::CostOnly, None);
    let request_id = next
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    assert!(writer.admit_input(next).await.accepted());
    let flush = writer.flush().await.unwrap();
    assert_eq!(flush.inserted, 1, "{flush:?}");
    let committed = load_terminal(&database, &request_id).await.unwrap();
    assert_eq!(committed.input().data.record_format_version, 24);
    assert_eq!(committed.input().data.primary_amount_picos.get(), 10);

    let row = committed.input();
    assert_eq!(
        row.record.status,
        cyder_domain::enums::RequestRecordStatus::Success
    );
    assert_eq!(
        serde_json::to_value(row.data.detail_json.terminal_stage).unwrap(),
        "DOWNSTREAM_DELIVERY"
    );
    assert_eq!(
        row.data.primary_usage_flags.request_status(),
        Some(cyder_domain::request_evidence::v22::UsageStatusV22::FinalComplete)
    );
    assert_eq!(row.record.model_id.map(|id| id.get()), Some(10));
    assert!(row.tools.is_empty());
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn repository_performance_trace_preserves_write_retry_and_parent_link() {
    use crate::service::{bootstrap::TestAppStateBuilder, performance_log::tests::events};
    let database = TestDatabase::new_sqlite_default("writer-performance.sqlite").await;
    native_fixture::seed(&database, AccountingMode::CostOnly, false).await;
    let input = native_fixture::input(23000, AccountingMode::CostOnly, None);
    let parent = input
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    let app = TestAppStateBuilder::new(database.clone())
        .performance_log_config(Default::default())
        .build()
        .await;
    assert!(
        app.evidence_writer()
            .admit_input(input.clone())
            .await
            .accepted()
    );
    assert_eq!(app.evidence_writer().flush().await.unwrap().inserted, 1);
    assert!(app.evidence_writer().admit_input(input).await.accepted());
    let retry = app.evidence_writer().flush().await.unwrap();
    assert_eq!(retry.inserted, 1);
    assert_eq!(retry.already_persisted, 1);
    app.shutdown_persistence().await;
    let events = events(app.performance_log().root()).await;
    let writes = events
        .iter()
        .filter(|event| {
            event["operation"] == "TERMINAL_PERSISTENCE" && event["kind"] == "BACKGROUND"
        })
        .collect::<Vec<_>>();
    assert_eq!(writes.len(), 2);
    assert!(writes.iter().all(|event| event["parent_id"] == parent
        && event["outcome"] == "SUCCESS"
        && event["sql_count"].as_u64().unwrap() > 0));
    assert_ne!(writes[0]["correlation_id"], writes[1]["correlation_id"]);
}

#[tokio::test]
async fn repository_writer_persists_current_v23_and_preserves_idempotency() {
    let database = TestDatabase::new_sqlite_default("v22-writer-idempotency.sqlite").await;
    native_fixture::seed(&database, AccountingMode::CostOnly, false).await;
    let input = native_fixture::input(23000, AccountingMode::CostOnly, None);
    let request_id = input
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    let writer = EvidenceWriter::new(database.runtime());
    assert!(writer.admit_input(input.clone()).await.accepted());
    assert_eq!(writer.flush().await.unwrap().inserted, 1);
    let original = load_terminal(&database, &request_id).await.unwrap();
    assert!(writer.admit_input(input).await.accepted());
    let retry = writer.flush().await.unwrap();
    assert_eq!(retry.inserted, 1);
    assert_eq!(retry.already_persisted, 1);
    let stored = load_terminal(&database, &request_id).await.unwrap();
    assert_eq!(stored, original);
    assert_eq!(stored.input().data.primary_amount_picos.get(), 10);
    assert!(stored.input().tools.is_empty());
    assert_eq!(
        stored
            .input()
            .data
            .billing_json
            .billing_profile_version_id
            .unwrap()
            .get(),
        31
    );
    assert!(stored.input().data.billing_json.schedule.is_none());
    assert_eq!(stored.input().data.primary_wallet_amount_picos.get(), 0);
    assert!(
        cyder_database::credit_account::v2::WalletRepositoryV2::get(&database, 7)
            .await
            .is_err()
    );
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn v18_periodic_writer_saves_selected_schedule_and_single_credit_debit() {
    let database = TestDatabase::new_sqlite_source16_default("v18-periodic-writer.sqlite").await;
    seed_terminal_input_identities(&database).await;
    let (pricing, schedule) = seed_v3_schedule_card(&database).await;
    database.execute_unbounded_fixture_batch(
        "INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at) VALUES(70,50,'USD','OPEN',0,1,1);
         INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES(70,0,1000,0,0,1);"
    ).await.unwrap();
    let request_id = "12000000-0000-4000-8000-000000000025";
    let input = metered_v18_input(
        request_id,
        1025,
        FrozenRateCardAny::V3(
            FrozenRateCardV3::try_new(
                1300,
                1301,
                1,
                30,
                CurrencyCode::parse("USD").unwrap(),
                pricing,
                Some(&schedule),
                BillingScene::Conversation,
                100,
            )
            .unwrap(),
        ),
    );
    let writer = EvidenceWriter::new(database.runtime());
    assert!(writer.admit_input(input.clone()).await.accepted());
    let flush = writer.flush().await.unwrap();
    assert_eq!(flush.inserted, 1, "{flush:?}");
    let summary =
        cyder_database::terminal_v18::TerminalStoreV18::load_summary(&database, request_id.into())
            .await
            .unwrap();
    assert_eq!(summary.cost_components, 1);
    assert_eq!(summary.debit_count, 1);
    let components =
        cyder_database::query_v2::QueryV2Repository::load_cost_components(&database, 1025)
            .await
            .unwrap();
    assert_eq!(components.len(), 1);
    assert_eq!(components[0].rate_card_schema_version, Some(3));
    assert_eq!(components[0].source_amount_picos, Some(30));
    assert_eq!(
        components[0].price_profile.as_deref(),
        Some("PERIODIC_ALTERNATE")
    );
    let selected = components[0].schedule.as_ref().unwrap();
    assert_eq!(selected.schedule_id, 1200);
    assert_eq!(selected.version_id, 1201);
    assert_eq!(selected.digest, schedule.payload_digest.to_hex());
    assert!(selected.matched);
    assert_eq!(
        cyder_database::terminal_v18::TerminalStoreV18::persist(&database, input)
            .await
            .unwrap(),
        cyder_database::terminal_v18::TerminalPersistOutcomeV18::Existing
    );
    let balance = cyder_database::credit_account::CreditAccountRepository::load(&database, 70)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(balance.projection.available_amount_picos, 970);
    assert_eq!(balance.projection.consumed_amount_picos, 30);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn v18_writer_rates_historical_v2_card_without_schedule_reference() {
    let database = TestDatabase::new_sqlite_source16_default("v18-v2-card-writer.sqlite").await;
    seed_terminal_input_identities(&database).await;
    let card = seed_v2_card(&database, false).await;
    database.execute_unbounded_fixture_batch(
        "INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at) VALUES(70,50,'USD','OPEN',0,1,1);
         INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES(70,0,1000,0,0,1);"
    ).await.unwrap();
    let request_id = "12000000-0000-4000-8000-000000000026";
    let input = metered_v18_input(request_id, 1026, FrozenRateCardAny::V2(card));
    assert_eq!(
        cyder_database::terminal_v18::TerminalStoreV18::persist(&database, input)
            .await
            .unwrap(),
        cyder_database::terminal_v18::TerminalPersistOutcomeV18::Inserted
    );
    let components =
        cyder_database::query_v2::QueryV2Repository::load_cost_components(&database, 1026)
            .await
            .unwrap();
    assert_eq!(components[0].rate_card_schema_version, Some(2));
    assert_eq!(components[0].source_amount_picos, Some(15));
    assert_eq!(components[0].price_profile.as_deref(), Some("STANDARD"));
    assert!(components[0].schedule.is_none());
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn v18_writer_retains_legacy_v2_periodic_price_without_new_schedule_ref() {
    let database = TestDatabase::new_sqlite_source16_default("v18-v2-periodic-writer.sqlite").await;
    seed_terminal_input_identities(&database).await;
    let card = seed_v2_card(&database, true).await;
    database.execute_unbounded_fixture_batch(
        "INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at) VALUES(70,50,'USD','OPEN',0,1,1);
         INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES(70,0,1000,0,0,1);"
    ).await.unwrap();
    let request_id = "12000000-0000-4000-8000-000000000027";
    let input = metered_v18_input(request_id, 1027, FrozenRateCardAny::V2(card));
    assert_eq!(
        cyder_database::terminal_v18::TerminalStoreV18::persist(&database, input)
            .await
            .unwrap(),
        cyder_database::terminal_v18::TerminalPersistOutcomeV18::Inserted
    );
    let components =
        cyder_database::query_v2::QueryV2Repository::load_cost_components(&database, 1027)
            .await
            .unwrap();
    assert_eq!(components[0].rate_card_schema_version, Some(2));
    assert_eq!(components[0].source_amount_picos, Some(40));
    assert_eq!(
        components[0].price_profile.as_deref(),
        Some("PERIODIC_ALTERNATE")
    );
    assert!(components[0].schedule.is_none());
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn model_diagnostics_context_is_atomic_idempotent_and_part_of_conflict_identity() {
    let database = TestDatabase::new_sqlite_source16_default("v17-diagnostic-context.sqlite").await;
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
    let database =
        TestDatabase::new_sqlite_source16_default("v17-diagnostic-predispatch.sqlite").await;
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
    let database =
        TestDatabase::new_sqlite_source16_default("v17-diagnostic-rollback.sqlite").await;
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
    let database =
        TestDatabase::new_sqlite_source16_default("v17-diagnostic-db-cross-check.sqlite").await;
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

struct UserAccountSink(
    std::sync::Mutex<Vec<RequestRecordPersistedContext>>,
    Arc<cyder_database::runtime::DatabaseRuntime>,
);

#[async_trait::async_trait]
impl RequestRecordPersistedSink for UserAccountSink {
    async fn on_request_record_persisted(
        &self,
        context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError> {
        let stored = load_terminal(&self.1, &context.request_id).await.unwrap();
        assert_eq!(stored.input().data.primary_usd_amount_picos.get(), 10);
        assert_eq!(stored.input().data.accounting_flags.bits(), 7);
        assert_eq!(stored.input().data.primary_wallet_amount_picos.get(), 10);
        let wallet = cyder_database::credit_account::v2::WalletRepositoryV2::get(&self.1, 7)
            .await
            .unwrap();
        assert_eq!(
            wallet,
            context.native_wallet.clone().unwrap(),
            "wallet must be committed before notification"
        );
        self.0.lock().unwrap().push(context);
        Ok(())
    }
}

#[tokio::test]
async fn sensitive_content_v23_writer_reserves_summary_rolls_back_faults_and_notifies_once() {
    use cyder_database::{
        credit_account::v2::WalletRepositoryV2 as Wallets, terminal_v24::TerminalRequestInputV24,
    };
    let database = TestDatabase::new_sqlite_default("v22-writer-user-wallet.sqlite").await;
    native_fixture::seed(&database, AccountingMode::WalletAndCost, true).await;
    let input = native_fixture::input(23000, AccountingMode::WalletAndCost, None);
    let request_id = input
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    let absent = TerminalRequestInputV24::new(
        input.terminal().clone(),
        input.rated().clone(),
        input.pricing().cloned().map(Box::new),
        None,
    );
    let base_bytes = absent.buffered_size_bytes().unwrap();
    let exact_bytes = input.buffered_size_bytes().unwrap();
    assert!(exact_bytes > base_bytes);
    let summary = native_fixture::sensitive(23000).validate().unwrap();
    let sink = Arc::new(UserAccountSink(
        std::sync::Mutex::new(Vec::new()),
        database.runtime(),
    ));
    let budget_writer = EvidenceWriter::with_config_and_sink(
        database.runtime(),
        EvidenceWriterConfig {
            max_buffered_bytes: base_bytes,
            ..Default::default()
        },
        sink.clone(),
    );
    assert!(matches!(
        budget_writer.admit_input(input).await,
        EvidenceAdmissionResult::Gap {
            reason: EvidenceGapReason::EnvelopeExceedsBufferBudget,
            ..
        }
    ));
    assert_eq!(budget_writer.snapshot().buffered_bytes, 0);
    assert!(budget_writer.close_and_drain().await.completed);
    let input = native_fixture::input(23000, AccountingMode::WalletAndCost, None);
    let before = Wallets::get(&database, 7).await.unwrap();
    database.execute_batch("CREATE TRIGGER test_writer_sensitive_summary_failure BEFORE INSERT ON request_sensitive_content_summary BEGIN SELECT RAISE(ABORT,'synthetic writer summary failure'); END;").await.unwrap();
    let failed_writer =
        EvidenceWriter::with_config_and_sink(database.runtime(), Default::default(), sink.clone());
    assert!(failed_writer.admit_input(input.clone()).await.accepted());
    let fault = failed_writer.flush().await.unwrap();
    assert_eq!(fault.gaps, 1);
    assert_eq!(failed_writer.snapshot().permanent_failures, 1);
    assert_eq!(failed_writer.snapshot().buffered_bytes, 0);
    assert_eq!(Wallets::get(&database, 7).await.unwrap(), before);
    assert!(matches!(
        load_terminal(&database, &request_id).await,
        Err(
            cyder_database::terminal_v24::TerminalStoreV24Error::Database(
                diesel::result::Error::NotFound
            )
        )
    ));
    assert!(sink.0.lock().unwrap().is_empty());
    assert!(
        cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
            &database,
            request_id.clone()
        )
        .await
        .unwrap()
        .is_none()
    );
    #[derive(diesel::QueryableByName)]
    struct RetiredTableCount {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        count: i64,
    }
    let retired = cyder_database::test_support::SqliteFixtureConnection::connect(database.database_url()).unwrap()
        .get_result::<RetiredTableCount>("SELECT COUNT(*) AS count FROM sqlite_master WHERE type='table' AND name IN ('request_diagnostic_context','request_transform_issue_projection','request_transform_segment_projection')")
        .unwrap();
    assert_eq!(retired.count, 0);
    assert!(failed_writer.close_and_drain().await.completed);
    database
        .execute_batch("DROP TRIGGER test_writer_sensitive_summary_failure")
        .await
        .unwrap();
    let writer = EvidenceWriter::with_config_and_sink(
        database.runtime(),
        EvidenceWriterConfig {
            max_buffered_bytes: exact_bytes,
            ..Default::default()
        },
        sink.clone(),
    );
    assert!(writer.admit_input(input.clone()).await.accepted());
    assert_eq!(writer.flush().await.unwrap().inserted, 1);
    assert!(writer.admit_input(input.clone()).await.accepted());
    let replay = writer.flush().await.unwrap();
    assert_eq!(replay.inserted, 1);
    assert_eq!(replay.already_persisted, 1);
    // A same-pair retry returns the committed result before examining its body.
    assert!(writer.admit_input(absent).await.accepted());
    let retry = writer.flush().await.unwrap();
    assert_eq!(retry.already_persisted, 2);
    assert_eq!(retry.conflicts, 0);
    // A reused UUID paired with a different record id remains a conflict.
    let other = native_fixture::input(23001, AccountingMode::WalletAndCost, None);
    let mut graph = other.terminal().input().clone();
    graph.record.request_id = RequestRecordId::parse(&request_id).unwrap();
    let conflict = TerminalRequestInputV24::new(
        cyder_domain::request_evidence::v24::TerminalRecordV24::try_new(graph).unwrap(),
        other.rated().clone(),
        other.pricing().cloned().map(Box::new),
        Some(native_fixture::sensitive(23001)),
    );
    assert!(writer.admit_input(conflict).await.accepted());
    assert_eq!(writer.flush().await.unwrap().conflicts, 1);
    assert_eq!(writer.snapshot().buffered_bytes, 0);
    assert_eq!(
        cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
            &database, request_id
        )
        .await
        .unwrap(),
        Some(summary)
    );
    let contexts = sink.0.lock().unwrap();
    assert_eq!(contexts.len(), 3);
    assert!(
        contexts
            .iter()
            .all(|c| c.credit_account.is_none() && c.user_account.is_none())
    );
    assert!(
        contexts
            .iter()
            .all(|c| c.native_wallet.as_ref().unwrap().user_id() == 7)
    );
    drop(contexts);
    let wallet = Wallets::get(&database, 7).await.unwrap();
    assert_eq!(wallet.revision(), 1);
    assert_eq!(wallet.amounts().available(), -5);
    assert_eq!(wallet.amounts().consumed(), 10);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}
