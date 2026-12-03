//! Independent owner rating. Conversion precedes optional tool coalescing.
use crate::cost::rating::{FrozenOwnerPricing, FrozenRequestFx, PricingError};
use crate::request_evidence::facts::{AccountingFlags, PricingFlags};
use crate::request_evidence::facts::{
    Billing, EvidenceError, FactId, FxIssue, FxIssueCode, FxOwnerUse, FxReference, FxUse,
    MAX_SAFE_INTEGER, MoneyCurrency, Nonnegative, OwnerMoney, PricingStatus, ToolBilling,
    UsageStatus, WalletSettlementStatus,
};
use crate::usage::owners::{NormalizedOwnerUsage, NormalizedRequestUsage, OwnerUsageSummary};
mod coalesce;
mod projection;
pub use projection::aggregate_wallet_status;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RequestPricingError {
    #[error("invalid frozen request pricing context: {0}")]
    Context(&'static str),
    #[error("owner money or request debit exceeds i64")]
    MoneyOverflow,
    #[error(transparent)]
    Owner(#[from] PricingError),
    #[error(transparent)]
    Evidence(#[from] EvidenceError),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenRequestPricing {
    pricing_at: i64,
    primary: FrozenOwnerPricing,
    tools: Vec<(u16, FrozenOwnerPricing)>,
    wallet_currency: Option<MoneyCurrency>,
    fx: FrozenRequestFx,
}
impl FrozenRequestPricing {
    pub fn try_new(
        pricing_at: i64,
        primary: FrozenOwnerPricing,
        tools: BTreeMap<u16, FrozenOwnerPricing>,
        wallet_currency: Option<MoneyCurrency>,
        fx: FrozenRequestFx,
    ) -> Result<Self, RequestPricingError> {
        let diagnostic = primary.diagnostic_participation().is_some();
        if !(0..=MAX_SAFE_INTEGER).contains(&pricing_at)
            || fx.effective_at() > pricing_at
            || diagnostic && wallet_currency.is_some()
            || primary.draft().scene == crate::model::BillingScene::HostedImageTool
            || tools.iter().any(|(id, o)| {
                *id == 0
                    || o.draft().scene != crate::model::BillingScene::HostedImageTool
                    || o.diagnostic_participation().is_some() != diagnostic
            })
            || std::iter::once(&primary).chain(tools.values()).any(|o| {
                o.draft()
                    .card
                    .as_ref()
                    .is_some_and(|c| c.pricing_at() != pricing_at)
                    || o.requires_wallet() && wallet_currency.is_none()
            })
        {
            return Err(RequestPricingError::Context(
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
    pub fn primary(&self) -> &FrozenOwnerPricing {
        &self.primary
    }
    pub fn is_diagnostic(&self) -> bool {
        self.primary.diagnostic_participation().is_some()
    }
    pub fn tools(&self) -> impl ExactSizeIterator<Item = &FrozenOwnerPricing> + Clone {
        self.tools.iter().map(|(_, owner)| owner)
    }
    pub fn tool(&self, component_id: u16) -> Option<&FrozenOwnerPricing> {
        self.tools
            .binary_search_by_key(&component_id, |(id, _)| *id)
            .ok()
            .map(|index| &self.tools[index].1)
    }
    pub fn wallet_currency(&self) -> Option<MoneyCurrency> {
        self.wallet_currency
    }
    pub fn fx(&self) -> FrozenRequestFx {
        self.fx
    }
    pub fn owned_size_bytes(&self) -> Result<usize, EvidenceError> {
        let mut size = crate::request_evidence::facts::memory::OwnedBytes::new::<Self>();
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
pub struct RatedOwner {
    pub usage: OwnerUsageSummary,
    pub money: OwnerMoney,
    pub pricing_status: PricingStatus,
    pub cost_status: PricingStatus,
    pub wallet_settlement_status: WalletSettlementStatus,
    pub pricing_flags: PricingFlags,
    pub billing: ToolBilling,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RatedTool {
    pub tool_ordinal: u32,
    pub model_version_id: FactId,
    pub producer_profile: crate::usage::observation::UsageProducerProfile,
    pub call_count: Option<Nonnegative>,
    pub owner: RatedOwner,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RatedRequest {
    pub primary: RatedOwner,
    pub tools: Vec<RatedTool>,
    pub pricing_at: Option<i64>,
    pub fx: Vec<FxReference>,
    pub request_usage_status: Option<UsageStatus>,
    pub cost_debit_picos: Option<i64>,
}
impl RatedRequest {
    pub fn primary_billing(&self) -> Billing {
        let b = &self.primary.billing;
        Billing {
            pricing_at: self.pricing_at,
            fx: self.fx.clone(),
            billing_profile_version_id: b.billing_profile_version_id,
            rate_card_version_id: b.rate_card_version_id,
            schedule: b.schedule.clone(),
            pricing_adjustment_id: b.pricing_adjustment_id,
            adjustment_factor_permille: b.adjustment_factor_permille,
            usage: b.usage.clone(),
            images: b.images.clone(),
            issues: b.issues.clone(),
            request_charge: b.request_charge.clone(),
        }
    }
    pub fn primary_pricing_flags(&self) -> PricingFlags {
        let adjustment = self
            .tools
            .iter()
            .any(|t| t.owner.pricing_flags.contains(PricingFlags::ADJUSTMENT));
        PricingFlags::try_new(
            self.primary.pricing_flags.bits()
                | if adjustment {
                    PricingFlags::ADJUSTMENT
                } else {
                    0
                },
        )
        .expect("defined bits")
    }
}

struct FxUses<'a> {
    fx: &'a FrozenRequestFx,
    uses: BTreeSet<FxOwnerUse>,
    issues: Vec<FxIssue>,
}
impl FxUses<'_> {
    fn convert(
        &mut self,
        value: i64,
        from: MoneyCurrency,
        to: MoneyCurrency,
        ordinal: Option<u32>,
        usage: FxUse,
    ) -> Option<i64> {
        if from == to {
            return Some(value);
        }
        self.uses.insert(FxOwnerUse {
            tool_ordinal: ordinal,
            usage,
        });
        let ratio = if from == MoneyCurrency::Usd {
            self.fx.ratio()
        } else {
            self.fx.ratio().inverse()
        };
        match ratio.convert_picos(value) {
            Ok(value) => Some(value),
            Err(_) => {
                self.issues.push(FxIssue {
                    tool_ordinal: ordinal,
                    usage,
                    code: FxIssueCode::Overflow,
                });
                None
            }
        }
    }
    fn references(self) -> Vec<FxReference> {
        if self.uses.is_empty() {
            vec![]
        } else {
            vec![FxReference {
                fx_rate_fact_id: self.fx.fact_id(),
                uses: self.uses.into_iter().collect(),
                issues: self.issues,
            }]
        }
    }
}
fn n(value: i64) -> Nonnegative {
    Nonnegative::try_new(value).expect("nonnegative calculated money")
}

fn rate_owner(
    usage: NormalizedOwnerUsage,
    context: &FrozenOwnerPricing,
    pricing_at: i64,
    wallet_currency: Option<MoneyCurrency>,
    fx: &mut FxUses<'_>,
    ordinal: Option<u32>,
) -> Result<RatedOwner, RequestPricingError> {
    if usage.identity.model_version_id != context.draft().model_version_id.get()
        || usage.identity.scene != context.draft().scene
    {
        return Err(RequestPricingError::Context(
            "observation differs from frozen owner",
        ));
    }
    let rated = super::owner::rate_owner(
        usage.body,
        context,
        pricing_at,
        ordinal.is_none(),
        usage.summary.flags.status() == Some(UsageStatus::NonFinal),
    )?;
    let ctx = context.draft();
    let currency = ctx.card.as_ref().map(|c| c.currency());
    let usd = rated
        .amount
        .zip(currency)
        .and_then(|(p, c)| fx.convert(p, c, MoneyCurrency::Usd, ordinal, FxUse::PricingToUsd));
    let pricing_status = if context.diagnostic_participation().is_some()
        && rated.status == PricingStatus::Rated
        && rated.amount.is_some()
        && usd.is_none()
    {
        PricingStatus::PartiallyRated
    } else {
        rated.status
    };
    // Same-currency settlement must not lose a pico to a USD round trip.
    let wallet = if !context.requires_wallet() {
        Some(0)
    } else if currency == wallet_currency {
        rated.amount
    } else {
        usd.zip(wallet_currency)
            .and_then(|(u, c)| fx.convert(u, MoneyCurrency::Usd, c, ordinal, FxUse::UsdToWallet))
    };
    let w = wallet.unwrap_or(0);
    let bits = u32::from(context.includes_cost()) * AccountingFlags::COST_INCLUDED
        | u32::from(context.requires_wallet()) * AccountingFlags::WALLET_REQUIRED
        | u32::from(w > 0) * AccountingFlags::WALLET_USD_INCLUDED;
    let money = OwnerMoney {
        pricing_currency: currency,
        wallet_currency,
        amount_picos: n(rated.amount.unwrap_or(0)),
        wallet_amount_picos: n(w),
        usd_amount_picos: n(usd.unwrap_or(0)),
        accounting_flags: AccountingFlags::try_new(bits)?,
    };
    money.validate()?;
    let wallet_settlement_status = if !context.requires_wallet() {
        WalletSettlementStatus::NotRequired
    } else if wallet.is_none() {
        WalletSettlementStatus::Unsettled
    } else if rated.status == PricingStatus::Rated {
        WalletSettlementStatus::Settled
    } else {
        WalletSettlementStatus::PartiallySettled
    };
    Ok(RatedOwner {
        usage: usage.summary,
        money,
        pricing_status,
        cost_status: if context.includes_cost() {
            pricing_status
        } else {
            PricingStatus::NotBillable
        },
        wallet_settlement_status,
        pricing_flags: PricingFlags::try_new(
            u32::from(rated.flags)
                | if ctx.adjustment.is_some() {
                    PricingFlags::ADJUSTMENT
                } else {
                    0
                },
        )?,
        billing: ToolBilling {
            billing_profile_version_id: Some(ctx.billing_profile_version_id),
            rate_card_version_id: ctx.card.as_ref().map(|c| c.version_id()),
            schedule: ctx.card.as_ref().and_then(|c| c.schedule().cloned()),
            pricing_adjustment_id: ctx.adjustment.as_ref().map(|a| a.id()),
            adjustment_factor_permille: ctx.adjustment.as_ref().map(|a| a.factor_permille()),
            usage: rated.body.usage,
            images: rated.body.images,
            issues: rated.body.issues,
            request_charge: rated.charge,
        },
    })
}
fn unsent() -> RatedRequest {
    RatedRequest {
        primary: RatedOwner {
            usage: OwnerUsageSummary::default(),
            money: OwnerMoney {
                pricing_currency: None,
                wallet_currency: None,
                amount_picos: n(0),
                wallet_amount_picos: n(0),
                usd_amount_picos: n(0),
                accounting_flags: AccountingFlags::default(),
            },
            pricing_status: PricingStatus::NotBillable,
            cost_status: PricingStatus::NotBillable,
            wallet_settlement_status: WalletSettlementStatus::NotRequired,
            pricing_flags: PricingFlags::default(),
            billing: ToolBilling::default(),
        },
        tools: vec![],
        pricing_at: None,
        fx: vec![],
        request_usage_status: None,
        cost_debit_picos: None,
    }
}

pub fn rate_request(
    usage: NormalizedRequestUsage,
    context: Option<&FrozenRequestPricing>,
) -> Result<RatedRequest, RequestPricingError> {
    let Some(primary_usage) = usage.primary else {
        if !usage.tools.is_empty() || usage.status.is_some() {
            return Err(RequestPricingError::Context("unsent usage"));
        }
        return Ok(unsent());
    };
    let ctx = context.ok_or(RequestPricingError::Context("missing frozen request"))?;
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
            .ok_or(RequestPricingError::Context("missing actual tool context"))?;
        if observed.identity.provider_id != primary_provider {
            return Err(RequestPricingError::Context("cross-provider tool"));
        }
        let ordinal = u32::try_from(index).map_err(|_| RequestPricingError::MoneyOverflow)?;
        let producer_profile = observed.producer_profile;
        let owner = rate_owner(
            observed,
            context,
            ctx.pricing_at,
            ctx.wallet_currency,
            &mut fx,
            Some(ordinal),
        )?;
        let tool = RatedTool {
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
                .ok_or(RequestPricingError::MoneyOverflow)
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
    Ok(RatedRequest {
        primary,
        tools,
        pricing_at: Some(ctx.pricing_at),
        fx: references,
        request_usage_status: usage.status,
        cost_debit_picos: (sum > 0).then_some(-sum),
    })
}

#[cfg(test)]
mod owner_contract_tests;
