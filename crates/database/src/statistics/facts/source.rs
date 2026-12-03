//! native ordinary-column interpretation. Parent and tool pages have independent bounds.
pub(in crate::statistics) mod batch;
pub(super) mod query;
use super::{
    FactCell, FactContribution, FactMoneyDelta, FactOwnerIdentity, FactRequest, FactRequestDelta,
    FactSnapshot, FactUsageDelta, PersistenceError, integrity,
    native::{ParentFacts, closed},
    scan::FactReadPlan,
};
pub(in crate::statistics) use batch::load_batch;
use cyder_domain::{
    channel::ChannelApiId,
    cost::rate_card::CurrencyCode,
    credit::AccountCurrency,
    enums::*,
    request_evidence::facts::*,
    statistics::{
        TokenTotals,
        operations::*,
        quality::*,
        request::{RequestUsageAccumulator, UsageTotals},
        self_statistics::{SelfStatisticsLabel, SelfStatisticsWalletObservation},
        totals::{RequestOutputRates, RequestUsageTotals, StatisticsTotals},
    },
    usage::{
        observation::{UsageFactCompleteness, UsageFactFinality},
        owners::OwnerUsageSummary,
    },
};
use std::collections::BTreeMap;

#[derive(Default)]
struct Accumulator {
    request_usage: RequestUsageAccumulator,
    owner_usage: UsageTotals,
    money: FactMoneyDelta,
    owners: u64,
    primary: bool,
    label: Option<SelfStatisticsLabel>,
}
fn checked_count(target: &mut u64, value: u64) -> Result<(), PersistenceError> {
    *target = target
        .checked_add(value)
        .ok_or_else(|| integrity("native count overflow"))?;
    Ok(())
}
fn saved_money(
    included: bool,
    currency: Option<MoneyCurrency>,
    original: i64,
    usd: i64,
    flags: PricingFlags,
    uncertain: bool,
    diagnostic_pricing: Option<PricingStatus>,
) -> Result<OperationsMoneyTotals, PersistenceError> {
    if !included {
        return Ok(OperationsMoneyTotals {
            excluded_components: 1,
            ..Default::default()
        });
    }
    let gaps = OperationsMoneyGaps {
        unpriced: flags.contains(PricingFlags::UNPRICED),
        unknown_usage: flags.contains(PricingFlags::UNKNOWN_USAGE),
        uncertain_settlement: uncertain,
        ..Default::default()
    };
    let incomplete = matches!(
        diagnostic_pricing,
        Some(PricingStatus::PartiallyRated | PricingStatus::Unrated | PricingStatus::RatingFailed)
    );
    let affected = u64::from(gaps.any() || incomplete);
    let mut total = OperationsMoneyTotals {
        known_usd_picos: i128::from(usd),
        known_usd_components: u64::from(currency.is_some()),
        known_source_components: u64::from(currency.is_some()),
        unknown_amount_components: u64::from(incomplete && currency.is_none()),
        affected_components: affected,
        affected_requests: affected,
        component_gaps: OperationsGapCounts::observe(gaps),
        request_gaps: OperationsGapCounts::observe(gaps),
        ..Default::default()
    };
    if (original != 0 || usd != 0 || has_priced_amount(diagnostic_pricing))
        && let Some(currency) = currency
    {
        total.source_picos.insert(
            CurrencyCode::parse(match currency {
                MoneyCurrency::Usd => "USD",
                MoneyCurrency::Cny => "CNY",
            })
            .map_err(integrity)?,
            i128::from(original),
        );
    }
    Ok(total)
}
fn has_priced_amount(status: Option<PricingStatus>) -> bool {
    matches!(
        status,
        Some(PricingStatus::Rated | PricingStatus::PartiallyRated)
    )
}
fn finish_gaps(total: &mut OperationsMoneyTotals) {
    let c = &mut total.request_gaps;
    for value in [
        &mut c.unpriced,
        &mut c.unknown_usage,
        &mut c.missing_fx,
        &mut c.pending_settlement,
        &mut c.uncertain_settlement,
        &mut c.pending_projection,
        &mut c.unclassified_policy,
    ] {
        *value = u64::from(*value != 0);
    }
    total.affected_requests = u64::from(total.affected_requests != 0);
}
impl Accumulator {
    fn observe(
        &mut self,
        usage: OwnerUsageSummary,
        money: OwnerMoney,
        pricing_flags: i32,
        wallet_status: WalletSettlementStatus,
        primary: bool,
        diagnostic_pricing: Option<PricingStatus>,
    ) -> Result<(), PersistenceError> {
        self.request_usage.observe(usage).map_err(integrity)?;
        self.owner_usage
            .merge(UsageTotals::observe_owner(usage).map_err(integrity)?)
            .map_err(integrity)?;
        let known_zero = has_priced_amount(diagnostic_pricing);
        self.money
            .paired
            .observe_with_currency(money, known_zero)
            .map_err(integrity)?;
        let flags = PricingFlags::try_new(u32::try_from(pricing_flags).map_err(integrity)?)
            .map_err(integrity)?;
        let currency = money.pricing_currency.filter(|_| {
            diagnostic_pricing.is_none()
                || known_zero
                || money.amount_picos.get() != 0
                || money.usd_amount_picos.get() != 0
        });
        self.money
            .valuation
            .merge(&saved_money(
                diagnostic_pricing != Some(PricingStatus::NotBillable),
                currency,
                money.amount_picos.get(),
                money.usd_amount_picos.get(),
                flags,
                false,
                diagnostic_pricing,
            )?)
            .map_err(integrity)?;
        self.money
            .cost
            .merge(&saved_money(
                money
                    .accounting_flags
                    .contains(AccountingFlags::COST_INCLUDED),
                currency,
                money.amount_picos.get(),
                money.usd_amount_picos.get(),
                flags,
                false,
                diagnostic_pricing,
            )?)
            .map_err(integrity)?;
        self.money
            .wallet_usd
            .merge(&saved_money(
                money.wallet_amount_picos.get() > 0,
                money.wallet_currency,
                money.wallet_amount_picos.get(),
                money.usd_amount_picos.get(),
                flags,
                matches!(
                    wallet_status,
                    WalletSettlementStatus::PartiallySettled | WalletSettlementStatus::Unsettled
                ),
                None,
            )?)
            .map_err(integrity)?;
        checked_count(&mut self.owners, 1)?;
        self.primary |= primary;
        Ok(())
    }
    fn finish(
        mut self,
        view: OperationsView,
        status: RequestRecordStatus,
        quality: &OperationsQualityTotals,
        failure: Option<QualityFailureClassification>,
        wallet: Option<OperationsWalletTotals>,
    ) -> FactCell {
        let quantities = if view == OperationsView::Request {
            self.request_usage.finish()
        } else {
            self.owner_usage
        };
        let q = quantities.quantities;
        self.money.wallet = wallet;
        for total in [
            &mut self.money.valuation,
            &mut self.money.cost,
            &mut self.money.wallet_usd,
        ] {
            finish_gaps(total);
        }
        FactCell {
            request: FactRequestDelta {
                counts: if self.primary {
                    OperationsRequestCounts::one(status)
                } else {
                    Default::default()
                },
                quality: if view == OperationsView::Request && self.primary {
                    quality.clone()
                } else {
                    Default::default()
                },
                failure: (view == OperationsView::Request && self.primary)
                    .then_some(failure)
                    .flatten(),
            },
            usage: FactUsageDelta {
                owner_count: self.owners,
                tokens: TokenTotals {
                    uncached_input: q[3],
                    cache_read_input: q[4],
                    cache_write_input: q[5],
                    output: q[2],
                    cache_ratio: quantities.cache_ratio,
                },
                usage: RequestUsageTotals {
                    known_token_lower_bound: q[0],
                    input_tokens: q[1],
                    output_tokens: q[2],
                    cache_read_input_tokens: q[4],
                    input_images: q[6],
                    output_images: q[7],
                    cache_ratio: quantities.cache_ratio,
                },
                quantities: Default::default(),
            },
            money: self.money,
            label: self.label,
        }
    }
}
fn totals(cell: &FactCell) -> StatisticsTotals {
    StatisticsTotals {
        requests: cell.request.counts,
        owner_count: cell.usage.owner_count,
        usage: cell.usage.usage,
        tokens: cell.usage.tokens,
        quantities: cell.usage.quantities.clone(),
        valuation: cell.money.valuation.clone(),
        cost: cell.money.cost.clone(),
        wallet_usd: cell.money.wallet_usd.clone(),
        wallet: cell.money.wallet.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_cost_coverage_keeps_zero_partial_unknown_and_excluded_separate() {
        let mut acc = Accumulator::default();
        for (index, (status, currency, amount, included)) in [
            (PricingStatus::Rated, Some(MoneyCurrency::Usd), 0, true),
            (
                PricingStatus::PartiallyRated,
                Some(MoneyCurrency::Cny),
                7,
                true,
            ),
            (
                PricingStatus::RatingFailed,
                Some(MoneyCurrency::Usd),
                0,
                true,
            ),
            (PricingStatus::NotBillable, None, 0, false),
        ]
        .into_iter()
        .enumerate()
        {
            acc.observe(
                OwnerUsageSummary::default(),
                OwnerMoney {
                    pricing_currency: currency,
                    wallet_currency: None,
                    amount_picos: Nonnegative::try_new(amount).unwrap(),
                    wallet_amount_picos: Nonnegative::try_new(0).unwrap(),
                    usd_amount_picos: Nonnegative::try_new(i64::from(amount != 0)).unwrap(),
                    accounting_flags: AccountingFlags::try_new(u32::from(included)).unwrap(),
                },
                0,
                WalletSettlementStatus::NotRequired,
                index == 0,
                Some(status),
            )
            .unwrap();
        }
        let cell = acc.finish(
            OperationsView::Request,
            RequestRecordStatus::Success,
            &Default::default(),
            None,
            None,
        );
        assert_eq!(cell.money.cost, cell.money.valuation);
        let cost = cell.money.cost;
        assert_eq!(cost.source_picos[&CurrencyCode::parse("USD").unwrap()], 0);
        assert_eq!(cost.source_picos[&CurrencyCode::parse("CNY").unwrap()], 7);
        assert_eq!(cost.known_source_components, 2);
        assert_eq!(cost.known_usd_picos, 1);
        assert_eq!(cost.unknown_amount_components, 1);
        assert_eq!(cost.excluded_components, 1);
        assert_eq!(cost.affected_components, 2);
        assert_eq!(cost.affected_requests, 1);
    }

    #[test]
    fn saved_amounts_ignore_usage_and_terminal_status_and_keep_wallet_owner_sets_paired() {
        let n = |v| Nonnegative::try_new(v).unwrap();
        for status in [RequestRecordStatus::Error, RequestRecordStatus::Cancelled] {
            let mut acc = Accumulator::default();
            for (index, (currency, p, w, u, flags)) in [
                (Some(MoneyCurrency::Usd), 1, 0, 1, 3),
                (Some(MoneyCurrency::Cny), 2, 1, 1, 6),
                (Some(MoneyCurrency::Cny), 1, 1, 0, 7),
                (None, 0, 0, 0, 0),
            ]
            .into_iter()
            .enumerate()
            {
                acc.observe(
                    OwnerUsageSummary::default(),
                    OwnerMoney {
                        pricing_currency: currency,
                        wallet_currency: Some(MoneyCurrency::Usd),
                        amount_picos: n(p),
                        wallet_amount_picos: n(w),
                        usd_amount_picos: n(u),
                        accounting_flags: AccountingFlags::try_new(flags).unwrap(),
                    },
                    if index == 3 { 0 } else { 3 },
                    if w > 0 {
                        WalletSettlementStatus::PartiallySettled
                    } else if flags & 2 != 0 {
                        WalletSettlementStatus::Unsettled
                    } else {
                        WalletSettlementStatus::NotRequired
                    },
                    index == 0,
                    None,
                )
                .unwrap();
            }
            let cell = acc.finish(
                OperationsView::Request,
                status,
                &Default::default(),
                None,
                None,
            );
            assert_eq!(cell.request.counts.total().unwrap(), 1);
            assert_eq!(cell.usage.usage.output_tokens.known_sum, 0);
            assert_eq!(cell.money.valuation.known_usd_picos, 2);
            assert_eq!(cell.money.cost.known_usd_picos, 1);
            assert_eq!(cell.money.wallet_usd.known_usd_picos, 1);
            let paired = &cell.money.paired;
            assert_eq!(
                (
                    paired.pricing[&MoneyCurrency::Cny].original_picos,
                    paired.pricing[&MoneyCurrency::Cny].usd_picos
                ),
                (3, 1)
            );
            assert_eq!(
                (
                    paired.cost[&MoneyCurrency::Cny].original_picos,
                    paired.cost[&MoneyCurrency::Cny].usd_picos
                ),
                (1, 0)
            );
            assert_eq!(
                (
                    paired.wallet[&MoneyCurrency::Usd].original_picos,
                    paired.wallet[&MoneyCurrency::Usd].usd_picos
                ),
                (2, 1)
            );
            assert_eq!(paired.wallet.len(), 1);
            assert_eq!(cell.money.valuation.request_gaps.unknown_usage, 1);
            assert_eq!(cell.money.valuation.request_gaps.unpriced, 1);
        }
    }
}

/// At most one request accumulator plus the explicitly selected page of groups.
/// Tool rows are consumed and released inside their own 512-row keyset pages.
pub(super) struct RequestAccumulator {
    parent: ParentFacts,
    whole: Accumulator,
    selected: Accumulator,
    groups: BTreeMap<OperationsGroup, Accumulator>,
    wallet_amount: i64,
    wallet_required: bool,
    wallet_statuses: [bool; 4],
}
impl RequestAccumulator {
    pub fn new(parent: ParentFacts, plan: &FactReadPlan) -> Result<Self, PersistenceError> {
        let mut value = Self {
            parent,
            whole: Default::default(),
            selected: Default::default(),
            groups: Default::default(),
            wallet_amount: 0,
            wallet_required: false,
            wallet_statuses: [false; 4],
        };
        let owner = value.parent.record.model_id.map(|id| FactOwnerIdentity {
            model: OperationsFrozenIdentity {
                id,
                name: value.parent.display.physical_model_name.clone(),
            },
            provider: OperationsFrozenIdentity {
                id: value
                    .parent
                    .record
                    .provider_id
                    .expect("validated model/provider"),
                name: value.parent.display.provider_name.clone(),
            },
        });
        value.observe(
            plan,
            value.parent.data.usage()?,
            value.parent.data.money()?,
            value.parent.data.pricing_flags,
            closed(&value.parent.data.primary_wallet_settlement_status)?,
            closed(&value.parent.data.primary_pricing_status)?,
            true,
            owner.as_ref(),
        )?;
        Ok(value)
    }
    fn matches(&self, plan: &FactReadPlan, owner: Option<&FactOwnerIdentity>) -> bool {
        let f = plan.selection.filters;
        f.physical_model_id
            .is_none_or(|id| owner.is_some_and(|o| o.model.id == id))
            && plan.group.is_none_or(|group| match group {
                OperationsGroup::Physical(id) => owner.is_some_and(|o| o.model.id == id),
                OperationsGroup::Unknown => {
                    owner.is_none()
                        && (plan.selection.grouping == OperationsGrouping::Physical
                            || self.parent.record.logical_model_id.is_none())
                }
                OperationsGroup::PhysicalDirect => {
                    owner.is_some() && self.parent.record.logical_model_id.is_none()
                }
                OperationsGroup::Logical(id) => self.parent.record.logical_model_id == Some(id),
            })
            && plan
                .groups
                .as_ref()
                .is_none_or(|groups| groups.contains(&self.group(plan, owner).0))
            && f.provider_id.is_none_or(|id| {
                owner
                    .map(|o| o.provider.id)
                    .or(self.parent.record.provider_id)
                    == Some(id)
            })
    }
    fn group(
        &self,
        plan: &FactReadPlan,
        owner: Option<&FactOwnerIdentity>,
    ) -> (OperationsGroup, Option<SelfStatisticsLabel>) {
        let label = |name: Option<String>| {
            name.map(|name| SelfStatisticsLabel {
                name,
                received_at: self.parent.record.received_at,
                request_record_id: self.parent.record.record_id,
            })
        };
        match plan.selection.grouping {
            OperationsGrouping::Physical => owner
                .map(|o| {
                    (
                        OperationsGroup::Physical(o.model.id),
                        label(o.model.name.clone()),
                    )
                })
                .unwrap_or((OperationsGroup::Unknown, None)),
            OperationsGrouping::Logical => self
                .parent
                .record
                .logical_model_id
                .map(|id| {
                    (
                        OperationsGroup::Logical(id),
                        label(self.parent.display.logical_model_name.clone()),
                    )
                })
                .unwrap_or((
                    if owner.is_some() {
                        OperationsGroup::PhysicalDirect
                    } else {
                        OperationsGroup::Unknown
                    },
                    None,
                )),
        }
    }
    fn observe(
        &mut self,
        plan: &FactReadPlan,
        usage: OwnerUsageSummary,
        money: OwnerMoney,
        pricing_flags: i32,
        status: WalletSettlementStatus,
        pricing_status: PricingStatus,
        primary: bool,
        owner: Option<&FactOwnerIdentity>,
    ) -> Result<(), PersistenceError> {
        let diagnostic_pricing = self
            .parent
            .record
            .api_key_id
            .is_none()
            .then_some(pricing_status);
        if diagnostic_pricing.is_some()
            && (money.wallet_amount_picos.get() != 0
                || money
                    .accounting_flags
                    .contains(AccountingFlags::WALLET_USD_INCLUDED))
        {
            return Err(integrity("system diagnostic has saved wallet amount"));
        }
        self.whole.observe(
            usage,
            money,
            pricing_flags,
            status,
            primary,
            diagnostic_pricing,
        )?;
        self.wallet_amount = self
            .wallet_amount
            .checked_add(money.wallet_amount_picos.get())
            .ok_or_else(|| integrity("request wallet sum overflow"))?;
        self.wallet_required |= money
            .accounting_flags
            .contains(AccountingFlags::WALLET_REQUIRED);
        self.wallet_statuses[match status {
            WalletSettlementStatus::NotRequired => 0,
            WalletSettlementStatus::Settled => 1,
            WalletSettlementStatus::PartiallySettled => 2,
            WalletSettlementStatus::Unsettled => 3,
        }] = true;
        if plan.selection.view == OperationsView::Request {
            return Ok(());
        }
        if !self.matches(plan, owner) {
            return Ok(());
        }
        self.selected.observe(
            usage,
            money,
            pricing_flags,
            status,
            primary,
            diagnostic_pricing,
        )?;
        let (group, label) = self.group(plan, owner);
        let projected = plan.projection_groups.as_ref().or(plan.groups.as_ref());
        if plan.group.is_some_and(|g| g != group)
            || projected.is_none_or(|groups| !groups.contains(&group))
        {
            return Ok(());
        }
        let target = self.groups.entry(group).or_default();
        target.label = label;
        target.observe(
            usage,
            money,
            pricing_flags,
            status,
            primary,
            diagnostic_pricing,
        )
    }
    pub fn tool(
        &mut self,
        plan: &FactReadPlan,
        tool: crate::query::RequestToolSummary,
    ) -> Result<(), PersistenceError> {
        let kind: ToolKind = closed(&tool.tool_kind)?;
        closed::<PricingStatus>(&tool.cost_status)?;
        if kind != ToolKind::Search && tool.model_id.is_none()
            || tool.model_id.is_some() && tool.provider_id != self.parent.record.provider_id
        {
            return Err(integrity("tool saved model/provider association"));
        }
        let owner = tool.model_id.map(|id| FactOwnerIdentity {
            model: OperationsFrozenIdentity {
                id,
                name: tool.model_name.clone(),
            },
            provider: OperationsFrozenIdentity {
                id: tool
                    .provider_id
                    .unwrap_or(self.parent.record.provider_id.unwrap_or(0)),
                name: tool.provider_name.clone(),
            },
        });
        self.observe(
            plan,
            tool.usage()?,
            tool.money(self.parent.data.money()?.wallet_currency)?,
            tool.pricing_flags,
            closed(&tool.wallet_settlement_status)?,
            closed(&tool.pricing_status)?,
            false,
            owner.as_ref(),
        )
    }
    pub fn finish(self, plan: &FactReadPlan) -> Result<FactSnapshot, PersistenceError> {
        #[cfg(any(test, feature = "test-support"))]
        let _assembly = crate::runtime::measurement::measure_source_assembly();
        let wallet_status = self.parent.verify_wallet(
            self.wallet_amount,
            self.wallet_required,
            self.wallet_statuses,
        )?;
        let r = &self.parent.record;
        let d = &self.parent.data;
        let status: RequestRecordStatus = closed(&r.status)?;
        let mode: ActualResponseMode = closed(&r.actual_response_mode)?;
        let operation = closed(&r.operation)?;
        let outcome = closed(&r.upstream_outcome)?;
        let dispatched = r.upstream_request_sent_after_ms.is_some();
        let primary = r.model_id.map(|id| FactOwnerIdentity {
            model: OperationsFrozenIdentity {
                id,
                name: self.parent.display.physical_model_name.clone(),
            },
            provider: OperationsFrozenIdentity {
                id: r.provider_id.expect("validated primary provider"),
                name: self.parent.display.provider_name.clone(),
            },
        });
        let failure = classify_quality_failure(QualityFailureEvidence {
            status,
            code: r.error_code.as_deref().map(closed).transpose()?,
            dispatched: Some(dispatched),
            upstream_outcome: Some(outcome),
            upstream_http_status: r
                .upstream_http_status
                .map(u16::try_from)
                .transpose()
                .map_err(integrity)?,
            user_known: r.api_key_id.is_some(),
            primary_model_known: primary.is_some(),
        });
        let dimensions = OperationsDimensions {
            request_record_id: r.record_id,
            received_at: r.received_at,
            user: r.api_key_id.map(|_| OperationsFrozenIdentity {
                id: r.user_id,
                name: Some(self.parent.display.user_name.clone()),
            }),
            api_key: r.api_key_id.map(|id| OperationsFrozenIdentity {
                id,
                name: self.parent.display.api_key_name.clone(),
            }),
            logical_model: r.logical_model_id.map(|id| OperationsFrozenIdentity {
                id,
                name: self.parent.display.logical_model_name.clone(),
            }),
            protocol: closed(&r.downstream_protocol)?,
            operation,
            status,
            response_mode: Some(mode),
            source: match r.request_source.as_str() {
                "STANDARD" => OperationsTrafficSource::Traffic,
                "ADMIN_DIAGNOSTIC" => OperationsTrafficSource::FormalDiagnostic,
                _ => OperationsTrafficSource::Unknown,
            },
            failure_category: failure.map(|f| f.category),
        };
        let timing = QualityTiming {
            total_duration_ms: Some(u64::try_from(r.total_duration_ms).map_err(integrity)?),
            upstream_request_sent_after_ms: r
                .upstream_request_sent_after_ms
                .map(u64::try_from)
                .transpose()
                .map_err(integrity)?,
            first_response_body_after_ms: d
                .first_response_body_after_ms
                .map(u64::try_from)
                .transpose()
                .map_err(integrity)?,
            first_token_after_ms: d
                .first_token_after_ms
                .map(u64::try_from)
                .transpose()
                .map_err(integrity)?,
        }
        .validate()
        .map_err(integrity)?;
        let mut quality = if plan.quality && status == RequestRecordStatus::Success {
            OperationsQualityTotals::observe(
                &QualityRequestInput {
                    status,
                    operation,
                    response_mode: Some(mode),
                    dispatched: Some(dispatched),
                    timing,
                    primary: None,
                    primary_finality: None,
                },
                QualitySelection {
                    status: Some(RequestRecordStatus::Success),
                },
            )
            .map_err(integrity)?
        } else {
            OperationsQualityTotals::default()
        };
        let primary_usage = d.usage()?;
        let rates = if plan.quality {
            RequestOutputRates::observe(
                status,
                mode,
                primary_usage
                    .flags
                    .contains(UsageFlags::SPEED_OUTPUT_COMPLETE)
                    .then(|| {
                        primary_usage.known(cyder_domain::usage::owners::OwnerQuantity::Output)
                    })
                    .flatten(),
                timing.total_duration_ms.unwrap(),
                timing.upstream_request_sent_after_ms,
                timing.first_token_after_ms,
            )
        } else {
            RequestOutputRates::default()
        };
        quality.output_rate = rates.generation;
        quality.end_to_end_output_rate = rates.end_to_end;
        let personal_wallet = self
            .parent
            .integrity
            .account_currency
            .as_deref()
            .map(|c| {
                SelfStatisticsWalletObservation::from_posted_request(
                    wallet_status,
                    c.parse::<AccountCurrency>().map_err(integrity)?,
                    self.wallet_amount,
                    self.parent.integrity.debit_amount_picos,
                )
                .map_err(integrity)
            })
            .transpose()?
            .unwrap_or(SelfStatisticsWalletObservation::Unknown);
        let wallet = Some(if !self.wallet_required {
            OperationsWalletTotals {
                excluded_requests: 1,
                ..Default::default()
            }
        } else {
            OperationsWalletTotals::observe(personal_wallet)
        });
        let request_group = self.group(plan, primary.as_ref());
        let whole = self.whole.finish(
            OperationsView::Request,
            status,
            &quality,
            failure,
            wallet.clone(),
        );
        let projected = if plan.selection.view == OperationsView::Request {
            let (group, label) = request_group;
            let mut cell = whole.clone();
            cell.label = label;
            FactContribution {
                total: whole.clone(),
                groups: BTreeMap::from([(group, cell)]),
            }
        } else {
            FactContribution {
                total: self.selected.finish(
                    OperationsView::Component,
                    status,
                    &quality,
                    failure,
                    None,
                ),
                groups: self
                    .groups
                    .into_iter()
                    .map(|(group, accumulator)| {
                        (
                            group,
                            accumulator.finish(
                                OperationsView::Component,
                                status,
                                &quality,
                                failure,
                                None,
                            ),
                        )
                    })
                    .collect(),
            }
        };
        let usage_status = primary_usage.flags.request_status();
        Ok(FactSnapshot {
            request: FactRequest {
                dimensions,
                provider: r.provider_id.map(|id| OperationsFrozenIdentity {
                    id,
                    name: self.parent.display.provider_name.clone(),
                }),
                api_id: r
                    .api_id
                    .as_deref()
                    .map(closed::<ChannelApiId>)
                    .transpose()?,
                primary,
                totals: totals(&whole),
            },
            selection: plan.selection,
            projected,
            quality,
            failure,
            invalid_timing: false,
            personal_wallet,
            usage_completeness: usage_status.map(|s| {
                if s == UsageStatus::FinalComplete {
                    UsageFactCompleteness::Complete
                } else {
                    UsageFactCompleteness::Partial
                }
            }),
            usage_finality: usage_status.map(|s| {
                if s == UsageStatus::NonFinal {
                    UsageFactFinality::NonFinal
                } else {
                    UsageFactFinality::Final
                }
            }),
        })
    }
}
