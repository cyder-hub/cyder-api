use super::*;
use crate::{
    channel::{ApiRequestContractId, ChannelApiId, ChannelApiIdentity, ChannelType},
    cost::{
        pricing_schedule::{
            BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PRICING_SCHEDULE_SCHEMA_VERSION,
            PricingSchedulePayloadV1, PricingScheduleVersionV1, ValidatedPricingScheduleV1,
        },
        rate_card::{
            ChargeTrigger,
            v2::{PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2, UnitPriceV2},
            v3::{PricingPayloadV3, ScheduledPricingV3, ValidatedPricingPayloadV3},
        },
        rating::v5::{
            ComponentBillingContextV4, ComponentRatingContextV4, FrozenRateCardAny,
            FrozenRateCardV3,
        },
    },
    credit::AccountCurrency,
    enums::{DownstreamProtocol, RequestOperation},
    model::BillingScene,
    request_evidence::v17::{
        CreditAccountSnapshotV17, EvidenceTerminalStageV17, EvidenceTerminalV17,
        ExecutionSnapshotV17,
    },
    usage::v2::{
        RequestUsageObservation, TOKEN_INPUT_STANDARD, UsageAccountingRole, UsageComponentIdentity,
        UsageComponentObservation, UsageComponentRole, UsageFactFinality,
        UsageObservationSemantics, UsageProducerProfileV2, UsageQuantitySource,
    },
};
use chrono::DateTime;

const REQUEST_ID: &str = "7a24ee24-6268-47f0-89ce-e76e501ef101";
fn at(value: &str) -> i64 {
    DateTime::parse_from_rfc3339(value)
        .unwrap()
        .timestamp_millis()
}
fn currency() -> CurrencyCode {
    CurrencyCode::parse("USD").unwrap()
}
fn identity() -> UsageComponentIdentity {
    UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::Conversation,
        10,
        20,
        30,
        "public",
        "native",
    )
    .unwrap()
}

fn usage() -> RequestUsageFact {
    let mut component =
        UsageComponentObservation::new(identity(), UsageProducerProfileV2::ResponsesConversation)
            .unwrap();
    component
        .observe_quantity(
            TOKEN_INPUT_STANDARD,
            0,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::Absolute,
        )
        .unwrap();
    let mut request = RequestUsageObservation::default();
    request.add_component(component).unwrap();
    request.freeze(UsageFactFinality::Final).unwrap()
}

fn schedule(version_id: i64, start_minute: u16, end_minute: u16) -> PricingScheduleVersionV1 {
    let payload = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "Asia/Shanghai".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "workday".into(),
            name: "Workday".into(),
            day_kind: BaseDayKindV1::MondayToFriday,
            intervals: vec![MinuteIntervalV1 {
                start_minute,
                end_minute,
            }],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    })
    .unwrap();
    PricingScheduleVersionV1 {
        id: version_id,
        schedule_id: 50,
        version_no: version_id - 100,
        effective_from: at("2026-09-20T00:00:00Z"),
        created_at: at("2026-09-19T00:00:00Z"),
        cancelled_at: None,
        cancellation_reason: None,
        schema_version: PRICING_SCHEDULE_SCHEMA_VERSION,
        canonical_payload: payload.canonical().to_owned(),
        payload_digest: payload.digest(),
    }
}

fn profile(amount: i64) -> PriceProfileV2 {
    PriceProfileV2 {
        tier_basis: None,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![PriceItemV2 {
                selector: PriceSelectorV2::RequestCount,
                unit_price: UnitPriceV2::Flat {
                    amount_picos: amount,
                    pricing_quantity: 1,
                },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: vec![],
    }
}

fn context(schedule: &PricingScheduleVersionV1) -> RatingContextV4 {
    let pricing = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile: profile(100),
                alternate_profile: profile(60),
                schedule_id: 50,
            }),
        },
    )
    .unwrap();
    let card = FrozenRateCardV3::try_new(
        40,
        41,
        1,
        at("2026-09-01T00:00:00Z"),
        currency(),
        pricing,
        Some(schedule),
        BillingScene::Conversation,
        at("2026-09-23T02:00:00Z"),
    )
    .unwrap();
    RatingContextV4::try_new(
        REQUEST_ID,
        at("2026-09-23T02:00:00Z"),
        currency(),
        vec![ComponentRatingContextV4 {
            identity: identity(),
            billing: ComponentBillingContextV4::Metered {
                rate_card: Some(FrozenRateCardAny::V3(card)),
                adjustment: None,
            },
            fx: Some(crate::cost::rating::v4::FrozenFxConversionV2::identity(
                currency(),
            )),
        }],
    )
    .unwrap()
}

