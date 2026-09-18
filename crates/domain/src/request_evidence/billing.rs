//! Independent current billing snapshot, frozen at the actual dispatch instant.

use serde::Serialize;
use thiserror::Error;

use super::{BillingCreditSnapshot, BillingFxSnapshot, RequestRecord};
use crate::{
    cost::rating::{RatingContextSnapshot, RatingContextState},
    enums::BillingMode,
};

pub const BILLING_CONTEXT_SCHEMA_VERSION: u16 = 2;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BillingContextSnapshot {
    schema_version: u16,
    pricing_at: i64,
    billing_mode: BillingMode,
    rating_context: Option<RatingContextSnapshot>,
    fx: Option<BillingFxSnapshot>,
    credit: Option<BillingCreditSnapshot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("current frozen billing context is inconsistent")]
pub struct BillingContextValidationError;

impl BillingContextSnapshot {
    pub fn try_new(
        pricing_at: i64,
        billing_mode: BillingMode,
        rating_context: Option<RatingContextSnapshot>,
        fx: Option<BillingFxSnapshot>,
        credit: Option<BillingCreditSnapshot>,
    ) -> Result<Self, BillingContextValidationError> {
        if pricing_at < 0 {
            return Err(BillingContextValidationError);
        }
        match billing_mode {
            BillingMode::Free if rating_context.is_none() && fx.is_none() && credit.is_none() => {}
            BillingMode::Metered => {
                let (Some(rating), Some(fx), Some(credit)) = (&rating_context, &fx, &credit) else {
                    return Err(BillingContextValidationError);
                };
                let Some(version) = rating.version() else {
                    return Err(BillingContextValidationError);
                };
                if rating.pricing_at() != pricing_at
                    || rating.state() != RatingContextState::Resolved
                    || fx.validate_at(pricing_at).is_err()
                    || fx.source_currency != *version.currency()
                    || fx.account_currency.as_str() != credit.facts.currency.as_str()
                    || credit.facts.account_id <= 0
                    || credit.facts.api_key_id <= 0
                    || credit.facts.revision.projection < 0
                    || credit.facts.revision.account < 0
                    || credit.facts.consumed_amount_picos < 0
                    || credit.facts.updated_at < 0
                    || credit.verified_at < credit.facts.updated_at
                    || credit.verified_at > pricing_at
                {
                    return Err(BillingContextValidationError);
                }
            }
            _ => return Err(BillingContextValidationError),
        }
        Ok(Self {
            schema_version: BILLING_CONTEXT_SCHEMA_VERSION,
            pricing_at,
            billing_mode,
            rating_context,
            fx,
            credit,
        })
    }

    /// Cross-fact ownership is checked again when terminal evidence is admitted.
    pub fn validate_for_record(
        &self,
        record: &RequestRecord,
    ) -> Result<(), BillingContextValidationError> {
        if record.timing().upstream_request_sent_at != Some(self.pricing_at) {
            return Err(BillingContextValidationError);
        }
        if let Some(rating) = &self.rating_context {
            let Some(api) = record
                .target()
                .and_then(|target| target.channel_api.as_ref())
            else {
                return Err(BillingContextValidationError);
            };
            if rating.channel_api() != api.identity()
                || self
                    .credit
                    .as_ref()
                    .is_none_or(|credit| credit.facts.api_key_id != record.api_key().id)
            {
                return Err(BillingContextValidationError);
            }
        }
        Ok(())
    }

