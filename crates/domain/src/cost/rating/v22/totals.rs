use super::owner::{RatedOwner, rate_owner};
use super::*;
use crate::cost::checked_divide_half_up;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsdSharesV22 {
    pub primary: Option<i64>,
    pub tool: Option<i64>,
}

/// Calculation-only output. The six amounts/statuses go into the existing V22
/// row types; shares are checked here and are never additional stored columns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoneySummaryV22 {
    pub pricing_currency_code: Option<MoneyCurrencyV22>,
    pub wallet_currency_code: Option<MoneyCurrencyV22>,
    pub pricing_amount_picos: Option<i64>,
    pub cost_amount_picos: Option<i64>,
    pub wallet_amount_picos: i64,
    pub pricing_usd_amount_picos: Option<i64>,
    pub cost_usd_amount_picos: Option<i64>,
    pub wallet_usd_amount_picos: Option<i64>,
    pub pricing_status: PricingStatusV22,
    pub cost_status: PricingStatusV22,
    pub wallet_settlement_status: WalletSettlementStatusV22,
    pub has_pricing_adjustment: bool,
    pub primary_pricing_issue_flags: u8,
    pub pricing_shares: UsdSharesV22,
    pub cost_shares: UsdSharesV22,
    pub wallet_shares: UsdSharesV22,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolMoneySummaryV22 {
    pub tool_model_version_id: FactIdV22,
    pub tool_pricing_usd_amount_picos: Option<i64>,
    pub tool_cost_usd_amount_picos: Option<i64>,
    pub tool_wallet_usd_amount_picos: Option<i64>,
    pub primary_pricing_status: PricingStatusV22,
    pub tool_pricing_status: PricingStatusV22,
    pub primary_cost_status: PricingStatusV22,
    pub tool_cost_status: PricingStatusV22,
    pub primary_wallet_settlement_status: WalletSettlementStatusV22,
    pub tool_wallet_settlement_status: WalletSettlementStatusV22,
    pub tool_pricing_issue_flags: u8,
}
fn add(a: i64, b: i64) -> Result<i64, PricingV22Error> {
    a.checked_add(b)
        .ok_or(PricingV22Error::UnrepresentableSummary)
}
fn n(a: i64) -> NonnegativeV22 {
    NonnegativeV22::try_new(a).expect("checked nonnegative money")
}
fn owner_cost_status(owner: &RatedOwner, context: &FrozenOwnerPricingV22) -> PricingStatusV22 {
    if context.0.mode.includes_cost() {
        owner.status
    } else {
        PricingStatusV22::NotBillable
    }
}
fn combine(
    values: &[(Option<i64>, PricingStatusV22)],
    currency_known: bool,
) -> Result<(Option<i64>, PricingStatusV22), PricingV22Error> {
    let active = values
        .iter()
        .filter(|(_, s)| *s != PricingStatusV22::NotBillable)
        .collect::<Vec<_>>();
    if active.is_empty() {
        return Ok((Some(0), PricingStatusV22::NotBillable));
    }
    let known = active.iter().filter_map(|(a, _)| *a).collect::<Vec<_>>();
    let complete = currency_known && active.iter().all(|(_, s)| *s == PricingStatusV22::Rated);
    let status = if complete {
        PricingStatusV22::Rated
    } else if !known.is_empty() {
        PricingStatusV22::PartiallyRated
    } else if active
        .iter()
        .any(|(_, s)| *s == PricingStatusV22::RatingFailed)
    {
        PricingStatusV22::RatingFailed
    } else {
        PricingStatusV22::Unrated
    };
    let amount = if currency_known && !known.is_empty() {
        Some(known.into_iter().try_fold(0, add)?)
    } else {
        None
    };
    Ok((amount, status))
}

