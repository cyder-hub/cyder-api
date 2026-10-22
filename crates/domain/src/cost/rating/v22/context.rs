use super::*;
use crate::{
    cost::{
        accounting::AccountingMode, pricing_schedule::v2::PricingScheduleVersionV2,
        rate_card::v5::ValidatedPricingPayloadV5,
    },
    fx::FxRatio,
    model::BillingScene,
};

/// The historical wire meter named TEXT includes every modality. New all-
/// modality evidence uses that price only under this explicit producer contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenPriceContractV22 {
    NativeDimensions,
    WireTotals,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageSpecNamespacesV22 {
    pub resolution: Option<String>,
    pub quality: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenRateCardV5 {
    pub(super) version_id: FactIdV22,
    pub(super) currency: MoneyCurrencyV22,
    pub(super) pricing: ValidatedPricingPayloadV5,
    pub(super) schedule: Option<ScheduleReferenceV22>,
    pub(super) pricing_at: i64,
}
impl FrozenRateCardV5 {
    pub fn version_id(&self) -> FactIdV22 {
        self.version_id
    }
    pub fn currency(&self) -> MoneyCurrencyV22 {
        self.currency
    }
    pub fn pricing(&self) -> &ValidatedPricingPayloadV5 {
        &self.pricing
    }
    pub fn schedule(&self) -> Option<&ScheduleReferenceV22> {
        self.schedule.as_ref()
    }
    pub fn pricing_at(&self) -> i64 {
        self.pricing_at
    }
    pub fn try_new(
        version_id: FactIdV22,
        currency: MoneyCurrencyV22,
        pricing: ValidatedPricingPayloadV5,
        effective_from: i64,
        schedule: Option<&PricingScheduleVersionV2>,
        pricing_at: i64,
    ) -> Result<Self, PricingV22Error> {
        if effective_from < 0 || effective_from > pricing_at || pricing_at > MAX_SAFE_INTEGER_V22 {
            return Err(PricingV22Error::InvalidContext("rate card time"));
        }
        let schedule = match (pricing.schedule_id(), schedule) {
            (None, None) => None,
            (Some(id), Some(s))
                if id == s.schedule_id
                    && s.cancelled_at.is_none()
                    && s.effective_from <= pricing_at =>
            {
                let preview = s
                    .preview_at(pricing_at)
                    .map_err(|_| PricingV22Error::InvalidContext("calendar"))?;
                Some(ScheduleReferenceV22 {
                    schedule_version_id: FactIdV22::try_new(s.id)
                        .map_err(|_| PricingV22Error::InvalidContext("calendar id"))?,
                    matched: preview.matched,
                })
            }
            _ => return Err(PricingV22Error::InvalidContext("calendar binding")),
        };
        Ok(Self {
            version_id,
            currency,
            pricing,
            schedule,
            pricing_at,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenAdjustmentV22 {
    pub(super) id: FactIdV22,
    pub(super) factor_ppm: u32,
}
impl FrozenAdjustmentV22 {
    pub fn id(&self) -> FactIdV22 {
        self.id
    }
    pub fn factor_ppm(&self) -> u32 {
        self.factor_ppm
    }
    pub fn try_new(id: FactIdV22, factor_ppm: u32) -> Result<Self, PricingV22Error> {
        if factor_ppm > 10_000_000 {
            return Err(PricingV22Error::InvalidContext("adjustment factor"));
        }
        Ok(Self { id, factor_ppm })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerPricingDraftV22 {
    pub model_version_id: FactIdV22,
    pub billing_profile_version_id: FactIdV22,
    pub scene: BillingScene,
    pub mode: AccountingMode,
    pub card: Option<FrozenRateCardV5>,
    pub adjustment: Option<FrozenAdjustmentV22>,
    pub token_contract: TokenPriceContractV22,
    pub image_namespaces: ImageSpecNamespacesV22,
    pub dispatch_issues: Vec<PricingIssueV22>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenOwnerPricingV22(pub(super) OwnerPricingDraftV22);
impl FrozenOwnerPricingV22 {
    /// Read-only values for first-write historical reference validation.
    pub fn draft(&self) -> &OwnerPricingDraftV22 {
        &self.0
    }
    pub fn try_new(draft: OwnerPricingDraftV22) -> Result<Self, PricingV22Error> {
        if draft
            .card
            .as_ref()
            .is_some_and(|c| c.pricing.scene() != draft.scene)
            || draft.dispatch_issues.len() > MAX_PRICING_ISSUES_V22
            || draft
                .dispatch_issues
                .iter()
                .any(|i| i.at_dispatch.is_none())
            || [
                &draft.image_namespaces.resolution,
                &draft.image_namespaces.quality,
            ]
            .into_iter()
            .flatten()
            .any(|s| s.is_empty() || s.len() > crate::usage::v2::MAX_IMAGE_SPEC_LABEL_BYTES)
        {
            return Err(PricingV22Error::InvalidContext("owner pricing contract"));
        }
        Ok(Self(draft))
    }
}

/// One already-committed USD/CNY fact is read before dispatch and shared by all
/// uses. There is no missing/predefined/refresh-later conversion variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrozenRequestFxV22 {
    pub(super) fact_id: FactIdV22,
    pub(super) ratio: FxRatio,
    pub(super) effective_at: i64,
}
impl FrozenRequestFxV22 {
    pub fn fact_id(self) -> FactIdV22 {
        self.fact_id
    }
    pub fn ratio(self) -> FxRatio {
        self.ratio
    }
    pub fn effective_at(self) -> i64 {
        self.effective_at
    }
    /// The repository selects the committed latest eligible fact exactly once;
    /// this adapter freezes it without selecting another rate at settlement.
    pub fn from_fact(
        fact: &crate::fx::v2::FxRateFactV2,
        pricing_at: i64,
    ) -> Result<Self, PricingV22Error> {
        if !(0..=MAX_SAFE_INTEGER_V22).contains(&pricing_at) || !fact.is_effective_at(pricing_at) {
            return Err(PricingV22Error::InvalidContext("FX eligibility"));
        }
        Self::try_new(
            FactIdV22::try_new(fact.id())
                .map_err(|_| PricingV22Error::InvalidContext("FX identity"))?,
            fact.candidate().ratio(),
            fact.effective_at(),
        )
    }

    pub fn try_new(
        fact_id: FactIdV22,
        usd_to_cny: FxRatio,
        effective_at: i64,
    ) -> Result<Self, PricingV22Error> {
        if !(0..=MAX_SAFE_INTEGER_V22).contains(&effective_at) {
            return Err(PricingV22Error::InvalidContext("FX time"));
        }
        Ok(Self {
            fact_id,
            ratio: usd_to_cny,
            effective_at,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenRequestPricingV22 {
    pub(super) pricing_at: i64,
    pub(super) primary: FrozenOwnerPricingV22,
    pub(super) tool: Option<FrozenOwnerPricingV22>,
    pub(super) wallet_currency: Option<MoneyCurrencyV22>,
    pub(super) fx: FrozenRequestFxV22,
}
impl FrozenRequestPricingV22 {
    pub fn owned_size_bytes(&self) -> Result<usize, EvidenceV22Error> {
        let mut size = crate::request_evidence::v22::memory::OwnedBytesV22::new::<Self>();
        for owner in std::iter::once(&self.primary).chain(self.tool.iter()) {
            if let Some(card) = &owner.0.card {
                size.add(card.pricing.owned_size_bytes()?)?;
            }
            for namespace in [
                &owner.0.image_namespaces.resolution,
                &owner.0.image_namespaces.quality,
            ]
            .into_iter()
            .flatten()
            {
                size.string(namespace)?;
            }
            size.issues(&owner.0.dispatch_issues)?;
        }
        Ok(size.finish())
    }
    pub fn pricing_at(&self) -> i64 {
        self.pricing_at
    }
    pub fn primary(&self) -> &FrozenOwnerPricingV22 {
        &self.primary
    }
    pub fn tool(&self) -> Option<&FrozenOwnerPricingV22> {
        self.tool.as_ref()
    }
    pub fn wallet_currency(&self) -> Option<MoneyCurrencyV22> {
        self.wallet_currency
    }
    pub fn fx(&self) -> FrozenRequestFxV22 {
        self.fx
    }
    pub fn try_new(
        pricing_at: i64,
        primary: FrozenOwnerPricingV22,
        tool: Option<FrozenOwnerPricingV22>,
        wallet_currency: Option<MoneyCurrencyV22>,
        fx: FrozenRequestFxV22,
    ) -> Result<Self, PricingV22Error> {
        if !(0..=MAX_SAFE_INTEGER_V22).contains(&pricing_at)
            || fx.effective_at > pricing_at
            || primary.0.scene == BillingScene::HostedImageTool
            || tool
                .as_ref()
                .is_some_and(|t| t.0.scene != BillingScene::HostedImageTool)
            || std::iter::once(&primary).chain(tool.iter()).any(|o| {
                o.0.card
                    .as_ref()
                    .is_some_and(|c| c.pricing_at != pricing_at)
            })
            || std::iter::once(&primary)
                .chain(tool.iter())
                .any(|o| o.0.mode.requires_wallet())
                && wallet_currency.is_none()
        {
            return Err(PricingV22Error::InvalidContext(
                "request context, FX or wallet",
            ));
        }
        Ok(Self {
            pricing_at,
            primary,
            tool,
            wallet_currency,
            fx,
        })
    }
}
