//! Additive views of ordinary owner columns, without JSON or money reconstruction.
use super::{CacheRatio, KnownQuantity, StatisticsArithmeticError};
use crate::request_evidence::facts::*;
use crate::request_evidence::facts::{AccountingFlags, UsageFlags};
use crate::request_evidence::facts::{EvidenceError, MoneyCurrency, OwnerMoney};
use crate::usage::owners::{OwnerQuantity, OwnerUsageSummary};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StatisticsGrouping {
    Provider,
    Physical,
    Logical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StatisticsGroup {
    Provider(i64),
    Physical(i64),
    Logical(i64),
    PhysicalDirect,
    Unknown,
}

impl From<super::operations::OperationsGrouping> for StatisticsGrouping {
    fn from(value: super::operations::OperationsGrouping) -> Self {
        match value {
            super::operations::OperationsGrouping::Physical => Self::Physical,
            super::operations::OperationsGrouping::Logical => Self::Logical,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CurrencyAmount {
    pub original_picos: i128,
    pub usd_picos: i128,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MoneyTotals {
    pub pricing: BTreeMap<MoneyCurrency, CurrencyAmount>,
    pub cost: BTreeMap<MoneyCurrency, CurrencyAmount>,
    pub wallet: BTreeMap<MoneyCurrency, CurrencyAmount>,
}
impl MoneyTotals {
    pub fn merge(&mut self, other: &Self) -> Result<(), EvidenceError> {
        let mut next = self.clone();
        for (target, source) in [
            (&mut next.pricing, &other.pricing),
            (&mut next.cost, &other.cost),
            (&mut next.wallet, &other.wallet),
        ] {
            for (currency, amount) in source {
                let entry = target.entry(*currency).or_default();
                entry.original_picos = entry
                    .original_picos
                    .checked_add(amount.original_picos)
                    .ok_or_else(|| invalid("money", "sum overflow"))?;
                entry.usd_picos = entry
                    .usd_picos
                    .checked_add(amount.usd_picos)
                    .ok_or_else(|| invalid("money", "sum overflow"))?;
            }
        }
        *self = next;
        Ok(())
    }
    pub fn observe(&mut self, owner: OwnerMoney) -> Result<(), EvidenceError> {
        self.observe_with_currency(owner, false)
    }

    pub fn observe_with_currency(
        &mut self,
        owner: OwnerMoney,
        known_zero: bool,
    ) -> Result<(), EvidenceError> {
        owner.validate()?;
        let mut next = self.clone();
        fn add(
            map: &mut BTreeMap<MoneyCurrency, CurrencyAmount>,
            currency: Option<MoneyCurrency>,
            p: i64,
            u: i64,
        ) -> Result<(), EvidenceError> {
            // Defaults and excluded owners must not invent a currency series.
            if p == 0 && u == 0 {
                return Ok(());
            }
            let entry = map
                .entry(currency.ok_or_else(|| invalid("money", "missing currency"))?)
                .or_default();
            entry.original_picos = entry
                .original_picos
                .checked_add(i128::from(p))
                .ok_or_else(|| invalid("money", "sum overflow"))?;
            entry.usd_picos = entry
                .usd_picos
                .checked_add(i128::from(u))
                .ok_or_else(|| invalid("money", "sum overflow"))?;
            Ok(())
        }
        let (p, w, u) = (
            owner.amount_picos.get(),
            owner.wallet_amount_picos.get(),
            owner.usd_amount_picos.get(),
        );
        add(&mut next.pricing, owner.pricing_currency, p, u)?;
        if owner
            .accounting_flags
            .contains(AccountingFlags::COST_INCLUDED)
        {
            add(&mut next.cost, owner.pricing_currency, p, u)?;
        }
        if owner
            .accounting_flags
            .contains(AccountingFlags::WALLET_USD_INCLUDED)
        {
            add(&mut next.wallet, owner.wallet_currency, w, u)?;
        }
        if known_zero && let Some(currency) = owner.pricing_currency {
            next.pricing.entry(currency).or_default();
            if owner
                .accounting_flags
                .contains(AccountingFlags::COST_INCLUDED)
            {
                next.cost.entry(currency).or_default();
            }
        }
        *self = next;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UsageTotals {
    pub quantities: [KnownQuantity; 8],
    pub cache_ratio: CacheRatio,
}
impl UsageTotals {
    /// REQUEST samples are unioned across owners before incrementing sample counts.
    pub fn observe_request(
        owners: &[OwnerUsageSummary],
    ) -> Result<Self, StatisticsArithmeticError> {
        Self::observe(owners)
    }
    pub fn observe_owner(owner: OwnerUsageSummary) -> Result<Self, StatisticsArithmeticError> {
        Self::observe(&[owner])
    }
    fn observe(owners: &[OwnerUsageSummary]) -> Result<Self, StatisticsArithmeticError> {
        let mut request = RequestUsageAccumulator::default();
        for owner in owners {
            request.observe(*owner)?;
        }
        Ok(request.finish())
    }
    pub fn merge(&mut self, other: Self) -> Result<(), StatisticsArithmeticError> {
        let mut next = *self;
        for (to, from) in next.quantities.iter_mut().zip(other.quantities) {
            to.merge(from)?;
        }
        next.cache_ratio.merge(other.cache_ratio)?;
        *self = next;
        Ok(())
    }
}

/// Fixed-size request accumulator; tool batches never accumulate owner arrays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestUsageAccumulator {
    applicable: [bool; 8],
    known: [bool; 8],
    sums: [u128; 8],
    input_applicable: bool,
    cache_complete: bool,
    input: u128,
    read: u128,
}
impl Default for RequestUsageAccumulator {
    fn default() -> Self {
        Self {
            applicable: [false; 8],
            known: [false; 8],
            sums: [0; 8],
            input_applicable: false,
            cache_complete: true,
            input: 0,
            read: 0,
        }
    }
}
impl RequestUsageAccumulator {
    pub fn observe(&mut self, owner: OwnerUsageSummary) -> Result<(), StatisticsArithmeticError> {
        let mut next = *self;
        for index in 0..8 {
            let category = match index {
                1 => UsageFlags::INPUT_APPLICABLE,
                2 => UsageFlags::CATEGORY_OUTPUT,
                3 => UsageFlags::CATEGORY_UNCACHED,
                4 => UsageFlags::CATEGORY_READ,
                5 => UsageFlags::CATEGORY_WRITE,
                _ => 0,
            };
            if category != 0 && !owner.flags.contains(category) {
                continue;
            }
            next.applicable[index] |= category != 0 || owner.flags.status().is_some();
            if owner.flags.known(index) {
                next.known[index] = true;
                next.sums[index] = next.sums[index]
                    .checked_add(owner.values[index].get() as u128)
                    .ok_or(StatisticsArithmeticError::Overflow)?;
            }
        }
        if owner.flags.contains(UsageFlags::INPUT_APPLICABLE) {
            next.input_applicable = true;
            next.cache_complete &= owner.flags.contains(UsageFlags::CACHE_PAIR_COMPLETE);
            next.input = next
                .input
                .checked_add(owner.values[OwnerQuantity::Input as usize].get() as u128)
                .ok_or(StatisticsArithmeticError::Overflow)?;
            next.read = next
                .read
                .checked_add(owner.values[OwnerQuantity::CacheRead as usize].get() as u128)
                .ok_or(StatisticsArithmeticError::Overflow)?;
        }
        *self = next;
        Ok(())
    }
    pub fn finish(self) -> UsageTotals {
        UsageTotals {
            quantities: std::array::from_fn(|i| {
                if self.applicable[i] {
                    KnownQuantity {
                        known_sum: self.sums[i],
                        known_samples: u64::from(self.known[i]),
                        unknown_samples: u64::from(!self.known[i]),
                    }
                } else {
                    KnownQuantity::default()
                }
            }),
            cache_ratio: if self.input_applicable
                && self.cache_complete
                && self.input > 0
                && self.read <= self.input
            {
                CacheRatio {
                    read_tokens: self.read,
                    total_input_tokens: self.input,
                    valid_components: 1,
                }
            } else {
                CacheRatio::default()
            },
        }
    }
}

/// Display eligibility is independent of terminal success. Performance queries add SUCCESS.
pub fn request_output_speed(
    mode: crate::enums::ActualResponseMode,
    primary: OwnerUsageSummary,
    total_ms: u64,
    sent_ms: Option<u64>,
    first_token_ms: Option<u64>,
) -> Option<super::speed::OutputSpeed> {
    super::speed::output_speed(
        mode,
        primary
            .flags
            .contains(UsageFlags::SPEED_OUTPUT_COMPLETE)
            .then(|| primary.known(OwnerQuantity::Output))
            .flatten(),
        total_ms,
        sent_ms,
        first_token_ms,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enums::ActualResponseMode;
    use crate::usage::owners::summarize_owner_usage;
    fn owner(input: Option<u64>, read: Option<u64>) -> OwnerUsageSummary {
        let mut usage: Vec<BillingUsage> = vec![];
        for (cache, value) in [("UNCACHED", input), ("READ", read)] {
            let mut q = serde_json::json!({"measure":"TOKEN","direction":"INPUT","modality":"TEXT","cache_kind":cache,"purpose":"STANDARD","accounting_role":"CHARGEABLE"});
            if let Some(n) = value {
                q["quantity"] = serde_json::json!(n.to_string());
                q["source"] = serde_json::json!("PROVIDER_REPORTED");
            } else {
                q["unknown_reason"] = serde_json::json!("NOT_OBSERVED");
            }
            usage.push(serde_json::from_value(q).unwrap());
        }
        summarize_owner_usage(&usage, Some(UsageStatus::FinalPartial)).unwrap()
    }
    fn n(value: i64) -> Nonnegative {
        Nonnegative::try_new(value).unwrap()
    }
    #[test]
    fn request_samples_are_once_per_metric_and_cache_requires_every_input_owner() {
        let primary = owner(Some(90), Some(10));
        let tool = owner(Some(40), Some(10));
        let totals = UsageTotals::observe_request(&[primary, tool]).unwrap();
        assert_eq!(
            totals.quantities[1],
            KnownQuantity {
                known_sum: 150,
                known_samples: 1,
                unknown_samples: 0
            }
        );
        assert_eq!(totals.cache_ratio.ratio_parts(), Some((20, 150)));
        assert_eq!(totals.cache_ratio.valid_components, 1);
        let unknown = owner(None, None);
        let totals = UsageTotals::observe_request(&[primary, unknown]).unwrap();
        assert_eq!(totals.quantities[1].known_sum, 100);
        assert_eq!(totals.quantities[1].known_samples, 1);
        assert_eq!(totals.cache_ratio, CacheRatio::default());
        let image_only = OwnerUsageSummary {
            flags: UsageFlags::default().with_status(Some(UsageStatus::FinalComplete)),
            ..Default::default()
        };
        assert_eq!(
            UsageTotals::observe_request(&[primary, image_only])
                .unwrap()
                .cache_ratio
                .ratio_parts(),
            Some((10, 100))
        );
        assert_eq!(
            UsageTotals::observe_request(&[owner(Some(0), Some(0))])
                .unwrap()
                .cache_ratio,
            CacheRatio::default()
        );
    }
    #[test]
    fn streaming_tool_batches_keep_one_request_sample_and_require_every_cache_pair() {
        let mut request = RequestUsageAccumulator::default();
        for _ in 0..513 {
            request.observe(owner(Some(90), Some(10))).unwrap();
        }
        let totals = request.finish();
        assert_eq!(totals.quantities[1].known_sum, 51_300);
        assert_eq!(totals.quantities[1].known_samples, 1);
        assert_eq!(totals.cache_ratio.ratio_parts(), Some((5130, 51_300)));
        assert_eq!(totals.cache_ratio.valid_components, 1);
        request.observe(owner(None, None)).unwrap();
        assert_eq!(request.finish().quantities[1].known_samples, 1);
        assert_eq!(request.finish().cache_ratio, CacheRatio::default());
    }
    #[test]
    fn inapplicable_input_and_output_do_not_become_missing_token_samples() {
        let image = OwnerUsageSummary {
            flags: UsageFlags::default().with_status(Some(UsageStatus::FinalComplete)),
            ..Default::default()
        };
        let totals = UsageTotals::observe_owner(image).unwrap();
        assert_eq!(totals.quantities[1], KnownQuantity::default());
        assert_eq!(totals.quantities[2], KnownQuantity::default());
        let unknown = owner(None, None);
        assert_eq!(
            UsageTotals::observe_owner(unknown).unwrap().quantities[1].unknown_samples,
            1
        );
    }
    #[test]
    fn saved_money_merge_is_wide_paired_and_atomic_on_overflow() {
        let mut total = MoneyTotals::default();
        total.wallet.insert(
            MoneyCurrency::Cny,
            CurrencyAmount {
                original_picos: i64::MAX as i128,
                usd_picos: 0,
            },
        );
        total.merge(&total.clone()).unwrap();
        assert_eq!(
            total.wallet[&MoneyCurrency::Cny].original_picos,
            2 * i64::MAX as i128
        );
        assert_eq!(total.wallet[&MoneyCurrency::Cny].usd_picos, 0);
        total.pricing.insert(
            MoneyCurrency::Usd,
            CurrencyAmount {
                original_picos: i128::MAX,
                usd_picos: 0,
            },
        );
        let before = total.clone();
        assert!(total.merge(&before).is_err());
        assert_eq!(total, before);
    }
    #[test]
    fn money_uses_the_same_owner_set_for_original_and_usd_and_wide_sums() {
        let mut totals = MoneyTotals::default();
        let money = |p, w, u, bits| OwnerMoney {
            pricing_currency: Some(MoneyCurrency::Usd),
            wallet_currency: Some(MoneyCurrency::Cny),
            amount_picos: n(p),
            wallet_amount_picos: n(w),
            usd_amount_picos: n(u),
            accounting_flags: AccountingFlags::try_new(bits).unwrap(),
        };
        totals.observe(money(1, 0, 1, 2)).unwrap();
        assert!(totals.wallet.is_empty());
        totals.observe(money(2, 1, 2, 7)).unwrap();
        totals.observe(money(1, 1, 0, 6)).unwrap();
        assert_eq!(
            totals.pricing[&MoneyCurrency::Usd],
            CurrencyAmount {
                original_picos: 4,
                usd_picos: 3
            }
        );
        assert_eq!(
            totals.cost[&MoneyCurrency::Usd],
            CurrencyAmount {
                original_picos: 2,
                usd_picos: 2
            }
        );
        assert_eq!(
            totals.wallet[&MoneyCurrency::Cny],
            CurrencyAmount {
                original_picos: 2,
                usd_picos: 2
            }
        );
        for _ in 0..2 {
            totals.observe(money(i64::MAX, 0, i64::MAX, 1)).unwrap();
        }
        assert_eq!(
            totals.cost[&MoneyCurrency::Usd].usd_picos,
            2 + 2 * i128::from(i64::MAX)
        );
        let before = totals.clone();
        assert!(totals.observe(money(1, 1, 1, 2)).is_err());
        assert_eq!(totals, before);
        let mut zero = MoneyTotals::default();
        zero.observe(money(0, 0, 0, 0)).unwrap();
        assert_eq!(zero, MoneyTotals::default());
    }
    #[test]
    fn display_speed_uses_primary_eligibility_without_a_request_success_gate() {
        let mut primary = OwnerUsageSummary::default();
        primary.flags =
            UsageFlags::try_new(UsageFlags::known_bit(2) | UsageFlags::SPEED_OUTPUT_COMPLETE | 2)
                .unwrap();
        primary.values[2] = n(11);
        let speed = request_output_speed(
            ActualResponseMode::Streaming,
            primary,
            100,
            Some(0),
            Some(50),
        )
        .unwrap();
        assert_eq!(
            (speed.tokens, speed.interval_ms, speed.approximate),
            (10, 50, false)
        );
        primary.flags = UsageFlags::try_new(UsageFlags::known_bit(2) | 2).unwrap();
        assert!(
            request_output_speed(
                ActualResponseMode::Streaming,
                primary,
                100,
                Some(0),
                Some(50)
            )
            .is_none()
        );
    }
}