struct FxUses<'a> {
    fx: &'a FrozenRequestFxV22,
    uses: BTreeSet<FxUseV22>,
    issues: Vec<FxIssueV22>,
}
impl FxUses<'_> {
    fn convert(
        &mut self,
        amount: i64,
        from: MoneyCurrencyV22,
        to: MoneyCurrencyV22,
        usage: FxUseV22,
    ) -> Result<i64, PricingV22Error> {
        if from == to {
            return Ok(amount);
        }
        self.uses.insert(usage);
        let ratio = if from == MoneyCurrencyV22::Usd {
            self.fx.ratio
        } else {
            self.fx.ratio.inverse()
        };
        ratio
            .convert_picos(amount)
            .map_err(|_| PricingV22Error::UnrepresentableSummary)
    }
    fn wallet(
        &mut self,
        amount: Option<i64>,
        from: Option<MoneyCurrencyV22>,
        to: MoneyCurrencyV22,
        usage: FxUseV22,
    ) -> Option<i64> {
        let (amount, from) = (amount?, from?);
        match self.convert(amount, from, to, usage) {
            Ok(a) => Some(a),
            Err(_) => {
                self.issues.push(FxIssueV22 {
                    usage,
                    code: FxIssueCodeV22::Overflow,
                });
                None
            }
        }
    }
    fn references(self) -> Vec<FxReferenceV22> {
        if self.uses.is_empty() {
            vec![]
        } else {
            vec![FxReferenceV22 {
                fx_rate_fact_id: self.fx.fact_id,
                uses: self.uses.into_iter().collect(),
                issues: self.issues,
            }]
        }
    }
}