    pub const fn schema_version(&self) -> u16 {
        self.schema_version
    }
    pub const fn pricing_at(&self) -> i64 {
        self.pricing_at
    }
    pub const fn billing_mode(&self) -> BillingMode {
        self.billing_mode
    }
    pub fn rating_context(&self) -> Option<&RatingContextSnapshot> {
        self.rating_context.as_ref()
    }
    pub fn fx(&self) -> Option<&BillingFxSnapshot> {
        self.fx.as_ref()
    }
    pub fn credit(&self) -> Option<&BillingCreditSnapshot> {
        self.credit.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::{
            rate_card::{
                ChargeTrigger, CurrencyCode, PriceBandV1, PriceItemV1, PriceProfileV1,
                PricingPayloadV1, ValidatedPricingPayloadV1,
            },
            rating::{RateCardBindingSnapshot, RateCardVersionSnapshot},
        },
        credit::AccountCurrency,
        enums::CreditAccountStatus,
        fx::FxRatio,
        request_evidence::{BillingCreditFacts, BillingCreditRevision},
        usage::UsageMeter,
    };

    fn record() -> RequestRecord {
        RequestRecord::try_new(super::super::record::tests::input()).unwrap()
    }

    fn rating() -> RatingContextSnapshot {
        let record = record();
        let identity = record
            .target()
            .unwrap()
            .channel_api
            .as_ref()
            .unwrap()
            .identity();
        let pricing = ValidatedPricingPayloadV1::try_new(
            crate::enums::ModelKind::Chat,
            PricingPayloadV1 {
                standard: Some(PriceProfileV1 {
                    base: PriceBandV1 {
                        min_total_input_tokens: 0,
                        items: vec![PriceItemV1 {
                            meter: UsageMeter::RequestCount,
                            amount_picos: 5,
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
            crate::enums::ModelKind::Chat,
            CurrencyCode::parse("USD").unwrap(),
            1,
            pricing,
        )
        .unwrap();
        RatingContextSnapshot::try_new(
            1_001,
            identity,
            Some(RateCardBindingSnapshot::try_new(2, 0, 9).unwrap()),
            Some(version),
            None,
            RatingContextState::Resolved,
        )
        .unwrap()
    }

    fn fx() -> BillingFxSnapshot {
        BillingFxSnapshot {
            source_currency: CurrencyCode::parse("USD").unwrap(),
            account_currency: CurrencyCode::parse("USD").unwrap(),
            ratio: FxRatio::same_currency(),
            fact_id: 6,
            observation_id: 7,
            derivation: None,
            readiness_anchor_only: true,
            provider: None,
            provider_date: None,
            published_at: None,
            fetched_at: 1,
            effective_at: 1,
            created_at: 1,
        }
    }

    fn credit() -> BillingCreditSnapshot {
        BillingCreditSnapshot {
            facts: BillingCreditFacts {
                account_id: 8,
                api_key_id: 3,
                currency: AccountCurrency::Usd,
                status: CreditAccountStatus::Open,
                revision: BillingCreditRevision {
                    projection: 1,
                    account: 1,
                },
                available_amount_picos: 100,
                consumed_amount_picos: 0,
                unknown_exposure_count: 0,
                updated_at: 1,
            },
            verified_at: 1_000,
            in_flight_count: 1,
        }
    }

    #[test]
    fn billing_v2_has_independent_version_and_preserves_frozen_financial_facts() {
        let mut credit = credit();
        let frozen = BillingContextSnapshot::try_new(
            1_001,
            BillingMode::Metered,
            Some(rating()),
            Some(fx()),
            Some(credit.clone()),
        )
        .unwrap();
        frozen.validate_for_record(&record()).unwrap();
        assert_eq!(frozen.schema_version(), 2);
        assert_eq!(frozen.pricing_at(), 1_001);
        assert_eq!(frozen.billing_mode(), BillingMode::Metered);
        assert_eq!(
            frozen.rating_context().unwrap().channel_api(),
            record()
                .target()
                .unwrap()
                .channel_api
                .as_ref()
                .unwrap()
                .identity()
        );
        assert_eq!(frozen.fx().unwrap().fact_id, 6);
        credit.facts.available_amount_picos = -5;
        assert_eq!(credit.facts.available_amount_picos, -5);
        assert_eq!(frozen.credit().unwrap().facts.available_amount_picos, 100);
        let json = serde_json::to_string(&frozen).unwrap();
        assert!(!json.contains("upstream_source_id"));
        assert!(json.contains("\"schema_version\":2"));
    }

    #[test]
    fn free_billing_cannot_carry_metered_snapshot_fields() {
        let free =
            BillingContextSnapshot::try_new(1_001, BillingMode::Free, None, None, None).unwrap();
        free.validate_for_record(&record()).unwrap();
        assert!(free.rating_context().is_none());
        assert!(free.fx().is_none());
        assert!(free.credit().is_none());
        assert!(
            BillingContextSnapshot::try_new(1_001, BillingMode::Free, Some(rating()), None, None)
                .is_err()
        );
        assert!(BillingContextSnapshot::try_new(-1, BillingMode::Free, None, None, None).is_err());
        assert!(
            BillingContextSnapshot::try_new(
                1_001,
                BillingMode::Metered,
                Some(rating()),
                None,
                Some(credit())
            )
            .is_err()
        );
    }

    #[test]
    fn pricing_time_fx_pair_and_credit_temporal_identity_are_validated() {
        for field in 0..5 {
            let mut fx = fx();
            let mut credit = credit();
            let mut pricing_at = 1_001;
            match field {
                0 => pricing_at = 1_002,
                1 => fx.created_at = 1_002,
                2 => fx.account_currency = CurrencyCode::parse("CNY").unwrap(),
                3 => credit.verified_at = 1_002,
                _ => credit.facts.account_id = 0,
            }
            assert!(
                BillingContextSnapshot::try_new(
                    pricing_at,
                    BillingMode::Metered,
                    Some(rating()),
                    Some(fx),
                    Some(credit)
                )
                .is_err()
            );
        }
    }

    #[test]
    fn terminal_record_must_match_entire_frozen_api_and_credit_key_identity() {
        let mut input = super::super::record::tests::input();
        let mut credit = credit();
        credit.facts.api_key_id = 4;
        let invalid = BillingContextSnapshot::try_new(
            1_001,
            BillingMode::Metered,
            Some(rating()),
            Some(fx()),
            Some(credit),
        )
        .unwrap();
        assert!(invalid.validate_for_record(&record()).is_err());
        input.api_key.id = 4;
        invalid
            .validate_for_record(&RequestRecord::try_new(input).unwrap())
            .unwrap();
        let mut foreign = crate::channel::FrozenChannelApiIdentityInput {
            provider_id: 1,
            provider_version_id: 12,
            model_id: 2,
            model_version_id: 22,
            api: crate::channel::ChannelApiIdentity {
                channel_type: crate::channel::ChannelType::Openai,
                api_id: crate::channel::ChannelApiId::Responses,
            },
            request_contract: crate::channel::ApiRequestContractId::Responses,
            rules_version: crate::channel::CHANNEL_RULES_VERSION,
        };
        for field in 0..2 {
            if field == 1 {
                foreign.provider_version_id = 11;
                foreign.model_version_id = 23;
            }
            let original = rating();
            let rating = RatingContextSnapshot::try_new(
                1_001,
                crate::channel::FrozenChannelApiIdentity::try_from(foreign).unwrap(),
                original.binding(),
                original.version().cloned(),
                None,
                RatingContextState::Resolved,
            )
            .unwrap();
            let invalid = BillingContextSnapshot::try_new(
                1_001,
                BillingMode::Metered,
                Some(rating),
                Some(fx()),
                Some(super::tests::credit()),
            )
            .unwrap();
            assert!(invalid.validate_for_record(&record()).is_err());
        }
    }

    #[test]
    fn pricing_wall_instant_cannot_be_reconstructed_from_monotonic_offset() {
        let free =
            BillingContextSnapshot::try_new(1_000, BillingMode::Free, None, None, None).unwrap();
        assert!(free.validate_for_record(&record()).is_err());
    }
}