fn record(execution: Option<ExecutionSnapshotV17>) -> RequestRecordV17 {
    let dispatched = execution.is_some();
    RequestRecordV17 {
        request_id: RequestRecordId::parse(REQUEST_ID).unwrap(),
        api_key_id: 7,
        operation: RequestOperation::Conversation,
        downstream_protocol: DownstreamProtocol::Responses,
        execution,
        terminal: EvidenceTerminalV17 {
            status: if dispatched {
                EvidenceTerminalStatusV17::Succeeded
            } else {
                EvidenceTerminalStatusV17::Rejected
            },
            stage: if dispatched {
                EvidenceTerminalStageV17::DownstreamDelivery
            } else {
                EvidenceTerminalStageV17::PreDispatch
            },
            downstream_formed: dispatched,
        },
    }
}

fn input(schedule: &PricingScheduleVersionV1) -> EvidenceEnvelopeV18Input {
    let usage = usage();
    let context = context(schedule);
    let cost = rate_cost_fact_v5(&usage, &context).unwrap();
    let terminal_credit = TerminalCreditSettlementDraftV2::from_cost_fact(
        7,
        8,
        AccountCurrency::Usd,
        cost.calculation_fact(),
        context.calculation_context(),
    )
    .unwrap();
    EvidenceEnvelopeV18Input {
        request_record: record(Some(ExecutionSnapshotV17 {
            actual_api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses,
            },
            request_contract: ApiRequestContractId::Responses,
            components: vec![identity()],
            credit: Some(CreditAccountSnapshotV17 {
                api_key_id: 7,
                credit_account_id: 8,
                account_currency: AccountCurrency::Usd,
                verified_at: at("2026-09-23T01:59:59Z"),
            }),
            dispatched_at: at("2026-09-23T02:00:00Z"),
        })),
        usage_fact: usage,
        rating_context: Some(context),
        cost_fact: Some(cost),
        terminal_credit,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    }
}

#[test]
fn v18_envelope_validates_and_hashes_frozen_schedule_identity_and_cost() {
    let matching = schedule(101, 540, 720);
    let missing = schedule(102, 840, 1080);
    let first = EvidenceEnvelopeV18::try_new(input(&matching)).unwrap();
    let second = EvidenceEnvelopeV18::try_new(input(&missing)).unwrap();
    assert_eq!(
        first.cost_fact().unwrap().components()[0].cost.lines[0].amount_picos,
        60
    );
    assert_eq!(
        second.cost_fact().unwrap().components()[0].cost.lines[0].amount_picos,
        100
    );
    assert_eq!(
        first
            .terminal_credit()
            .unwrap()
            .settlement
            .converted_amount_picos,
        Some(60)
    );
    assert_eq!(
        second
            .terminal_credit()
            .unwrap()
            .settlement
            .converted_amount_picos,
        Some(100)
    );
    assert_ne!(first.content_digest(), second.content_digest());
    assert!(String::from_utf8_lossy(second.canonical_bytes()).contains("\"version_id\":102"));
    assert_eq!(
        first.content_digest(),
        EvidenceEnvelopeV18::try_new(input(&matching))
            .unwrap()
            .content_digest()
    );
}

#[test]
fn v18_rejects_repriced_cost_and_credit_instead_of_reselecting_latest_schedule() {
    let matching = schedule(101, 540, 720);
    let missing = schedule(102, 840, 1080);
    let mut forged = input(&matching);
    forged.cost_fact = input(&missing).cost_fact;
    assert_eq!(
        EvidenceEnvelopeV18::try_new(forged),
        Err(EvidenceV18Error::CostFactMismatch)
    );
    let mut forged = input(&matching);
    forged.terminal_credit = input(&missing).terminal_credit;
    assert_eq!(
        EvidenceEnvelopeV18::try_new(forged),
        Err(EvidenceV18Error::CreditSettlementMismatch)
    );
}

#[test]
fn v18_pre_dispatch_rejection_has_no_false_financial_reference() {
    let valid = EvidenceEnvelopeV18Input {
        request_record: record(None),
        usage_fact: RequestUsageFact::not_applicable(),
        rating_context: None,
        cost_fact: None,
        terminal_credit: None,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    };
    assert!(EvidenceEnvelopeV18::try_new(valid.clone()).is_ok());
    let mut forged = valid;
    forged.rating_context = Some(context(&schedule(101, 540, 720)));
    assert_eq!(
        EvidenceEnvelopeV18::try_new(forged),
        Err(EvidenceV18Error::PreDispatchGraphInvalid)
    );
}
