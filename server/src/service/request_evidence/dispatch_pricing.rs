//! Current dispatch capture plus an explicit Source-only fixture boundary.
//! Current enters V21; historical fixtures never reinterpret V4 prices as older contexts.
use cyder_domain::{
    cost::preflight::{FrozenCreditAdmissionV2, FrozenDispatchPricingV6, KnownDispatchPriceFactV3},
    usage::v2::UsageComponentIdentity,
};
#[derive(Clone, Debug)]
pub(crate) enum FrozenEvidencePricing {
    Current(FrozenDispatchPricingV6),
    #[cfg(test)]
    Source(cyder_domain::cost::preflight::FrozenDispatchPricingV5),
}
impl From<FrozenDispatchPricingV6> for FrozenEvidencePricing {
    fn from(value: FrozenDispatchPricingV6) -> Self {
        Self::Current(value)
    }
}
#[cfg(test)]
impl From<cyder_domain::cost::preflight::FrozenDispatchPricingV5> for FrozenEvidencePricing {
    fn from(value: cyder_domain::cost::preflight::FrozenDispatchPricingV5) -> Self {
        Self::Source(value)
    }
}
impl FrozenEvidencePricing {
    pub fn into_current_terminal(self) -> Result<FrozenDispatchPricingV6, &'static str> {
        match self {
            Self::Current(p) => Ok(p),
            #[cfg(test)]
            Self::Source(_) => Err("Source fixture cannot become Current V21 pricing"),
        }
    }

    #[cfg(test)]
    pub fn into_source_terminal(
        self,
    ) -> Result<cyder_domain::cost::preflight::FrozenDispatchPricingV5, &'static str> {
        match self {
            Self::Current(_) => Err("Current V4 pricing cannot enter a Source terminal fixture"),
            #[cfg(test)]
            Self::Source(p) => Ok(p),
        }
    }

    pub fn credit(&self) -> Option<&FrozenCreditAdmissionV2> {
        match self {
            Self::Current(p) => p.credit.as_ref(),
            #[cfg(test)]
            Self::Source(p) => p.credit.as_ref(),
        }
    }
    pub fn identities(&self) -> Vec<UsageComponentIdentity> {
        match self {
            Self::Current(p) => p
                .rating
                .components()
                .iter()
                .map(|c| c.identity.clone())
                .collect(),
            #[cfg(test)]
            Self::Source(p) => p
                .rating
                .components()
                .iter()
                .map(|c| c.identity.clone())
                .collect(),
        }
    }
    pub fn identity(&self, id: u16) -> Option<&UsageComponentIdentity> {
        match self {
            Self::Current(p) => p.rating.component(id).map(|c| &c.identity),
            #[cfg(test)]
            Self::Source(p) => p.rating.component(id).map(|c| &c.identity),
        }
    }
    pub fn known_facts(&self) -> &[KnownDispatchPriceFactV3] {
        match self {
            Self::Current(p) => p.known_facts(),
            #[cfg(test)]
            Self::Source(p) => p.known_facts(),
        }
    }
}
