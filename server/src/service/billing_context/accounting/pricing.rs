//! One native request context. No retired wallet identity/status or V4 context.
use super::{BillingPreflightFailure, BillingPreflightFailureKind, failure};
use crate::service::rating_context::{
    accounting::{ComponentPrice, ComponentPricing},
    money_currency,
};
use cyder_domain::{
    cost::{
        rate_card::{CurrencyCode, PriceSelectionError, PriceSelector},
        rating::{
            FrozenOwnerPricing, FrozenRequestFx, ImageSpecNamespaces, KnownDispatchPriceFact,
            OwnerPricingDraft, TokenPriceContract, request::FrozenRequestPricing,
        },
    },
    fx::FxRateFact,
    request_evidence::facts::*,
    usage::observation::{MAX_IMAGE_SPEC_LABEL_BYTES, UsageComponentRole},
};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FrozenUserCreditAdmission {
    pub(crate) user_id: i64,
    pub(crate) api_key_id: i64,
    pub(crate) currency: CurrencyCode,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DispatchRating {
    request_id: String,
    pricing_at: i64,
    currency: Option<CurrencyCode>,
    components: Vec<ComponentPricing>,
}
impl DispatchRating {
    pub(crate) fn pricing_at(&self) -> i64 {
        self.pricing_at
    }
    pub(crate) fn request_id(&self) -> &str {
        &self.request_id
    }
    #[cfg(test)]
    pub(crate) fn account_currency(&self) -> Option<&CurrencyCode> {
        self.currency.as_ref()
    }
    pub(crate) fn components(&self) -> &[ComponentPricing] {
        &self.components
    }
    pub(crate) fn component(&self, id: u16) -> Option<&ComponentPricing> {
        self.components
            .iter()
            .find(|c| c.identity.component_id == id)
    }
    pub(crate) fn requires_wallet(&self) -> bool {
        self.components
            .iter()
            .any(ComponentPricing::requires_wallet)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FrozenDispatchPricing {
    pub(crate) rating: DispatchRating,
    pub(crate) credit: Option<FrozenUserCreditAdmission>,
    pub(crate) valid_until: Option<i64>,
    pub(crate) request: Box<FrozenRequestPricing>,
    pub(crate) fx_fact: FxRateFact,
    known_facts: Vec<KnownDispatchPriceFact>,
}
impl FrozenDispatchPricing {
    pub(crate) fn try_new(
        request_id: String,
        pricing_at: i64,
        mut components: Vec<ComponentPricing>,
        credit: Option<FrozenUserCreditAdmission>,
        mut valid_until: Option<i64>,
        known_facts: &[KnownDispatchPriceFact],
        fx_fact: FxRateFact,
    ) -> Result<Self, BillingPreflightFailure> {
        let invalid = || failure(BillingPreflightFailureKind::InvalidRatingContext);
        if uuid::Uuid::parse_str(&request_id).is_err()
            || components.is_empty()
            || known_facts.len() > MAX_PRICING_ISSUES
        {
            return Err(invalid());
        }
        components.sort_by_key(|c| c.identity.component_id);
        if components[0].identity.role != UsageComponentRole::Primary
            || components
                .iter()
                .skip(1)
                .any(|c| c.identity.role != UsageComponentRole::HostedImageTool)
            || components
                .iter()
                .map(|c| c.identity.component_id)
                .collect::<BTreeSet<_>>()
                .len()
                != components.len()
        {
            return Err(invalid());
        }
        let needs_wallet = components.iter().any(ComponentPricing::requires_wallet);
        if needs_wallet != credit.is_some() {
            return Err(invalid());
        }
        if let Some(c) = &credit {
            if c.user_id <= 0 || c.api_key_id <= 0 {
                return Err(invalid());
            }
        }
        let mut seen = BTreeSet::new();
        for f in known_facts {
            if !seen.insert((f.component_id, f.selector))
                || !components
                    .iter()
                    .any(|c| c.identity.component_id == f.component_id)
            {
                return Err(invalid());
            }
        }
        let mut owners = Vec::new();
        for c in &mut components {
            c.profile.validate_for(&c.identity).map_err(|_| invalid())?;
            let mut image_namespaces = ImageSpecNamespaces::default();
            let requires_wallet = c.requires_wallet();
            let mut unavailable = None;
            let (card, adjustment, issues) = match &mut c.pricing {
                ComponentPrice::Ready(p) => {
                    let (_, profile) = p
                        .rate_card
                        .pricing()
                        .selected_profile(p.schedule().map(|s| s.matched))
                        .map_err(|_| invalid())?;
                    let mut issues = Vec::new();
                    for f in known_facts
                        .iter()
                        .filter(|f| f.component_id == c.identity.component_id)
                    {
                        if let Some(spec) = &f.image_spec {
                            image_namespaces.resolution = spec
                                .resolution_tier
                                .as_ref()
                                .map(|s| s.namespace.as_str().to_owned());
                            image_namespaces.quality = spec
                                .quality
                                .as_ref()
                                .map(|s| s.namespace.as_str().to_owned());
                        }
                        if let Err(reason) = profile.select_price_for_dispatch(
                            f.selector,
                            f.tier_basis_quantity,
                            f.image_spec.as_ref(),
                        ) {
                            if requires_wallet {
                                return Err(failure(
                                    BillingPreflightFailureKind::InvalidRateCardSnapshot,
                                ));
                            }
                            issues.push(dispatch_issue(f, reason)?);
                        }
                    }
                    if p.schedule().is_some() {
                        let next = pricing_at
                            .checked_div(1000)
                            .and_then(|s| s.checked_add(1))
                            .and_then(|s| s.checked_mul(1000))
                            .ok_or_else(invalid)?;
                        valid_until = Some(valid_until.map_or(next, |v| v.min(next)));
                    }
                    p.dispatch_price_issues = issues.clone();
                    let adjustment = p.adjustment.clone();
                    (Some(p.rate_card.frozen()), adjustment, issues)
                }
                ComponentPrice::Unavailable(reason) => {
                    if requires_wallet {
                        return Err(failure(
                            BillingPreflightFailureKind::InvalidRateCardSnapshot,
                        ));
                    }
                    unavailable = Some(*reason);
                    (None, None, vec![])
                }
                ComponentPrice::CostDisabled => {
                    if !c.diagnostic || c.profile.accounting_mode.includes_cost() {
                        return Err(invalid());
                    }
                    (None, None, vec![])
                }
            };
            if [&image_namespaces.resolution, &image_namespaces.quality]
                .into_iter()
                .flatten()
                .any(|s| s.len() > MAX_IMAGE_SPEC_LABEL_BYTES)
            {
                return Err(invalid());
            }
            let draft = OwnerPricingDraft {
                model_version_id: FactId::try_new(c.identity.model_version_id)
                    .map_err(|_| invalid())?,
                billing_profile_version_id: FactId::try_new(c.profile.profile_version_id)
                    .map_err(|_| invalid())?,
                scene: c.identity.scene,
                mode: c.profile.accounting_mode,
                card,
                adjustment,
                token_contract: TokenPriceContract::WireTotals,
                image_namespaces,
                dispatch_issues: issues,
            };
            owners.push(
                if c.diagnostic {
                    FrozenOwnerPricing::try_for_diagnostic(draft, unavailable)
                } else {
                    FrozenOwnerPricing::try_new(draft)
                }
                .map_err(|_| invalid())?,
            );
        }
        if valid_until.is_some_and(|v| v <= pricing_at) {
            return Err(invalid());
        }
        let mut owners = owners.into_iter();
        let primary = owners.next().ok_or_else(invalid)?;
        let tools = components
            .iter()
            .skip(1)
            .map(|c| c.identity.component_id)
            .zip(owners)
            .collect();
        let currency = credit.as_ref().map(|c| c.currency.clone());
        let request = FrozenRequestPricing::try_new(
            pricing_at,
            primary,
            tools,
            currency
                .as_ref()
                .map(money_currency)
                .transpose()
                .map_err(|_| invalid())?,
            FrozenRequestFx::from_fact(&fx_fact, pricing_at)
                .map_err(|_| failure(BillingPreflightFailureKind::FxIntegrity))?,
        )
        .map_err(|_| invalid())?;
        Ok(Self {
            rating: DispatchRating {
                request_id,
                pricing_at,
                currency,
                components,
            },
            credit,
            valid_until,
            request: Box::new(request),
            fx_fact,
            known_facts: known_facts.to_vec(),
        })
    }
    pub(crate) fn identities(
        &self,
    ) -> Vec<cyder_domain::usage::observation::UsageComponentIdentity> {
        self.rating
            .components()
            .iter()
            .map(|c| c.identity.clone())
            .collect()
    }
    pub(crate) fn identity(
        &self,
        id: u16,
    ) -> Option<&cyder_domain::usage::observation::UsageComponentIdentity> {
        self.rating.component(id).map(|c| &c.identity)
    }
    pub(crate) fn requires_refresh(&self, at: i64) -> bool {
        at < self.rating.pricing_at || self.valid_until.is_some_and(|b| at >= b)
    }
    pub(crate) fn known_facts(&self) -> &[KnownDispatchPriceFact] {
        &self.known_facts
    }
}
fn dispatch_issue(
    f: &KnownDispatchPriceFact,
    reason: PriceSelectionError,
) -> Result<PricingIssue, BillingPreflightFailure> {
    let spec =
        f.image_spec.as_ref().map(|s| BillingImageSpec {
            dimensions: s.width.as_ref().zip(s.height.as_ref()).map(|(w, h)| {
                BillingImageDimensions {
                    width: w.value,
                    height: h.value,
                    source: w.source,
                }
            }),
            resolution: s.resolution_tier.as_ref().map(|v| BillingImageLabel {
                value: v.value.as_str().to_owned(),
                source: v.source,
            }),
            quality: s.quality.as_ref().map(|v| BillingImageLabel {
                value: v.value.as_str().to_owned(),
                source: v.source,
            }),
        });
    Ok(PricingIssue {
        code: match reason {
            PriceSelectionError::UnknownTierBasis => PricingIssueCode::TierBasisUnknown,
            PriceSelectionError::UnknownSpec => PricingIssueCode::UnknownSpec,
            PriceSelectionError::UnmatchedSpec => PricingIssueCode::UnmatchedSpec,
            _ => PricingIssueCode::MissingPrice,
        },
        selector: match f.selector {
            PriceSelector::Usage { key } => Some(UsageDimension {
                measure: key.measure,
                direction: key.direction,
                modality: key.modality,
                cache_kind: key.cache,
                purpose: key.purpose,
            }),
            _ => None,
        },
        at_dispatch: Some(DispatchPriceBasis {
            input_total_tokens: f
                .tier_basis_quantity
                .map(|n| {
                    i64::try_from(n)
                        .ok()
                        .and_then(|n| Nonnegative::try_new(n).ok())
                })
                .map(|n| {
                    n.ok_or_else(|| failure(BillingPreflightFailureKind::InvalidRatingContext))
                })
                .transpose()?,
            image_spec: spec,
        }),
    })
}
