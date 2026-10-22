//! Validated native V5 selection plus its immutable domain calculation input.
use cyder_domain::{
    cost::{
        pricing_schedule::v2::PricingScheduleVersionV2,
        rate_card::{
            CurrencyCode,
            v5::{SelectedPriceProfileV5, ValidatedPricingPayloadV5},
        },
        rating::{
            v4::FrozenPricingAdjustmentV2, v7::FrozenScheduleSelectionV2, v22::FrozenRateCardV5,
        },
    },
    model::BillingScene,
    request_evidence::v22::{FactIdV22, MoneyCurrencyV22, PricingIssueV22},
};

pub(crate) fn money_currency(currency: &CurrencyCode) -> Result<MoneyCurrencyV22, &'static str> {
    match currency.as_str() {
        "USD" => Ok(MoneyCurrencyV22::Usd),
        "CNY" => Ok(MoneyCurrencyV22::Cny),
        _ => Err("unsupported pricing currency"),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedRateCardV5 {
    version_id: i64,
    effective_from: i64,
    currency: CurrencyCode,
    pricing: ValidatedPricingPayloadV5,
    schedule: Option<FrozenScheduleSelectionV2>,
    pricing_at: i64,
    frozen: FrozenRateCardV5,
}
impl ResolvedRateCardV5 {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn try_new(
        rate_card_id: i64,
        version_id: i64,
        effective_from: i64,
        currency: CurrencyCode,
        pricing: ValidatedPricingPayloadV5,
        schedule: Option<&PricingScheduleVersionV2>,
        scene: BillingScene,
        pricing_at: i64,
    ) -> Result<Self, &'static str> {
        if rate_card_id <= 0 || pricing.scene() != scene {
            return Err("invalid price binding");
        }
        let frozen = FrozenRateCardV5::try_new(
            FactIdV22::try_new(version_id).map_err(|_| "invalid price identity")?,
            money_currency(&currency)?,
            pricing.clone(),
            effective_from,
            schedule,
            pricing_at,
        )
        .map_err(|_| "invalid price selection")?;
        let schedule = schedule
            .map(|s| FrozenScheduleSelectionV2::from_version(s, pricing_at))
            .transpose()
            .map_err(|_| "invalid calendar selection")?;
        Ok(Self {
            version_id,
            effective_from,
            currency,
            pricing,
            schedule,
            pricing_at,
            frozen,
        })
    }
    pub(crate) fn frozen(&self) -> FrozenRateCardV5 {
        self.frozen.clone()
    }
    pub(crate) fn version_id(&self) -> i64 {
        self.version_id
    }
    pub(crate) fn effective_from(&self) -> i64 {
        self.effective_from
    }
    pub(crate) fn currency(&self) -> &CurrencyCode {
        &self.currency
    }
    pub(crate) fn pricing(&self) -> &ValidatedPricingPayloadV5 {
        &self.pricing
    }
    pub(crate) fn pricing_at(&self) -> i64 {
        self.pricing_at
    }
    pub(crate) fn schedule(&self) -> Option<&FrozenScheduleSelectionV2> {
        self.schedule.as_ref()
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FrozenValuationPriceV5 {
    pub(crate) rate_card: ResolvedRateCardV5,
    pub(crate) adjustment: Option<FrozenPricingAdjustmentV2>,
    pub(crate) dispatch_price_issues: Vec<PricingIssueV22>,
}
impl FrozenValuationPriceV5 {
    pub(crate) fn version_id(&self) -> i64 {
        self.rate_card.version_id()
    }
    pub(crate) fn currency(&self) -> &CurrencyCode {
        self.rate_card.currency()
    }
    pub(crate) fn schedule(&self) -> Option<&FrozenScheduleSelectionV2> {
        self.rate_card.schedule()
    }
    pub(crate) fn selected_profile(&self) -> Result<SelectedPriceProfileV5, &'static str> {
        self.rate_card
            .pricing()
            .selected_profile(self.schedule().map(|s| s.matched))
            .map(|(kind, _)| kind)
            .map_err(|_| "invalid selected profile")
    }
}
