use super::super::self_statistics::SelfStatisticsWalletTotals;
use super::*;
use crate::cost::rate_card::CurrencyCode;
use crate::enums::AccountCurrency;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OperationsRequestCounts {
    pub success: u64,
    pub error: u64,
    pub cancelled: u64,
}
impl OperationsRequestCounts {
    pub const fn one(status: RequestRecordStatus) -> Self {
        Self {
            success: if matches!(status, RequestRecordStatus::Success) {
                1
            } else {
                0
            },
            error: if matches!(status, RequestRecordStatus::Error) {
                1
            } else {
                0
            },
            cancelled: if matches!(status, RequestRecordStatus::Cancelled) {
                1
            } else {
                0
            },
        }
    }
    pub fn total(self) -> Result<u64, OperationsError> {
        self.success
            .checked_add(self.error)
            .and_then(|n| n.checked_add(self.cancelled))
            .ok_or(StatisticsArithmeticError::Overflow.into())
    }
    pub fn merge(&mut self, other: Self) -> Result<(), OperationsError> {
        let next = Self {
            success: self
                .success
                .checked_add(other.success)
                .ok_or(StatisticsArithmeticError::Overflow)?,
            error: self
                .error
                .checked_add(other.error)
                .ok_or(StatisticsArithmeticError::Overflow)?,
            cancelled: self
                .cancelled
                .checked_add(other.cancelled)
                .ok_or(StatisticsArithmeticError::Overflow)?,
        };
        next.total()?;
        *self = next;
        Ok(())
    }
}

