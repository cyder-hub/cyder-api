//! A primary and optional executed tool contribute to one retained request.
//! No component identity, ordinal, legacy settlement or USD append is rebuilt.
use super::RequestUsageTotalsV22;
use crate::{
    channel::ChannelApiId,
    request_evidence::v22::UsageDimensionV22,
    statistics::{KnownQuantity, TokenTotals, operations::*, self_statistics::SelfStatisticsLabel},
};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerStatisticsV22 {
    pub model: OperationsFrozenIdentity,
    pub provider: OperationsFrozenIdentity,
    pub usage: Option<RequestUsageTotalsV22>,
    pub tokens: TokenTotals,
    pub quantities: BTreeMap<UsageDimensionV22, KnownQuantity>,
    pub valuation: OperationsMoneyObservation,
    pub cost: OperationsMoneyObservation,
    pub wallet_usd: OperationsMoneyObservation,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatisticsTotalsV22 {
    pub requests: OperationsRequestCounts,
    pub owner_count: u64,
    pub usage: RequestUsageTotalsV22,
    pub tokens: TokenTotals,
    pub quantities: BTreeMap<UsageDimensionV22, KnownQuantity>,
    pub valuation: OperationsMoneyTotals,
    pub cost: OperationsMoneyTotals,
    pub wallet_usd: OperationsMoneyTotals,
    pub wallet: Option<OperationsWalletTotals>,
}
impl StatisticsTotalsV22 {
    pub fn empty(view: OperationsView) -> Self {
        Self {
            wallet: (view == OperationsView::Request).then(OperationsWalletTotals::default),
            ..Default::default()
        }
    }
    pub fn merge(&mut self, other: &Self) -> Result<(), OperationsError> {
        let mut next = self.clone();
        next.requests.merge(other.requests)?;
        next.owner_count = next
            .owner_count
            .checked_add(other.owner_count)
            .ok_or(crate::statistics::StatisticsArithmeticError::Overflow)?;
        next.usage.merge(&other.usage)?;
        next.tokens.merge(other.tokens)?;
        for (key, value) in &other.quantities {
            next.quantities.entry(*key).or_default().merge(*value)?;
        }
        next.valuation.merge(&other.valuation)?;
        next.cost.merge(&other.cost)?;
        next.wallet_usd.merge(&other.wallet_usd)?;
        match (&mut next.wallet, &other.wallet) {
            (Some(a), Some(b)) => a.merge(b)?,
            (None, None) => {}
            _ => return Err(OperationsError::InvalidMoney),
        }
        *self = next;
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestStatisticsV22 {
    pub dimensions: OperationsDimensions,
    pub api_id: Option<ChannelApiId>,
    pub primary: Option<OwnerStatisticsV22>,
    pub tool: Option<OwnerStatisticsV22>,
    pub totals: StatisticsTotalsV22,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsGroupV22 {
    pub totals: StatisticsTotalsV22,
    pub label: Option<SelfStatisticsLabel>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsProjectionV22 {
    pub total: StatisticsTotalsV22,
    pub groups: BTreeMap<OperationsGroup, StatisticsGroupV22>,
}

impl RequestStatisticsV22 {
    pub fn dimensions(&self) -> &OperationsDimensions {
        &self.dimensions
    }
    pub fn project(
        &self,
        selection: OperationsSelection,
    ) -> Result<StatisticsProjectionV22, OperationsError> {
        selection.filters.validate()?;
        let empty = || StatisticsProjectionV22 {
            total: StatisticsTotalsV22::empty(selection.view),
            groups: BTreeMap::new(),
        };
        let f = selection.filters;
        let d = &self.dimensions;
        let identity = |filter: Option<i64>, actual: Option<&OperationsFrozenIdentity>| {
            filter.is_none_or(|id| actual.is_some_and(|a| a.id == id))
        };
        if !identity(f.user_id, d.user.as_ref())
            || !identity(f.api_key_id, d.api_key.as_ref())
            || !identity(f.logical_model_id, d.logical_model.as_ref())
            || !identity(f.primary_model_id, self.primary.as_ref().map(|p| &p.model))
            || f.protocol.is_some_and(|p| p != d.protocol)
            || f.operation.is_some_and(|o| o != d.operation)
            || f.status.is_some_and(|s| s != d.status)
            || f.response_mode.is_some_and(|m| Some(m) != d.response_mode)
            || f.source.is_some_and(|s| s != d.source)
            || f.failure_category
                .is_some_and(|c| Some(c) != d.failure_category)
            || f.channel_api.is_some_and(|a| Some(a) != self.api_id)
        {
            return Ok(empty());
        }
        let matches = |owner: Option<&OwnerStatisticsV22>| {
            identity(f.physical_model_id, owner.map(|o| &o.model))
                && identity(f.provider_id, owner.map(|o| &o.provider))
        };
        let label = |identity: &OperationsFrozenIdentity| {
            identity.name.as_ref().map(|name| SelfStatisticsLabel {
                received_at: d.received_at,
                request_record_id: d.request_record_id,
                name: name.clone(),
            })
        };
        let group = |owner: Option<&OwnerStatisticsV22>| match selection.grouping {
            OperationsGrouping::Logical => d
                .logical_model
                .as_ref()
                .map(|l| (OperationsGroup::Logical(l.id), label(l)))
                .unwrap_or_else(|| {
                    if owner.is_some() {
                        (OperationsGroup::PhysicalDirect, None)
                    } else {
                        (OperationsGroup::Unknown, None)
                    }
                }),
            OperationsGrouping::Physical => owner
                .map(|o| (OperationsGroup::Physical(o.model.id), label(&o.model)))
                .unwrap_or((OperationsGroup::Unknown, None)),
        };
        if selection.view == OperationsView::Request {
            if !matches(self.primary.as_ref()) {
                return Ok(empty());
            }
            let (key, label) = group(self.primary.as_ref());
            return Ok(StatisticsProjectionV22 {
                total: self.totals.clone(),
                groups: BTreeMap::from([(
                    key,
                    StatisticsGroupV22 {
                        totals: self.totals.clone(),
                        label,
                    },
                )]),
            });
        }
        let owners = self
            .primary
            .iter()
            .map(|o| (true, o))
            .chain(self.tool.iter().map(|o| (false, o)))
            .filter(|(_, o)| matches(Some(o)))
            .collect::<Vec<_>>();
        let fold=|owners:&[(bool,&OwnerStatisticsV22)]|->Result<StatisticsTotalsV22,OperationsError> {
            let mut total=StatisticsTotalsV22::empty(OperationsView::Component);
            if owners.iter().any(|(primary,_)|*primary) {total.requests=OperationsRequestCounts::one(d.status);}
            total.owner_count=owners.len() as u64;
            for (_,owner) in owners {
                if let Some(usage)=&owner.usage {total.usage.merge(usage)?;}
                total.tokens.merge(owner.tokens)?;
                for (key,value) in &owner.quantities {total.quantities.entry(*key).or_default().merge(*value)?;}
            }
            // Both owners share this parent. Reason flags are unioned before counting.
            total.valuation=OperationsMoneyTotals::from_observations(owners.iter().map(|(_,o)|&o.valuation))?;
            total.cost=OperationsMoneyTotals::from_observations(owners.iter().map(|(_,o)|&o.cost))?;
            total.wallet_usd=OperationsMoneyTotals::from_observations(owners.iter().map(|(_,o)|&o.wallet_usd))?;
            Ok(total)
        };
        let total = fold(&owners)?;
        let mut grouped = BTreeMap::<
            OperationsGroup,
            (
                Vec<(bool, &OwnerStatisticsV22)>,
                Option<SelfStatisticsLabel>,
            ),
        >::new();
        for (primary, owner) in owners {
            let (key, label) = group(Some(owner));
            grouped
                .entry(key)
                .or_insert_with(|| (Vec::new(), label))
                .0
                .push((primary, owner));
        }
        let groups = grouped
            .into_iter()
            .map(|(key, (owners, label))| {
                Ok((
                    key,
                    StatisticsGroupV22 {
                        totals: fold(&owners)?,
                        label,
                    },
                ))
            })
            .collect::<Result<_, OperationsError>>()?;
        Ok(StatisticsProjectionV22 { total, groups })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{enums::*, request_evidence::v22::PricingStatusV22};
    fn money(picos: i64) -> OperationsMoneyObservation {
        OperationsMoneyObservation {
            amount: OperationsMoneyAmount::RecordedUsd {
                picos: Some(picos),
                status: PricingStatusV22::Rated,
            },
            gaps: Default::default(),
        }
    }
    fn excluded() -> OperationsMoneyObservation {
        OperationsMoneyObservation {
            amount: OperationsMoneyAmount::Excluded(OperationsMoneyExclusion::Policy),
            gaps: Default::default(),
        }
    }
    fn request() -> RequestStatisticsV22 {
        let owner = |id, valuation, cost, wallet| OwnerStatisticsV22 {
            model: OperationsFrozenIdentity {
                id,
                name: Some(format!("model-{id}")),
            },
            provider: OperationsFrozenIdentity {
                id: 1,
                name: Some("provider".into()),
            },
            usage: None,
            tokens: Default::default(),
            quantities: Default::default(),
            valuation: money(valuation),
            cost,
            wallet_usd: wallet,
        };
        let primary = owner(10, 5, excluded(), money(5));
        let tool = owner(20, 2, money(2), excluded());
        let mut totals = StatisticsTotalsV22::empty(OperationsView::Request);
        totals.requests = OperationsRequestCounts::one(RequestRecordStatus::Success);
        totals.owner_count = 2;
        totals.valuation =
            OperationsMoneyTotals::from_observations([&primary.valuation, &tool.valuation])
                .unwrap();
        totals.cost =
            OperationsMoneyTotals::from_observations([&primary.cost, &tool.cost]).unwrap();
        totals.wallet_usd =
            OperationsMoneyTotals::from_observations([&primary.wallet_usd, &tool.wallet_usd])
                .unwrap();
        RequestStatisticsV22 {
            dimensions: OperationsDimensions {
                request_record_id: 100,
                received_at: 200,
                user: Some(OperationsFrozenIdentity {
                    id: 7,
                    name: Some("user".into()),
                }),
                api_key: Some(OperationsFrozenIdentity {
                    id: 8,
                    name: Some("key".into()),
                }),
                logical_model: Some(OperationsFrozenIdentity {
                    id: 40,
                    name: Some("old-logical".into()),
                }),
                protocol: DownstreamProtocol::Openai,
                operation: RequestOperation::Conversation,
                status: RequestRecordStatus::Success,
                response_mode: Some(ActualResponseMode::NonStreaming),
                source: OperationsTrafficSource::Traffic,
                failure_category: None,
            },
            api_id: Some(ChannelApiId::ChatCompletions),
            primary: Some(primary),
            tool: Some(tool),
            totals,
        }
    }
    fn selection(view: OperationsView) -> OperationsSelection {
        OperationsSelection {
            view,
            grouping: OperationsGrouping::Physical,
            money_metric: OperationsMoneyMetric::Valuation,
            filters: Default::default(),
        }
    }
    #[test]
    fn primary_owns_request_count_and_all_three_usd_views_conserve_the_saved_total() {
        let request = request();
        let p = request
            .project(selection(OperationsView::Component))
            .unwrap();
        assert_eq!(p.total.requests.total().unwrap(), 1);
        assert_eq!(
            p.groups[&OperationsGroup::Physical(20)]
                .totals
                .requests
                .total()
                .unwrap(),
            0
        );
        for metric in [
            OperationsMoneyMetric::Valuation,
            OperationsMoneyMetric::Cost,
            OperationsMoneyMetric::WalletDebit,
        ] {
            let choose = |t: &StatisticsTotalsV22| match metric {
                OperationsMoneyMetric::Valuation => t.valuation.known_usd_picos,
                OperationsMoneyMetric::Cost => t.cost.known_usd_picos,
                OperationsMoneyMetric::WalletDebit => t.wallet_usd.known_usd_picos,
            };
            assert_eq!(
                p.groups.values().map(|g| choose(&g.totals)).sum::<i128>(),
                choose(&request.totals)
            );
        }
        let mut selected = selection(OperationsView::Component);
        selected.filters.physical_model_id = Some(20);
        selected.money_metric = OperationsMoneyMetric::WalletDebit;
        let p = request.project(selected).unwrap();
        assert_eq!(p.total.requests.total().unwrap(), 0);
        assert_eq!(p.total.valuation.known_usd_picos, 2);
        assert_eq!(p.total.wallet_usd.known_usd_picos, 0);
        selected.filters.primary_model_id = Some(999);
        assert!(request.project(selected).unwrap().groups.is_empty());
        selected.filters.primary_model_id = None;
        selected.view = OperationsView::Request;
        assert!(request.project(selected).unwrap().groups.is_empty());
    }
    #[test]
    fn same_parent_reason_union_is_counted_once_and_other_users_never_participate() {
        let mut request = request();
        for owner in [&mut request.primary, &mut request.tool] {
            let o = owner.as_mut().unwrap();
            o.valuation.gaps.unpriced = true;
            o.valuation.gaps.unknown_usage = true;
        }
        let mut selected = selection(OperationsView::Component);
        selected.grouping = OperationsGrouping::Logical;
        let p = request.project(selected).unwrap();
        let money = &p.groups[&OperationsGroup::Logical(40)].totals.valuation;
        assert_eq!(
            (
                money.affected_requests,
                money.request_gaps.unpriced,
                money.request_gaps.unknown_usage
            ),
            (1, 1, 1)
        );
        assert_eq!(
            p.groups[&OperationsGroup::Logical(40)]
                .totals
                .requests
                .total()
                .unwrap(),
            1
        );
        selected.filters.user_id = Some(99);
        assert!(request.project(selected).unwrap().groups.is_empty());
    }
    #[test]
    fn native_total_merge_is_wide_and_overflow_is_atomic() {
        let mut totals = request().totals;
        totals.valuation.known_usd_picos = i128::from(i64::MAX);
        totals.merge(&totals.clone()).unwrap();
        assert_eq!(totals.valuation.known_usd_picos, 2 * i128::from(i64::MAX));
        totals.requests.success = u64::MAX;
        let before = totals.clone();
        assert!(totals.merge(&request().totals).is_err());
        assert_eq!(totals, before);
    }
}
