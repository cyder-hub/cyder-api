//! Independent owner rating. Conversion precedes optional tool coalescing.
mod coalesce;
mod projection;
pub use projection::aggregate_wallet_status_v24;
#[cfg(test)]
mod tests;

pub use super::v22::{FrozenOwnerPricingV22, FrozenRequestFxV22};
use crate::{
    request_evidence::{v22::*, v24::*},
    usage::v24::*,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PricingV24Error {
    #[error("invalid frozen V24 pricing context: {0}")]
    Context(&'static str),
    #[error("owner money or request debit exceeds i64")]
    MoneyOverflow,
    #[error(transparent)]
    Owner(#[from] super::v22::PricingV22Error),
    #[error(transparent)]
    Evidence(#[from] EvidenceV24Error),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenRequestPricingV24 {
    pricing_at: i64,
    primary: FrozenOwnerPricingV22,
    tools: Vec<(u16, FrozenOwnerPricingV22)>,
    wallet_currency: Option<MoneyCurrencyV22>,
    fx: FrozenRequestFxV22,
}
impl FrozenRequestPricingV24 {
    pub fn try_new(
        pricing_at: i64,
        primary: FrozenOwnerPricingV22,
        tools: BTreeMap<u16, FrozenOwnerPricingV22>,
        wallet_currency: Option<MoneyCurrencyV22>,
        fx: FrozenRequestFxV22,
    ) -> Result<Self, PricingV24Error> {
        if !(0..=MAX_SAFE_INTEGER_V22).contains(&pricing_at)
            || fx.effective_at() > pricing_at
            || primary.draft().scene == crate::model::BillingScene::HostedImageTool
            || tools.iter().any(|(id, o)| {
                *id == 0 || o.draft().scene != crate::model::BillingScene::HostedImageTool
            })
            || std::iter::once(&primary).chain(tools.values()).any(|o| {
                o.draft()
                    .card
                    .as_ref()
                    .is_some_and(|c| c.pricing_at() != pricing_at)
                    || o.draft().mode.requires_wallet() && wallet_currency.is_none()
            })
        {
            return Err(PricingV24Error::Context(
                "request time, scene, FX or wallet",
            ));
        }
        Ok(Self {
            pricing_at,
            primary,
            tools: tools.into_iter().collect(),
            wallet_currency,
            fx,
        })
    }
    pub fn pricing_at(&self) -> i64 {
        self.pricing_at
    }
    pub fn primary(&self) -> &FrozenOwnerPricingV22 {
        &self.primary
    }
    pub fn tools(&self) -> impl ExactSizeIterator<Item = &FrozenOwnerPricingV22> + Clone {
        self.tools.iter().map(|(_, owner)| owner)
    }
    pub fn tool(&self, component_id: u16) -> Option<&FrozenOwnerPricingV22> {
        self.tools
            .binary_search_by_key(&component_id, |(id, _)| *id)
            .ok()
            .map(|index| &self.tools[index].1)
    }
    pub fn wallet_currency(&self) -> Option<MoneyCurrencyV22> {
        self.wallet_currency
    }
    pub fn fx(&self) -> FrozenRequestFxV22 {
        self.fx
    }
    pub fn owned_size_bytes(&self) -> Result<usize, EvidenceV24Error> {
        let mut size = crate::request_evidence::v22::memory::OwnedBytesV22::new::<Self>();
        for owner in std::iter::once(&self.primary).chain(self.tools()) {
            let o = owner.draft();
            if let Some(card) = &o.card {
                size.add(card.pricing().owned_size_bytes()?)?;
            }
            for namespace in [&o.image_namespaces.resolution, &o.image_namespaces.quality]
                .into_iter()
                .flatten()
            {
                size.string(namespace)?;
            }
            size.issues(&o.dispatch_issues)?;
        }
        size.vec(&self.tools)?;
        Ok(size.finish())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RatedOwnerV24 {
    pub usage: OwnerUsageSummaryV24,
    pub money: OwnerMoneyV24,
    pub pricing_status: PricingStatusV22,
    pub cost_status: PricingStatusV22,
    pub wallet_settlement_status: WalletSettlementStatusV22,
    pub pricing_flags: PricingFlagsV24,
    pub billing: ToolBillingV24,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RatedToolV24 {
    pub tool_ordinal: u32,
    pub model_version_id: FactIdV22,
    pub producer_profile: crate::usage::v2::UsageProducerProfileV2,
    pub call_count: Option<NonnegativeV22>,
    pub owner: RatedOwnerV24,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RatedRequestV24 {
    pub primary: RatedOwnerV24,
    pub tools: Vec<RatedToolV24>,
    pub pricing_at: Option<i64>,
    pub fx: Vec<FxReferenceV24>,
    pub request_usage_status: Option<UsageStatusV22>,
    pub cost_debit_picos: Option<i64>,
}
impl RatedRequestV24 {
    pub fn primary_billing(&self) -> BillingV24 {
        let b = &self.primary.billing;
        BillingV24 {
            pricing_at: self.pricing_at,
            fx: self.fx.clone(),
            billing_profile_version_id: b.billing_profile_version_id,
            rate_card_version_id: b.rate_card_version_id,
            schedule: b.schedule.clone(),
            pricing_adjustment_id: b.pricing_adjustment_id,
            adjustment_factor_ppm: b.adjustment_factor_ppm,
            usage: b.usage.clone(),
            images: b.images.clone(),
            issues: b.issues.clone(),
            request_charge: b.request_charge.clone(),
        }
    }
    pub fn primary_pricing_flags(&self) -> PricingFlagsV24 {
        let adjustment = self
            .tools
            .iter()
            .any(|t| t.owner.pricing_flags.contains(PricingFlagsV24::ADJUSTMENT));
        PricingFlagsV24::try_new(
            self.primary.pricing_flags.bits()
                | if adjustment {
                    PricingFlagsV24::ADJUSTMENT
                } else {
                    0
                },
        )
        .expect("defined bits")
    }
}

struct FxUses<'a> {
    fx: &'a FrozenRequestFxV22,
    uses: BTreeSet<FxOwnerUseV24>,
    issues: Vec<FxIssueV24>,
}
impl FxUses<'_> {
    fn convert(
        &mut self,
        value: i64,
        from: MoneyCurrencyV22,
        to: MoneyCurrencyV22,
        ordinal: Option<u32>,
        usage: FxUseV24,
    ) -> Option<i64> {
        if from == to {
            return Some(value);
        }
        self.uses.insert(FxOwnerUseV24 {
            tool_ordinal: ordinal,
            usage,
        });
        let ratio = if from == MoneyCurrencyV22::Usd {
            self.fx.ratio()
        } else {
            self.fx.ratio().inverse()
        };
        match ratio.convert_picos(value) {
            Ok(value) => Some(value),
            Err(_) => {
                self.issues.push(FxIssueV24 {
                    tool_ordinal: ordinal,
                    usage,
                    code: FxIssueCodeV24::Overflow,
                });
                None
            }
        }
    }
    fn references(self) -> Vec<FxReferenceV24> {
        if self.uses.is_empty() {
            vec![]
        } else {
            vec![FxReferenceV24 {
                fx_rate_fact_id: self.fx.fact_id(),
                uses: self.uses.into_iter().collect(),
                issues: self.issues,
            }]
        }
    }
}
fn n(value: i64) -> NonnegativeV22 {
    NonnegativeV22::try_new(value).expect("nonnegative calculated money")
}

fn rate_owner(
    usage: NormalizedOwnerUsageV24,
    context: &FrozenOwnerPricingV22,
    pricing_at: i64,
    wallet_currency: Option<MoneyCurrencyV22>,
    fx: &mut FxUses<'_>,
    ordinal: Option<u32>,
) -> Result<RatedOwnerV24, PricingV24Error> {
    if usage.identity.model_version_id != context.draft().model_version_id.get()
        || usage.identity.scene != context.draft().scene
    {
        return Err(PricingV24Error::Context(
            "observation differs from frozen owner",
        ));
    }
    let rated = super::v22::owner::rate_owner(
        usage.body,
        context,
        pricing_at,
        ordinal.is_none(),
        usage.summary.flags.status() == Some(UsageStatusV22::NonFinal),
    )?;
    let ctx = context.draft();
    let currency = ctx.card.as_ref().map(|c| c.currency());
    let usd = rated.amount.zip(currency).and_then(|(p, c)| {
        fx.convert(p, c, MoneyCurrencyV22::Usd, ordinal, FxUseV24::PricingToUsd)
    });
    // Same-currency settlement must not lose a pico to a USD round trip.
    let wallet = if !ctx.mode.requires_wallet() {
        Some(0)
    } else if currency == wallet_currency {
        rated.amount
    } else {
        usd.zip(wallet_currency).and_then(|(u, c)| {
            fx.convert(u, MoneyCurrencyV22::Usd, c, ordinal, FxUseV24::UsdToWallet)
        })
    };
    let w = wallet.unwrap_or(0);
    let bits = u32::from(ctx.mode.includes_cost()) * AccountingFlagsV24::COST_INCLUDED
        | u32::from(ctx.mode.requires_wallet()) * AccountingFlagsV24::WALLET_REQUIRED
        | u32::from(w > 0) * AccountingFlagsV24::WALLET_USD_INCLUDED;
    let money = OwnerMoneyV24 {
        pricing_currency: currency,
        wallet_currency,
        amount_picos: n(rated.amount.unwrap_or(0)),
        wallet_amount_picos: n(w),
        usd_amount_picos: n(usd.unwrap_or(0)),
        accounting_flags: AccountingFlagsV24::try_new(bits)?,
    };
    money.validate()?;
    let wallet_settlement_status = if !ctx.mode.requires_wallet() {
        WalletSettlementStatusV22::NotRequired
    } else if wallet.is_none() {
        WalletSettlementStatusV22::Unsettled
    } else if rated.status == PricingStatusV22::Rated {
        WalletSettlementStatusV22::Settled
    } else {
        WalletSettlementStatusV22::PartiallySettled
    };
    Ok(RatedOwnerV24 {
        usage: usage.summary,
        money,
        pricing_status: rated.status,
        cost_status: if ctx.mode.includes_cost() {
            rated.status
        } else {
            PricingStatusV22::NotBillable
        },
        wallet_settlement_status,
        pricing_flags: PricingFlagsV24::try_new(
            u32::from(rated.flags)
                | if ctx.adjustment.is_some() {
                    PricingFlagsV24::ADJUSTMENT
                } else {
                    0
                },
        )?,
        billing: ToolBillingV24 {
            billing_profile_version_id: Some(ctx.billing_profile_version_id),
            rate_card_version_id: ctx.card.as_ref().map(|c| c.version_id()),
            schedule: ctx.card.as_ref().and_then(|c| c.schedule().cloned()),
            pricing_adjustment_id: ctx.adjustment.as_ref().map(|a| a.id()),
            adjustment_factor_ppm: ctx.adjustment.as_ref().map(|a| a.factor_ppm()),
            usage: rated.body.usage,
            images: rated.body.images,
            issues: rated.body.issues,
            request_charge: rated.charge,
        },
    })
}
fn unsent() -> RatedRequestV24 {
    RatedRequestV24 {
        primary: RatedOwnerV24 {
            usage: OwnerUsageSummaryV24::default(),
            money: OwnerMoneyV24 {
                pricing_currency: None,
                wallet_currency: None,
                amount_picos: n(0),
                wallet_amount_picos: n(0),
                usd_amount_picos: n(0),
                accounting_flags: AccountingFlagsV24::default(),
            },
            pricing_status: PricingStatusV22::NotBillable,
            cost_status: PricingStatusV22::NotBillable,
            wallet_settlement_status: WalletSettlementStatusV22::NotRequired,
            pricing_flags: PricingFlagsV24::default(),
            billing: ToolBillingV24::default(),
        },
        tools: vec![],
        pricing_at: None,
        fx: vec![],
        request_usage_status: None,
        cost_debit_picos: None,
    }
}

pub fn rate_request_v24(
    usage: NormalizedRequestUsageV24,
    context: Option<&FrozenRequestPricingV24>,
) -> Result<RatedRequestV24, PricingV24Error> {
    let Some(primary_usage) = usage.primary else {
        if !usage.tools.is_empty() || usage.status.is_some() {
            return Err(PricingV24Error::Context("unsent usage"));
        }
        return Ok(unsent());
    };
    let ctx = context.ok_or(PricingV24Error::Context("missing frozen request"))?;
    let primary_provider = primary_usage.identity.provider_id;
    let mut fx = FxUses {
        fx: &ctx.fx,
        uses: BTreeSet::new(),
        issues: vec![],
    };
    let mut primary = rate_owner(
        primary_usage,
        &ctx.primary,
        ctx.pricing_at,
        ctx.wallet_currency,
        &mut fx,
        None,
    )?;
    primary.usage.flags = primary.usage.flags.with_request_status(usage.status);
    let mut tools = Vec::new();
    let mut remap = BTreeMap::new();
    for (index, observed) in usage.tools.into_iter().enumerate() {
        let context = ctx
            .tool(observed.identity.component_id)
            .ok_or(PricingV24Error::Context("missing actual tool context"))?;
        if observed.identity.provider_id != primary_provider {
            return Err(PricingV24Error::Context("cross-provider tool"));
        }
        let ordinal = u32::try_from(index).map_err(|_| PricingV24Error::MoneyOverflow)?;
        let producer_profile = observed.producer_profile;
        let owner = rate_owner(
            observed,
            context,
            ctx.pricing_at,
            ctx.wallet_currency,
            &mut fx,
            Some(ordinal),
        )?;
        let tool = RatedToolV24 {
            tool_ordinal: ordinal,
            model_version_id: context.draft().model_version_id,
            producer_profile,
            call_count: None,
            owner,
        };
        let target = coalesce::push(&mut tools, context, tool);
        remap.insert(ordinal, target);
    }
    let tools: Vec<_> = tools.into_iter().map(|(_, tool)| tool).collect();
    let sum = tools
        .iter()
        .try_fold(primary.money.wallet_amount_picos.get(), |sum, t| {
            sum.checked_add(t.owner.money.wallet_amount_picos.get())
                .ok_or(PricingV24Error::MoneyOverflow)
        })?;
    let mut references = fx.references();
    for reference in &mut references {
        for usage in &mut reference.uses {
            if let Some(ordinal) = &mut usage.tool_ordinal {
                *ordinal = remap[ordinal];
            }
        }
        reference.uses.sort();
        reference.uses.dedup();
        for issue in &mut reference.issues {
            if let Some(ordinal) = &mut issue.tool_ordinal {
                *ordinal = remap[ordinal];
            }
        }
        reference
            .issues
            .sort_by_key(|issue| (issue.tool_ordinal, issue.usage));
        reference.issues.dedup();
    }
    Ok(RatedRequestV24 {
        primary,
        tools,
        pricing_at: Some(ctx.pricing_at),
        fx: references,
        request_usage_status: usage.status,
        cost_debit_picos: (sum > 0).then_some(-sum),
    })
}
