//! Immutable price, adjustment and FX ownership frozen once per dispatch.
use crate::request_evidence::facts::{
    FactId, MAX_PRICING_ISSUES, MAX_SAFE_INTEGER, MoneyCurrency, PricingIssue, ScheduleReference,
};
use crate::{
    cost::{
        accounting::AccountingMode, pricing_schedule::PricingScheduleVersion,
        rate_card::ValidatedPricingPayload,
    },
    fx::FxRatio,
    model::BillingScene,
};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenAccountingProfile {
    pub profile_id: i64,
    pub profile_version_id: i64,
    pub model_id: i64,
    pub scene: BillingScene,
    pub accounting_mode: AccountingMode,
    pub rate_card_id: Option<i64>,
}

impl FrozenAccountingProfile {
    pub fn validate_for(
        &self,
        identity: &crate::usage::observation::UsageComponentIdentity,
    ) -> Result<(), PricingError> {
        if self.profile_id <= 0
            || self.profile_version_id <= 0
            || self.model_id != identity.model_id
            || self.scene != identity.scene
            || self.rate_card_id.is_some_and(|id| id <= 0)
        {
            return Err(PricingError::InvalidContext("accounting profile ownership"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PricingUnavailableReason {
    MissingBinding,
    MissingEffectiveRateCardVersion,
    RateCardUnavailable,
    InvalidRateCard,
    BillingSceneMismatch,
    ScheduleUnavailable,
    MissingEffectiveScheduleVersion,
    PricingAdjustmentUnavailable,
    LookupTimeout,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct KnownDispatchPriceFact {
    pub component_id: u16,
    pub selector: crate::cost::rate_card::PriceSelector,
    pub tier_basis_quantity: Option<u64>,
    pub image_spec: Option<crate::usage::observation::ImageSpec>,
}

/// The historical wire meter named TEXT includes every modality. New all-
/// modality evidence uses that price only under this explicit producer contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenPriceContract {
    NativeDimensions,
    WireTotals,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageSpecNamespaces {
    pub resolution: Option<String>,
    pub quality: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenRateCard {
    pub(super) version_id: FactId,
    pub(super) currency: MoneyCurrency,
    pub(super) pricing: ValidatedPricingPayload,
    pub(super) schedule: Option<ScheduleReference>,
    pub(super) pricing_at: i64,
}
impl FrozenRateCard {
    pub fn version_id(&self) -> FactId {
        self.version_id
    }
    pub fn currency(&self) -> MoneyCurrency {
        self.currency
    }
    pub fn pricing(&self) -> &ValidatedPricingPayload {
        &self.pricing
    }
    pub fn schedule(&self) -> Option<&ScheduleReference> {
        self.schedule.as_ref()
    }
    pub fn pricing_at(&self) -> i64 {
        self.pricing_at
    }
    pub fn try_new(
        version_id: FactId,
        currency: MoneyCurrency,
        pricing: ValidatedPricingPayload,
        effective_from: i64,
        schedule: Option<&PricingScheduleVersion>,
        pricing_at: i64,
    ) -> Result<Self, PricingError> {
        if effective_from < 0 || effective_from > pricing_at || pricing_at > MAX_SAFE_INTEGER {
            return Err(PricingError::InvalidContext("rate card time"));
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
                    .map_err(|_| PricingError::InvalidContext("calendar"))?;
                Some(ScheduleReference {
                    schedule_version_id: FactId::try_new(s.id)
                        .map_err(|_| PricingError::InvalidContext("calendar id"))?,
                    matched: preview.matched,
                })
            }
            _ => return Err(PricingError::InvalidContext("calendar binding")),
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
pub struct FrozenAdjustment {
    pub(super) id: FactId,
    pub(super) factor_permille: u32,
}
impl FrozenAdjustment {
    pub fn id(&self) -> FactId {
        self.id
    }
    pub fn factor_permille(&self) -> u32 {
        self.factor_permille
    }
    pub fn try_new(id: FactId, factor_permille: u32) -> Result<Self, PricingError> {
        if factor_permille > 1_000_000 {
            return Err(PricingError::InvalidContext("adjustment factor"));
        }
        Ok(Self {
            id,
            factor_permille,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerPricingDraft {
    pub model_version_id: FactId,
    pub billing_profile_version_id: FactId,
    pub scene: BillingScene,
    pub mode: AccountingMode,
    pub card: Option<FrozenRateCard>,
    pub adjustment: Option<FrozenAdjustment>,
    pub token_contract: TokenPriceContract,
    pub image_namespaces: ImageSpecNamespaces,
    pub dispatch_issues: Vec<PricingIssue>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenOwnerPricing(
    pub(super) OwnerPricingDraft,
    Option<DiagnosticCostParticipation>,
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticCostParticipation {
    CostDisabled,
    MissingBinding,
    NoEffectiveRateCard,
    Calculate,
    PriceUnavailable(PricingUnavailableReason),
}

impl FrozenOwnerPricing {
    /// Read-only values for first-write historical reference validation.
    pub fn draft(&self) -> &OwnerPricingDraft {
        &self.0
    }
    pub fn try_new(draft: OwnerPricingDraft) -> Result<Self, PricingError> {
        if draft
            .card
            .as_ref()
            .is_some_and(|c| c.pricing.scene() != draft.scene)
            || draft.dispatch_issues.len() > MAX_PRICING_ISSUES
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
            .any(|s| {
                s.is_empty() || s.len() > crate::usage::observation::MAX_IMAGE_SPEC_LABEL_BYTES
            })
        {
            return Err(PricingError::InvalidContext("owner pricing contract"));
        }
        Ok(Self(draft, None))
    }

    pub fn try_for_diagnostic(
        mut draft: OwnerPricingDraft,
        unavailable: Option<PricingUnavailableReason>,
    ) -> Result<Self, PricingError> {
        use DiagnosticCostParticipation::*;
        let participation = if !draft.mode.includes_cost() {
            CostDisabled
        } else {
            match (draft.card.is_some(), unavailable) {
                (true, None) => Calculate,
                (false, Some(PricingUnavailableReason::MissingBinding)) => MissingBinding,
                (false, Some(PricingUnavailableReason::MissingEffectiveRateCardVersion)) => {
                    NoEffectiveRateCard
                }
                (false, Some(reason)) => PriceUnavailable(reason),
                _ => {
                    return Err(PricingError::InvalidContext(
                        "diagnostic price availability",
                    ));
                }
            }
        };
        if participation != Calculate {
            draft.card = None;
            draft.adjustment = None;
            draft.dispatch_issues.clear();
        }
        let mut owner = Self::try_new(draft)?;
        owner.1 = Some(participation);
        Ok(owner)
    }

    pub fn diagnostic_participation(&self) -> Option<DiagnosticCostParticipation> {
        self.1
    }

    pub fn includes_cost(&self) -> bool {
        match self.1 {
            None => self.0.mode.includes_cost(),
            Some(
                DiagnosticCostParticipation::Calculate
                | DiagnosticCostParticipation::PriceUnavailable(_),
            ) => true,
            Some(
                DiagnosticCostParticipation::CostDisabled
                | DiagnosticCostParticipation::MissingBinding
                | DiagnosticCostParticipation::NoEffectiveRateCard,
            ) => false,
        }
    }

    pub fn requires_wallet(&self) -> bool {
        self.1.is_none() && self.0.mode.requires_wallet()
    }
}

/// One already-committed USD/CNY fact is read before dispatch and shared by all
/// uses. There is no missing/predefined/refresh-later conversion variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrozenRequestFx {
    pub(super) fact_id: FactId,
    pub(super) ratio: FxRatio,
    pub(super) effective_at: i64,
}
impl FrozenRequestFx {
    pub fn fact_id(self) -> FactId {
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
    pub fn from_fact(fact: &crate::fx::FxRateFact, pricing_at: i64) -> Result<Self, PricingError> {
        if !(0..=MAX_SAFE_INTEGER).contains(&pricing_at) || !fact.is_effective_at(pricing_at) {
            return Err(PricingError::InvalidContext("FX eligibility"));
        }
        Self::try_new(
            FactId::try_new(fact.id()).map_err(|_| PricingError::InvalidContext("FX identity"))?,
            fact.candidate().ratio(),
            fact.effective_at(),
        )
    }

    pub fn try_new(
        fact_id: FactId,
        usd_to_cny: FxRatio,
        effective_at: i64,
    ) -> Result<Self, PricingError> {
        if !(0..=MAX_SAFE_INTEGER).contains(&effective_at) {
            return Err(PricingError::InvalidContext("FX time"));
        }
        Ok(Self {
            fact_id,
            ratio: usd_to_cny,
            effective_at,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum PricingError {
    #[error("invalid frozen request pricing context: {0}")]
    InvalidContext(&'static str),
    #[error("request summary, USD conversion or allocation exceeds the supported integer range")]
    UnrepresentableSummary,
}

#[cfg(test)]
mod profile_tests {
    use super::*;
    use crate::usage::observation::{UsageComponentIdentity, UsageComponentRole};

    #[test]
    fn frozen_profile_binds_positive_references_to_the_current_model_and_scene() {
        let identity = UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            10,
            20,
            30,
            "public",
            "upstream",
        )
        .unwrap();
        let profile = FrozenAccountingProfile {
            profile_id: 40,
            profile_version_id: 41,
            model_id: 20,
            scene: BillingScene::Conversation,
            accounting_mode: AccountingMode::CostOnly,
            rate_card_id: None,
        };
        for mode in [
            AccountingMode::ValuationOnly,
            AccountingMode::WalletOnly,
            AccountingMode::CostOnly,
            AccountingMode::WalletAndCost,
        ] {
            assert!(
                FrozenAccountingProfile {
                    accounting_mode: mode,
                    ..profile.clone()
                }
                .validate_for(&identity)
                .is_ok()
            );
        }
        for invalid in [
            FrozenAccountingProfile {
                profile_id: 0,
                ..profile.clone()
            },
            FrozenAccountingProfile {
                profile_version_id: 0,
                ..profile.clone()
            },
            FrozenAccountingProfile {
                model_id: 21,
                ..profile.clone()
            },
            FrozenAccountingProfile {
                scene: BillingScene::Embedding,
                ..profile.clone()
            },
            FrozenAccountingProfile {
                rate_card_id: Some(0),
                ..profile.clone()
            },
        ] {
            assert!(invalid.validate_for(&identity).is_err());
        }
    }
}
