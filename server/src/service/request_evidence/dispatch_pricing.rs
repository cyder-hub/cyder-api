//! Current dispatch capture plus an explicit Source-only fixture boundary.
//! Native V22 pricing is carried intact; no conversion to a historical terminal.
#[cfg(test)]
use cyder_domain::cost::preflight::FrozenDispatchPricingV6;
use cyder_domain::{cost::preflight::KnownDispatchPriceFactV3, usage::v2::UsageComponentIdentity};
#[derive(Clone, Debug)]
pub(crate) enum FrozenEvidencePricing {
    #[cfg(test)]
    Current(FrozenDispatchPricingV6),
    NativeV22(crate::service::billing_context::accounting::FrozenDispatchPricingV22),
    #[cfg(test)]
    Source(cyder_domain::cost::preflight::FrozenDispatchPricingV5),
}
impl From<crate::service::billing_context::accounting::FrozenDispatchPricingV22>
    for FrozenEvidencePricing
{
    fn from(value: crate::service::billing_context::accounting::FrozenDispatchPricingV22) -> Self {
        Self::NativeV22(value)
    }
}
#[cfg(test)]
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
    #[cfg(test)]
    pub fn into_current_terminal(self) -> Result<FrozenDispatchPricingV6, &'static str> {
        match self {
            #[cfg(test)]
            Self::Current(p) => Ok(p),
            Self::NativeV22(_) => Err("V22 pricing requires the native V23 terminal"),
            #[cfg(test)]
            Self::Source(_) => Err("Source fixture cannot become Current V21 pricing"),
        }
    }

    #[cfg(test)]
    pub fn into_source_terminal(
        self,
    ) -> Result<cyder_domain::cost::preflight::FrozenDispatchPricingV5, &'static str> {
        match self {
            Self::Current(_) | Self::NativeV22(_) => {
                Err("Current pricing cannot enter a Source terminal fixture")
            }
            #[cfg(test)]
            Self::Source(p) => Ok(p),
        }
    }

    pub fn requires_credit_lease(&self) -> bool {
        match self {
            #[cfg(test)]
            Self::Current(p) => p.credit.is_some(),
            Self::NativeV22(p) => p.credit.is_some(),
            #[cfg(test)]
            Self::Source(p) => p.credit.is_some(),
        }
    }
    pub fn identities(&self) -> Vec<UsageComponentIdentity> {
        match self {
            #[cfg(test)]
            Self::Current(p) => p
                .rating
                .components()
                .iter()
                .map(|c| c.identity.clone())
                .collect(),
            Self::NativeV22(p) => p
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
            #[cfg(test)]
            Self::Current(p) => p.rating.component(id).map(|c| &c.identity),
            Self::NativeV22(p) => p.rating.component(id).map(|c| &c.identity),
            #[cfg(test)]
            Self::Source(p) => p.rating.component(id).map(|c| &c.identity),
        }
    }
    pub fn known_facts(&self) -> &[KnownDispatchPriceFactV3] {
        match self {
            #[cfg(test)]
            Self::Current(p) => p.known_facts(),
            Self::NativeV22(p) => p.known_facts(),
            #[cfg(test)]
            Self::Source(p) => p.known_facts(),
        }
    }
}
