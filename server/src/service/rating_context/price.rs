//! Validated current selection and its immutable calculation input.
use cyder_domain::{
    cost::{
        pricing_schedule::PricingScheduleVersion,
        rate_card::{CurrencyCode, SelectedPriceProfile, ValidatedPricingPayload},
        rating::{FrozenAdjustment, FrozenRateCard},
    },
    model::BillingScene,
    request_evidence::facts::{FactId, MoneyCurrency, PricingIssue, ScheduleReference},
};

pub(crate) fn money_currency(currency: &CurrencyCode) -> Result<MoneyCurrency, &'static str> {
    match currency.as_str() {
        "USD" => Ok(MoneyCurrency::Usd),
        "CNY" => Ok(MoneyCurrency::Cny),
        _ => Err("unsupported pricing currency"),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedRateCard {
    root_id: i64,
    schedule_version: Option<Box<PricingScheduleVersion>>,
    version_id: i64,
    effective_from: i64,
    currency: CurrencyCode,
    pricing: ValidatedPricingPayload,
    schedule: Option<ScheduleReference>,
    pricing_at: i64,
    frozen: FrozenRateCard,
}
impl ResolvedRateCard {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn try_new(
        rate_card_id: i64,
        version_id: i64,
        effective_from: i64,
        currency: CurrencyCode,
        pricing: ValidatedPricingPayload,
        schedule: Option<&PricingScheduleVersion>,
        scene: BillingScene,
        pricing_at: i64,
    ) -> Result<Self, &'static str> {
        if rate_card_id <= 0 || pricing.scene() != scene {
            return Err("invalid price binding");
        }
        let frozen = FrozenRateCard::try_new(
            FactId::try_new(version_id).map_err(|_| "invalid price identity")?,
            money_currency(&currency)?,
            pricing.clone(),
            effective_from,
            schedule,
            pricing_at,
        )
        .map_err(|_| "invalid price selection")?;
        let schedule_version = schedule.cloned().map(Box::new);
        let schedule = frozen.schedule().cloned();
        Ok(Self {
            root_id: rate_card_id,
            schedule_version,
            version_id,
            effective_from,
            currency,
            pricing,
            schedule,
            pricing_at,
            frozen,
        })
    }
    pub(crate) fn at(&self, pricing_at: i64) -> Result<Self, &'static str> {
        Self::try_new(
            self.root_id,
            self.version_id,
            self.effective_from,
            self.currency.clone(),
            self.pricing.clone(),
            self.schedule_version.as_deref(),
            self.pricing.scene(),
            pricing_at,
        )
    }
    pub(crate) fn frozen(&self) -> FrozenRateCard {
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
    pub(crate) fn pricing(&self) -> &ValidatedPricingPayload {
        &self.pricing
    }
    pub(crate) fn pricing_at(&self) -> i64 {
        self.pricing_at
    }
    pub(crate) fn schedule(&self) -> Option<&ScheduleReference> {
        self.schedule.as_ref()
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FrozenValuationPrice {
    pub(crate) rate_card: ResolvedRateCard,
    pub(crate) adjustment: Option<FrozenAdjustment>,
    pub(crate) dispatch_price_issues: Vec<PricingIssue>,
}
impl FrozenValuationPrice {
    pub(crate) fn version_id(&self) -> i64 {
        self.rate_card.version_id()
    }
    pub(crate) fn currency(&self) -> &CurrencyCode {
        self.rate_card.currency()
    }
    pub(crate) fn schedule(&self) -> Option<&ScheduleReference> {
        self.rate_card.schedule()
    }
    pub(crate) fn selected_profile(&self) -> Result<SelectedPriceProfile, &'static str> {
        self.rate_card
            .pricing()
            .selected_profile(self.schedule().map(|s| s.matched))
            .map(|(kind, _)| kind)
            .map_err(|_| "invalid selected profile")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::cost::pricing_schedule::*;
    use serde_json::json;
    fn profile(amount: i64) -> serde_json::Value {
        json!({"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":amount},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]})
    }
    #[test]
    fn final_clock_rebuild_keeps_card_identity_and_rejects_a_card_from_the_future() {
        let payload = ValidatedPricingPayload::try_new(
            BillingScene::Conversation,
            None,
            serde_json::from_value(json!({"standard":profile(10)})).unwrap(),
        )
        .unwrap();
        let selected = ResolvedRateCard::try_new(
            10,
            11,
            20,
            CurrencyCode::parse("USD").unwrap(),
            payload,
            None,
            BillingScene::Conversation,
            100,
        )
        .unwrap();
        let final_selection = selected.at(200).unwrap();
        assert_eq!(final_selection.version_id(), 11);
        assert_eq!(final_selection.pricing(), selected.pricing());
        assert_eq!(final_selection.pricing_at(), 200);
        assert_eq!(final_selection.frozen().pricing_at(), 200);
        assert!(selected.at(19).is_err());
    }
    #[test]
    fn synchronous_reselection_uses_the_saved_calendar_version_and_the_actual_clock() {
        let calendar = ValidatedPricingSchedule::try_new(PricingSchedulePayload {
            timezone: "UTC".into(),
            rules: vec![BaseRule {
                rule_key: "morning".into(),
                name: "Morning".into(),
                day_kind: BaseDayKind::EveryDay,
                intervals: vec![MinuteInterval {
                    start_minute: 0,
                    end_minute: 720,
                }],
            }],
            include_dates: vec![],
            exclude_dates: vec![],
        })
        .unwrap();
        let version = PricingScheduleVersion {
            id: 71,
            schedule_id: 70,
            effective_from: 1,
            created_at: 1,
            cancelled_at: None,
            cancellation_reason: None,
            canonical_payload: calendar.canonical().into(),
        };
        let payload=ValidatedPricingPayload::try_new(BillingScene::Conversation,Some(70),
            serde_json::from_value(json!({"scheduled":{"default_profile":profile(10),"alternate_profile":profile(20)}})).unwrap()).unwrap();
        let selected = ResolvedRateCard::try_new(
            10,
            11,
            1,
            CurrencyCode::parse("USD").unwrap(),
            payload,
            Some(&version),
            BillingScene::Conversation,
            1,
        )
        .unwrap();
        assert!(selected.schedule().unwrap().matched);
        let at_noon = selected.at(43_200_001).unwrap();
        assert_eq!(at_noon.pricing_at(), 43_200_001);
        assert!(!at_noon.schedule().unwrap().matched);
        assert_eq!(at_noon.schedule().unwrap().schedule_version_id.get(), 71);
        assert!(selected.schedule().unwrap().matched);
    }
}
