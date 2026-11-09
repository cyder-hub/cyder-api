use super::super::{KnownQuantity, self_statistics::SelfStatisticsUsageRole};
use super::{OperationsError, SelfStatisticsUsageQuantity, StatisticsArithmeticError};
use crate::usage::observation::{UsageQuantityKey, UsageQuantityValue};
use std::collections::{BTreeMap, BTreeSet};

/// All explicit effective leaves, including images and non-text token units.
/// Parent containers, reconciliation totals and detail observations do not add
/// usage a second time. Keys keep measure/modality/purpose/cache/scope separate.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OperationsUsageTotals {
    pub quantities: BTreeMap<UsageQuantityKey, KnownQuantity>,
}
impl OperationsUsageTotals {
    pub(super) fn from_quantities(
        values: &[SelfStatisticsUsageQuantity],
    ) -> Result<Self, OperationsError> {
        let mut total = Self::default();
        let mut seen = BTreeSet::new();
        for value in values {
            if !matches!(
                value.role,
                SelfStatisticsUsageRole::Chargeable | SelfStatisticsUsageRole::BillableLeaf
            ) {
                continue;
            }
            if !seen.insert(value.key) {
                return Err(OperationsError::InvalidUsage);
            }
            let amount = match value.value {
                UsageQuantityValue::Known { quantity, .. } => {
                    if quantity > i64::MAX as u64 {
                        return Err(StatisticsArithmeticError::Overflow.into());
                    }
                    Some(quantity)
                }
                UsageQuantityValue::Unknown { .. } => None,
                UsageQuantityValue::NotApplicable => continue,
            };
            total.quantities.entry(value.key).or_default().add(amount)?;
        }
        Ok(total)
    }
    pub fn merge(&mut self, other: &Self) -> Result<(), OperationsError> {
        let mut next = self.clone();
        for (key, value) in &other.quantities {
            next.quantities.entry(*key).or_default().merge(*value)?;
        }
        *self = next;
        Ok(())
    }
}