/// Proportional half-up on the already rounded request USD total. Unknown
/// primary contribution stays unknown even if the arithmetic remainder is zero.
pub fn allocate_usd_shares_v22(
    total: Option<i64>,
    total_usd: Option<i64>,
    primary: Option<i64>,
    tool: Option<i64>,
    has_tool: bool,
) -> Result<UsdSharesV22, PricingV22Error> {
    if total.is_some() != total_usd.is_some()
        || total
            .into_iter()
            .chain(total_usd)
            .chain(primary)
            .chain(tool)
            .any(|a| a < 0)
        || !has_tool && tool.is_some()
        || total.is_some_and(|a| primary.unwrap_or(0).checked_add(tool.unwrap_or(0)) != Some(a))
    {
        return Err(PricingV22Error::UnrepresentableSummary);
    }
    if !has_tool {
        return Ok(UsdSharesV22 {
            primary: primary.and(total_usd),
            tool: None,
        });
    }
    let (Some(a), Some(u)) = (total, total_usd) else {
        return Ok(UsdSharesV22 {
            primary: primary.filter(|a| *a == 0),
            tool: tool.filter(|a| *a == 0),
        });
    };
    if a < 0
        || u < 0
        || primary.is_some_and(|p| p < 0 || p > a)
        || tool.is_some_and(|t| t < 0 || t > a)
    {
        return Err(PricingV22Error::UnrepresentableSummary);
    }
    if primary.into_iter().chain(tool).try_fold(0, add)? != a {
        return Err(PricingV22Error::UnrepresentableSummary);
    }
    if a == 0 {
        return Ok(UsdSharesV22 {
            primary: primary.map(|_| 0),
            tool: tool.map(|_| 0),
        });
    }
    let tool_usd = tool
        .map(|t| {
            let numerator = i128::from(u)
                .checked_mul(i128::from(t))
                .ok_or(PricingV22Error::UnrepresentableSummary)?;
            checked_divide_half_up(numerator, i128::from(a))
                .and_then(|v| i64::try_from(v).ok())
                .ok_or(PricingV22Error::UnrepresentableSummary)
        })
        .transpose()?;
    let primary_usd = primary
        .map(|_| {
            u.checked_sub(tool_usd.unwrap_or(0))
                .ok_or(PricingV22Error::UnrepresentableSummary)
        })
        .transpose()?;
    let known = primary_usd.into_iter().chain(tool_usd).try_fold(0, add)?;
    if known != u {
        return Err(PricingV22Error::UnrepresentableSummary);
    }
    Ok(UsdSharesV22 {
        primary: primary_usd,
        tool: tool_usd,
    })
}
fn owner_wallet_status(
    amount: Option<i64>,
    owner: &RatedOwner,
    context: &FrozenOwnerPricingV22,
) -> WalletSettlementStatusV22 {
    if !context.0.mode.requires_wallet() {
        WalletSettlementStatusV22::NotRequired
    } else if amount.is_none() {
        WalletSettlementStatusV22::Unsettled
    } else if owner.status == PricingStatusV22::Rated {
        WalletSettlementStatusV22::Settled
    } else {
        WalletSettlementStatusV22::PartiallySettled
    }
}
fn combine_wallet(values: &[WalletSettlementStatusV22]) -> WalletSettlementStatusV22 {
    let active = values
        .iter()
        .filter(|s| **s != WalletSettlementStatusV22::NotRequired)
        .copied()
        .collect::<Vec<_>>();
    if active.is_empty() {
        WalletSettlementStatusV22::NotRequired
    } else if active
        .iter()
        .all(|s| *s == WalletSettlementStatusV22::Settled)
    {
        WalletSettlementStatusV22::Settled
    } else if active
        .iter()
        .all(|s| *s == WalletSettlementStatusV22::Unsettled)
    {
        WalletSettlementStatusV22::Unsettled
    } else {
        WalletSettlementStatusV22::PartiallySettled
    }
}
fn unsent(usage: NormalizedRequestUsageV22) -> RatedRequestV22 {
    let zero = UsdSharesV22 {
        primary: Some(0),
        tool: None,
    };
    RatedRequestV22 {
        usage_summary: usage.summary,
        billing: BillingV22::default(),
        tool: None,
        cost_debit_picos: None,
        money: MoneySummaryV22 {
            pricing_currency_code: None,
            wallet_currency_code: None,
            pricing_amount_picos: Some(0),
            cost_amount_picos: Some(0),
            wallet_amount_picos: 0,
            pricing_usd_amount_picos: Some(0),
            cost_usd_amount_picos: Some(0),
            wallet_usd_amount_picos: Some(0),
            pricing_status: PricingStatusV22::NotBillable,
            cost_status: PricingStatusV22::NotBillable,
            wallet_settlement_status: WalletSettlementStatusV22::NotRequired,
            has_pricing_adjustment: false,
            primary_pricing_issue_flags: 0,
            pricing_shares: zero.clone(),
            cost_shares: zero.clone(),
            wallet_shares: zero,
        },
    }
}
pub(super) fn rate(
    usage: NormalizedRequestUsageV22,
    context: Option<&FrozenRequestPricingV22>,
) -> Result<RatedRequestV22, PricingV22Error> {
    if usage.summary.usage_status.is_none() {
        if !usage.primary.usage.is_empty()
            || !usage.primary.images.is_empty()
            || usage.tool.is_some()
        {
            return Err(PricingV22Error::InvalidContext("unsent usage"));
        }
        return Ok(unsent(usage));
    }
    let ctx = context.ok_or(PricingV22Error::InvalidContext("missing dispatch context"))?;
    let nonfinal = usage.summary.usage_status == Some(UsageStatusV22::NonFinal);
    let primary = rate_owner(usage.primary, &ctx.primary, ctx.pricing_at, true, nonfinal)?;
    let tool = usage
        .tool
        .map(|body| {
            let context = ctx
                .tool
                .as_ref()
                .ok_or(PricingV22Error::InvalidContext("tool context missing"))?;
            Ok::<_, PricingV22Error>((
                rate_owner(body, context, ctx.pricing_at, false, nonfinal)?,
                context,
            ))
        })
        .transpose()?;
    let currency = ctx.primary.0.card.as_ref().map(|c| c.currency);
    let tool_currency = tool
        .as_ref()
        .and_then(|(_, c)| c.0.card.as_ref().map(|c| c.currency));
    let mut fx = FxUses {
        fx: &ctx.fx,
        uses: BTreeSet::new(),
        issues: vec![],
    };
    let tool_base = match (
        tool.as_ref().and_then(|(t, _)| t.amount),
        tool_currency,
        currency,
    ) {
        (Some(a), Some(from), Some(to)) => {
            Some(fx.convert(a, from, to, FxUseV22::ToolToPricing)?)
        }
        _ => None,
    };
    let mut pricing_values = vec![(primary.amount, primary.status)];
    if let Some((t, _)) = &tool {
        pricing_values.push((tool_base, t.status));
    }
    let (pricing_amount, pricing_status) = combine(&pricing_values, currency.is_some())?;
    let primary_cost_status = owner_cost_status(&primary, &ctx.primary);
    let primary_cost = if ctx.primary.0.mode.includes_cost() {
        primary.amount
    } else {
        Some(0)
    };
    let mut cost_values = vec![(primary_cost, primary_cost_status)];
    let tool_cost = tool
        .as_ref()
        .map(|(_, c)| {
            if c.0.mode.includes_cost() {
                tool_base
            } else {
                Some(0)
            }
        })
        .flatten();
    if let Some((t, c)) = &tool {
        cost_values.push((tool_cost, owner_cost_status(t, c)));
    }
    let (cost_amount, cost_status) = combine(&cost_values, currency.is_some())?;
    let requires_wallet = ctx.primary.0.mode.requires_wallet()
        || tool
            .as_ref()
            .is_some_and(|(_, c)| c.0.mode.requires_wallet());
    let wallet_currency = if requires_wallet {
        Some(
            ctx.wallet_currency
                .ok_or(PricingV22Error::InvalidContext("wallet currency"))?,
        )
    } else {
        None
    };
    let primary_wallet = if ctx.primary.0.mode.requires_wallet() {
        fx.wallet(
            primary.amount,
            currency,
            wallet_currency.unwrap(),
            FxUseV22::PrimaryToWallet,
        )
    } else {
        Some(0)
    };
    let tool_wallet = tool
        .as_ref()
        .map(|(t, c)| {
            if c.0.mode.requires_wallet() {
                fx.wallet(
                    t.amount,
                    tool_currency,
                    wallet_currency.unwrap(),
                    FxUseV22::ToolToWallet,
                )
            } else {
                Some(0)
            }
        })
        .flatten();
    let primary_wallet_status = owner_wallet_status(primary_wallet, &primary, &ctx.primary);
    let mut wallet_statuses = vec![primary_wallet_status];
    if let Some((t, c)) = &tool {
        wallet_statuses.push(owner_wallet_status(tool_wallet, t, c));
    }
    let wallet_status = combine_wallet(&wallet_statuses);
    let wallet_amount = primary_wallet
        .into_iter()
        .chain(tool_wallet)
        .try_fold(0, add)?;
    let pricing_usd = pricing_amount
        .map(|a| {
            if let Some(from) = currency {
                fx.convert(a, from, MoneyCurrencyV22::Usd, FxUseV22::PricingToUsd)
            } else if a == 0 {
                Ok(0)
            } else {
                Err(PricingV22Error::UnrepresentableSummary)
            }
        })
        .transpose()?;
    let cost_usd = cost_amount
        .map(|a| {
            if cost_status == PricingStatusV22::NotBillable {
                Ok(0)
            } else if let Some(from) = currency {
                fx.convert(a, from, MoneyCurrencyV22::Usd, FxUseV22::PricingToUsd)
            } else {
                Err(PricingV22Error::UnrepresentableSummary)
            }
        })
        .transpose()?;
    let wallet_usd = if let Some(from) = wallet_currency {
        fx.convert(
            wallet_amount,
            from,
            MoneyCurrencyV22::Usd,
            FxUseV22::WalletToUsd,
        )?
    } else {
        0
    };
    let pricing_shares = allocate_usd_shares_v22(
        pricing_amount,
        pricing_usd,
        primary.amount,
        tool_base,
        tool.is_some(),
    )?;
    let cost_shares = allocate_usd_shares_v22(
        cost_amount,
        cost_usd,
        primary_cost,
        tool_cost,
        tool.is_some(),
    )?;
    let wallet_shares = allocate_usd_shares_v22(
        Some(wallet_amount),
        Some(wallet_usd),
        primary_wallet,
        tool_wallet,
        tool.is_some(),
    )?;
    let tool_summary = tool.as_ref().map(|(t, c)| ToolMoneySummaryV22 {
        tool_model_version_id: c.0.model_version_id,
        tool_pricing_usd_amount_picos: pricing_shares.tool,
        tool_cost_usd_amount_picos: cost_shares.tool,
        tool_wallet_usd_amount_picos: wallet_shares.tool,
        primary_pricing_status: primary.status,
        tool_pricing_status: t.status,
        primary_cost_status,
        tool_cost_status: owner_cost_status(t, c),
        primary_wallet_settlement_status: primary_wallet_status,
        tool_wallet_settlement_status: owner_wallet_status(tool_wallet, t, c),
        tool_pricing_issue_flags: t.flags,
    });
    let tool_billing = tool.as_ref().map(|(t, c)| ToolBillingV22 {
        billing_profile_version_id: Some(c.0.billing_profile_version_id),
        rate_card_version_id: c.0.card.as_ref().map(|v| v.version_id),
        schedule: c.0.card.as_ref().and_then(|v| v.schedule.clone()),
        pricing_adjustment_id: c.0.adjustment.as_ref().map(|a| a.id),
        adjustment_factor_ppm: c.0.adjustment.as_ref().map(|a| a.factor_ppm),
        usage: t.body.usage.clone(),
        images: t.body.images.clone(),
        issues: t.body.issues.clone(),
        source_currency_code: tool_currency.filter(|v| Some(*v) != currency),
        wallet_amount_picos: Some(n(tool_wallet.unwrap_or(0))),
    });
    let has_adjustment = ctx.primary.0.adjustment.is_some()
        || tool.as_ref().is_some_and(|(_, c)| c.0.adjustment.is_some());
    let billing = BillingV22 {
        pricing_at: Some(ctx.pricing_at),
        billing_profile_version_id: Some(ctx.primary.0.billing_profile_version_id),
        rate_card_version_id: ctx.primary.0.card.as_ref().map(|c| c.version_id),
        schedule: ctx.primary.0.card.as_ref().and_then(|c| c.schedule.clone()),
        pricing_adjustment_id: ctx.primary.0.adjustment.as_ref().map(|a| a.id),
        adjustment_factor_ppm: ctx.primary.0.adjustment.as_ref().map(|a| a.factor_ppm),
        usage: primary.body.usage,
        images: primary.body.images,
        issues: primary.body.issues,
        request_charge: primary.charge,
        tool: tool_billing,
        fx: fx.references(),
    };
    let money = MoneySummaryV22 {
        pricing_currency_code: currency,
        wallet_currency_code: wallet_currency,
        pricing_amount_picos: pricing_amount,
        cost_amount_picos: cost_amount,
        wallet_amount_picos: wallet_amount,
        pricing_usd_amount_picos: pricing_usd,
        cost_usd_amount_picos: cost_usd,
        wallet_usd_amount_picos: Some(wallet_usd),
        pricing_status,
        cost_status,
        wallet_settlement_status: wallet_status,
        has_pricing_adjustment: has_adjustment,
        primary_pricing_issue_flags: primary.flags,
        pricing_shares,
        cost_shares,
        wallet_shares,
    };
    Ok(RatedRequestV22 {
        usage_summary: usage.summary,
        billing,
        money,
        tool: tool_summary,
        cost_debit_picos: if wallet_amount > 0 {
            Some(
                wallet_amount
                    .checked_neg()
                    .ok_or(PricingV22Error::UnrepresentableSummary)?,
            )
        } else {
            None
        },
    })
}
