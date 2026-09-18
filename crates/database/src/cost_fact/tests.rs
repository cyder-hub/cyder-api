use super::*;
use cyder_domain::{
    channel::{
        ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity, ChannelType,
        FrozenChannelApiIdentity, FrozenChannelApiIdentityInput,
    },
    cost::{
        rate_card::{
            ChargeTrigger, CurrencyCode, PriceBandV1, PriceItemV1, PriceProfileV1,
            PricingPayloadV1, ValidatedPricingPayloadV1,
        },
        rating::{
            CostFactLine, MoneyPicos, RateCardBindingSnapshot, RateCardVersionSnapshot,
            RatingContextSnapshot, RatingContextState, RatingStatus, SelectedPriceProfile,
        },
    },
    enums::ModelKind,
    usage::{UsageEvidenceSource, UsageMeter},
};

fn resolved_context() -> RatingContextSnapshot {
    let pricing = ValidatedPricingPayloadV1::try_new(
        ModelKind::Chat,
        PricingPayloadV1 {
            standard: Some(PriceProfileV1 {
                base: PriceBandV1 {
                    min_total_input_tokens: 0,
                    items: vec![PriceItemV1 {
                        meter: UsageMeter::RequestCount,
                        amount_picos: 0,
                        pricing_quantity: 1,
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    let version = RateCardVersionSnapshot::try_new(
        9,
        10,
        1,
        ModelKind::Chat,
        CurrencyCode::parse("USD").unwrap(),
        1_000,
        pricing,
    )
    .unwrap();
    RatingContextSnapshot::try_new(
        2_000,
        FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
            provider_id: 1,
            provider_version_id: 11,
            model_id: 2,
            model_version_id: 22,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses,
            },
            request_contract: ApiRequestContractId::Responses,
            rules_version: CHANNEL_RULES_VERSION,
        })
        .unwrap(),
        Some(RateCardBindingSnapshot::try_new(2, 4, 9).unwrap()),
        Some(version),
        None,
        RatingContextState::Resolved,
    )
    .unwrap()
}

fn rated_fact(byte: u8) -> CostFactDraft {
    let context = resolved_context();
    CostFactDraft::try_new(
        RatingStatus::Rated,
        Some(context),
        Some(MoneyPicos::try_new(CurrencyCode::parse("USD").unwrap(), 0).unwrap()),
        None,
        vec![CostFactLine {
            ordinal: 0,
            meter: UsageMeter::RequestCount,
            usage_quantity: Some(1),
            usage_source: Some(UsageEvidenceSource::DerivedExact),
            price_profile: SelectedPriceProfile::Standard,
            band_ordinal: 0,
            band_min_total_input_tokens: 0,
            price_item_ordinal: 0,
            quoted_amount_picos: 0,
            pricing_quantity: 1,
            charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            trigger_matched: Some(true),
            adjustment_factor_ppm: 1_000_000,
            currency: CurrencyCode::parse("USD").unwrap(),
            unadjusted_amount_picos: 0,
            amount_picos: 0,
        }],
        vec![],
        RatingFingerprint::from_bytes([byte; 32]),
    )
    .unwrap()
}

#[test]
fn terminal_row_round_trips_through_typed_detail() {
    let fact = rated_fact(7);
    let row = encode_aggregate(41, 3_000, &fact).unwrap();
    assert_eq!(row.input_fingerprint, vec![7; 32]);
    assert_eq!(row.detail_sha256.len(), 32);
    assert_eq!(row.fact_schema_version, 3);
    assert_eq!(row.detail_schema_version, 2);
    assert_eq!(row.pricing_engine_version, 3);
    assert_eq!(row.rate_card_id, Some(9));
    assert_eq!(row.rate_card_version_id, Some(10));
    assert_eq!(row.selected_price_profile.as_deref(), Some("STANDARD"));
    let persisted = decode_aggregate(row).unwrap();
    assert_eq!(persisted.request_record_id, 41);
    assert_eq!(persisted.created_at, 3_000);
    assert_eq!(persisted.fact.status(), fact.status());
    assert_eq!(persisted.fact.input_fingerprint(), fact.input_fingerprint());
    assert_eq!(
        persisted.fact.context().unwrap().channel_api,
        fact.context().unwrap().channel_api()
    );
    assert!(has_same_input_fingerprint(&persisted, &rated_fact(7)));
    assert!(!has_same_input_fingerprint(&persisted, &rated_fact(8)));
}

#[test]
fn terminal_row_rejects_hash_and_hot_projection_tampering() {
    let mut bad_hash = encode_aggregate(41, 3_000, &rated_fact(7)).unwrap();
    bad_hash.detail_sha256 = vec![0; 32];
    assert!(decode_aggregate(bad_hash).is_err());

    let mut bad_profile = encode_aggregate(41, 3_000, &rated_fact(7)).unwrap();
    bad_profile.selected_price_profile = Some("PERIODIC_ALTERNATE".to_string());
    assert!(decode_aggregate(bad_profile).is_err());
}

#[test]
fn terminal_row_rejects_retired_cost_fact_versions() {
    for field in 0..3 {
        let mut row = encode_aggregate(41, 3_000, &rated_fact(7)).unwrap();
        match field {
            0 => row.fact_schema_version = 2,
            1 => row.detail_schema_version = 1,
            _ => row.pricing_engine_version = 2,
        }
        assert!(matches!(
            decode_aggregate(row),
            Err(CostFactRepositoryError::Integrity(_))
        ));
    }
}

#[test]
fn terminal_cost_fact_keeps_the_frozen_channel_identity_in_its_detail() {
    let row = encode_aggregate(41, 3_000, &rated_fact(7)).unwrap();
    let payload: serde_json::Value = serde_json::from_str(&row.detail_payload).unwrap();
    assert_eq!(payload["context"]["channel_api"]["provider_version_id"], 11);
    assert_eq!(payload["context"]["channel_api"]["model_version_id"], 22);
    assert_eq!(
        payload["context"]["channel_api"]["api"]["api_id"],
        "responses"
    );
    assert_eq!(
        payload["context"]["channel_api"]["request_contract"],
        "RESPONSES"
    );
    assert!(payload["context"].get("source_id").is_none());
    let persisted = decode_aggregate(row).unwrap();
    let identity = persisted.fact.context().unwrap().channel_api;
    assert_eq!(identity.provider_version_id(), 11);
    assert_eq!(identity.model_version_id(), 22);
    assert_eq!(identity.request_contract(), ApiRequestContractId::Responses);
}