/// Currency-isolated ledger totals. Unknown/pending requests have no guessed
/// currency; cross-User wallet debits are never added across currencies.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OperationsWalletTotals {
    pub currencies: BTreeMap<CurrencyCode, SelfStatisticsWalletTotals>,
    pub unknown_requests: u64,
    pub pending_requests: u64,
    /// Explicit frozen no-wallet policy; absence of a ledger alone cannot set it.
    pub excluded_requests: u64,
}
impl OperationsWalletTotals {
    pub fn complete_debit_picos(&self, currency: AccountCurrency) -> Option<i128> {
        if self.unknown_requests > 0 || self.pending_requests > 0 {
            return None;
        }
        let code = CurrencyCode::parse(currency.as_str()).expect("registered account currency");
        self.currencies.get(&code)?.complete_debit_picos()
    }
    pub fn observe(value: SelfStatisticsWalletObservation) -> Self {
        let mut result = Self::default();
        let totals = SelfStatisticsWalletTotals::observe(value);
        match value {
            SelfStatisticsWalletObservation::Debit(_) => {
                let code =
                    CurrencyCode::parse(totals.currency.expect("verified debit currency").as_str())
                        .expect("registered account currency");
                result.currencies.insert(code, totals);
            }
            SelfStatisticsWalletObservation::Unknown => result.unknown_requests = 1,
            SelfStatisticsWalletObservation::Pending => result.pending_requests = 1,
        }
        result
    }
    pub fn merge(&mut self, other: &Self) -> Result<(), OperationsError> {
        for (currency, total) in self.currencies.iter().chain(&other.currencies) {
            if total
                .currency
                .is_none_or(|c| c.as_str() != currency.as_str())
                || total.known_debit_picos < 0
                || total.partial_requests > total.known_requests
            {
                return Err(OperationsError::InvalidMoney);
            }
        }
        let mut next = self.clone();
        for (currency, total) in &other.currencies {
            next.currencies
                .entry(currency.clone())
                .or_default()
                .merge(*total)?;
        }
        next.unknown_requests = next
            .unknown_requests
            .checked_add(other.unknown_requests)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        next.pending_requests = next
            .pending_requests
            .checked_add(other.pending_requests)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        next.excluded_requests = next
            .excluded_requests
            .checked_add(other.excluded_requests)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        *self = next;
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OperationsTotals {
    /// Parent requests are unique within this row. COMPONENT group request
    /// counts overlap across groups and must not be summed into a page total.
    pub requests: OperationsRequestCounts,
    pub component_count: u64,
    pub tokens: TokenTotals,
    pub usage: OperationsUsageTotals,
    pub valuation: OperationsMoneyTotals,
    pub cost: OperationsMoneyTotals,
    /// None in COMPONENT: request-level ledger debits have no allocation here.
    pub wallet: Option<OperationsWalletTotals>,
}
impl OperationsTotals {
    pub fn empty(view: OperationsView) -> Self {
        Self {
            wallet: (view == OperationsView::Request).then(OperationsWalletTotals::default),
            ..Self::default()
        }
    }
    /// Merge disjoint request contributions/buckets only. Replay is rejected by
    /// the persistence marker, not by counting component rows as new requests.
    pub fn merge(&mut self, other: &Self) -> Result<(), OperationsError> {
        if self.wallet.is_some() != other.wallet.is_some() {
            return Err(OperationsError::ComponentWalletDebit);
        }
        let mut next = self.clone();
        next.requests.merge(other.requests)?;
        next.component_count = next
            .component_count
            .checked_add(other.component_count)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        next.tokens.merge(other.tokens)?;
        next.usage.merge(&other.usage)?;
        next.valuation.merge(&other.valuation)?;
        next.cost.merge(&other.cost)?;
        if let (Some(a), Some(b)) = (&mut next.wallet, &other.wallet) {
            a.merge(b)?;
        }
        *self = next;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsGroupContribution {
    pub totals: OperationsTotals,
    pub label: Option<SelfStatisticsLabel>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsRequestContribution {
    pub total: OperationsTotals,
    pub groups: BTreeMap<OperationsGroup, OperationsGroupContribution>,
}

fn totals(
    request: &OperationsRequest,
    components: &[&OperationsComponent],
    view: OperationsView,
    counted: bool,
) -> Result<OperationsTotals, OperationsError> {
    let mut tokens = TokenTotals::default();
    let mut usage = OperationsUsageTotals::default();
    for component in components {
        tokens.merge(component.tokens)?;
        usage.merge(&component.usage)?;
    }
    Ok(OperationsTotals {
        requests: if counted {
            OperationsRequestCounts::one(request.dimensions.status)
        } else {
            OperationsRequestCounts::default()
        },
        component_count: components.len() as u64,
        tokens,
        usage,
        valuation: OperationsMoneyTotals::components(
            components.iter().map(|c| &c.input.valuation),
        )?,
        cost: OperationsMoneyTotals::components(components.iter().map(|c| &c.input.cost))?,
        wallet: (view == OperationsView::Request).then(|| {
            if counted {
                OperationsWalletTotals::observe(request.wallet)
            } else {
                OperationsWalletTotals::default()
            }
        }),
    })
}

fn group(
    request: &OperationsRequest,
    component: Option<&OperationsComponent>,
    grouping: OperationsGrouping,
) -> (OperationsGroup, Option<SelfStatisticsLabel>) {
    let model = component.and_then(|c| c.input.model.as_ref());
    match grouping {
        OperationsGrouping::Physical => model.map_or((OperationsGroup::Unknown, None), |m| {
            (
                OperationsGroup::Physical(m.id),
                m.label(&request.dimensions),
            )
        }),
        OperationsGrouping::Logical => request.dimensions.logical_model.as_ref().map_or_else(
            || {
                if model.is_some() {
                    (OperationsGroup::PhysicalDirect, None)
                } else {
                    (OperationsGroup::Unknown, None)
                }
            },
            |m| (OperationsGroup::Logical(m.id), m.label(&request.dimensions)),
        ),
    }
}

/// Bounded per-request contributions (at most eight groups), suitable for
/// transactional deltas. Whole-range totals are independent of group pages.
pub fn project_operations_request(
    request: &OperationsRequest,
    selection: OperationsSelection,
) -> Result<OperationsRequestContribution, OperationsError> {
    selection.validate()?;
    // Historical component projections have no saved wallet USD allocation.
    if selection.view == OperationsView::Component
        && selection.money_metric == OperationsMoneyMetric::WalletDebit
    {
        return Err(OperationsError::ComponentWalletDebit);
    }
    if !selection.filters.matches_request(request) {
        return Ok(OperationsRequestContribution {
            total: totals(request, &[], selection.view, false)?,
            groups: BTreeMap::new(),
        });
    }
    let mut groups = BTreeMap::new();
    match selection.view {
        OperationsView::Request => {
            if !selection.filters.matches_component(request.primary()) {
                return Ok(OperationsRequestContribution {
                    total: totals(request, &[], selection.view, false)?,
                    groups,
                });
            }
            let all = request.components.iter().collect::<Vec<_>>();
            let total = totals(request, &all, selection.view, true)?;
            let (key, label) = group(request, request.primary(), selection.grouping);
            groups.insert(
                key,
                OperationsGroupContribution {
                    totals: total.clone(),
                    label,
                },
            );
            Ok(OperationsRequestContribution { total, groups })
        }
        OperationsView::Component => {
            let matched = request
                .components
                .iter()
                .filter(|c| selection.filters.matches_component(Some(c)))
                .collect::<Vec<_>>();
            let total = totals(request, &matched, selection.view, !matched.is_empty())?;
            let mut grouped = BTreeMap::<
                OperationsGroup,
                (Vec<&OperationsComponent>, Option<SelfStatisticsLabel>),
            >::new();
            for component in &matched {
                let (key, label) = group(request, Some(component), selection.grouping);
                let entry = grouped.entry(key).or_insert_with(|| (Vec::new(), label));
                entry.0.push(component);
            }
            for (key, (components, label)) in grouped {
                groups.insert(
                    key,
                    OperationsGroupContribution {
                        totals: totals(request, &components, selection.view, true)?,
                        label,
                    },
                );
            }
            Ok(OperationsRequestContribution { total, groups })
        }
    }
}
