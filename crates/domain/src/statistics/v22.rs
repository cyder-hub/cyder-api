//! Integer-only statistics from saved request summaries, without re-rating.
pub const QUALITY_METRIC_DEFINITION_VERSION_V22: u16 = 2;
mod projection;
use super::{CacheRatio, KnownQuantity, StatisticsArithmeticError, quality::QualityOutputRate};
use crate::{
    enums::{ActualResponseMode, RequestRecordStatus},
    usage::v22::UsageSummaryV22,
};

/// Categories are disclosed quantities; totals and cache sample eligibility
/// use reconciled all-modality values rather than assuming a text partition.
pub fn billing_token_totals_v22(
    usage: &[crate::request_evidence::v22::UsageV22],
    summary: &UsageSummaryV22,
) -> Result<super::TokenTotals, crate::request_evidence::v22::EvidenceV22Error> {
    use crate::{
        request_evidence::v22::BillingUsageRoleV22,
        usage::v2::{UsageCache, UsageDirection, UsageMeasure},
    };
    let mut result = super::TokenTotals::default();
    for (cache, counter) in [
        (UsageCache::Uncached, &mut result.uncached_input),
        (UsageCache::Write, &mut result.cache_write_input),
        (UsageCache::Read, &mut result.cache_read_input),
    ] {
        let quantities = usage
            .iter()
            .filter(|q| {
                q.measure == UsageMeasure::Token
                    && q.direction == UsageDirection::Input
                    && q.cache_kind == cache
            })
            .cloned()
            .collect::<Vec<_>>();
        if quantities
            .iter()
            .any(|q| q.accounting_role != Some(BillingUsageRoleV22::Detail))
        {
            let value = crate::usage::v22::billing_quantity_total_v22(
                &quantities,
                UsageMeasure::Token,
                UsageDirection::Input,
            )?;
            counter.add(value.map(|n| n.get() as u64)).map_err(|_| {
                crate::request_evidence::v22::EvidenceV22Error {
                    field: "statistics usage",
                    reason: "quantity overflow",
                }
            })?;
        }
    }
    if usage.iter().any(|q| {
        q.measure == UsageMeasure::Token
            && q.direction == UsageDirection::Output
            && q.accounting_role != Some(BillingUsageRoleV22::Detail)
    }) {
        result
            .output
            .add(summary.known_output_tokens.map(|n| n.get() as u64))
            .map_err(|_| crate::request_evidence::v22::EvidenceV22Error {
                field: "statistics usage",
                reason: "quantity overflow",
            })?;
    }
    result.cache_ratio = CacheRatio::from_input(
        summary.known_input_tokens.map(|n| n.get() as u64),
        summary
            .known_cache_read_input_tokens
            .map(|n| n.get() as u64),
    );
    Ok(result)
}
pub use projection::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RequestUsageTotalsV22 {
    pub known_token_lower_bound: KnownQuantity,
    pub input_tokens: KnownQuantity,
    pub cache_read_input_tokens: KnownQuantity,
    pub output_tokens: KnownQuantity,
    pub input_images: KnownQuantity,
    pub output_images: KnownQuantity,
    pub cache_ratio: CacheRatio,
}
impl RequestUsageTotalsV22 {
    pub fn observe(summary: &UsageSummaryV22) -> Result<Self, StatisticsArithmeticError> {
        let mut result = Self::default();
        if summary.usage_status.is_none() {
            return Ok(result);
        }
        for (counter, value) in [
            (
                &mut result.known_token_lower_bound,
                summary.known_token_lower_bound,
            ),
            (&mut result.input_tokens, summary.known_input_tokens),
            (
                &mut result.cache_read_input_tokens,
                summary.known_cache_read_input_tokens,
            ),
            (&mut result.output_tokens, summary.known_output_tokens),
            (&mut result.input_images, summary.known_input_images),
            (&mut result.output_images, summary.known_output_images),
        ] {
            counter.add(value.map(|v| v.get() as u64))?;
        }
        result.cache_ratio = CacheRatio::from_input(
            summary.known_input_tokens.map(|v| v.get() as u64),
            summary
                .known_cache_read_input_tokens
                .map(|v| v.get() as u64),
        );
        Ok(result)
    }
    pub fn merge(&mut self, other: &Self) -> Result<(), StatisticsArithmeticError> {
        let mut next = self.clone();
        for (counter, value) in [
            (
                &mut next.known_token_lower_bound,
                other.known_token_lower_bound,
            ),
            (&mut next.input_tokens, other.input_tokens),
            (
                &mut next.cache_read_input_tokens,
                other.cache_read_input_tokens,
            ),
            (&mut next.output_tokens, other.output_tokens),
            (&mut next.input_images, other.input_images),
            (&mut next.output_images, other.output_images),
        ] {
            counter.merge(value)?;
        }
        next.cache_ratio.merge(other.cache_ratio)?;
        *self = next;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestOutputSpeedV22 {
    pub tokens: u64,
    pub interval_ms: u64,
    pub approximate: bool,
}

/// Individual failed/cancelled calls may use their valid saved output count.
pub fn request_output_speed_v22(
    mode: ActualResponseMode,
    output: Option<u64>,
    total_ms: u64,
    sent_ms: Option<u64>,
    first_token_ms: Option<u64>,
) -> Option<RequestOutputSpeedV22> {
    let (n, s) = (output?, sent_ms?);
    if n == 0
        || s >= total_ms
        || first_token_ms.is_some_and(|t| t < s || t > total_ms)
        || mode == ActualResponseMode::NotFormed
        || mode == ActualResponseMode::NonStreaming && first_token_ms.is_some()
    {
        return None;
    }
    if mode == ActualResponseMode::Streaming
        && n > 1
        && let Some(t) = first_token_ms.filter(|t| *t < total_ms)
    {
        return Some(RequestOutputSpeedV22 {
            tokens: n - 1,
            interval_ms: total_ms - t,
            approximate: false,
        });
    }
    Some(RequestOutputSpeedV22 {
        tokens: n,
        interval_ms: total_ms - s,
        approximate: true,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RequestOutputRatesV22 {
    pub generation: QualityOutputRate,
    pub end_to_end: QualityOutputRate,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PersonalTotalsV22 {
    pub requests: super::RequestTotals,
    pub tokens: super::TokenTotals,
    pub wallet: super::self_statistics::SelfStatisticsWalletTotals,
    pub usage: RequestUsageTotalsV22,
    /// A known whole-request lower bound need not be complete usage evidence.
    pub token_partial_requests: u64,
    pub output_rates: RequestOutputRatesV22,
}
#[derive(Debug, thiserror::Error)]
pub enum StatisticsV22Error {
    #[error(transparent)]
    Arithmetic(#[from] StatisticsArithmeticError),
    #[error(transparent)]
    Wallet(#[from] super::self_statistics::SelfStatisticsError),
    #[error(transparent)]
    Quality(#[from] super::quality::QualityError),
}
impl PersonalTotalsV22 {
    pub fn merge(&mut self, other: Self) -> Result<(), StatisticsV22Error> {
        let mut next = *self;
        next.requests.merge(other.requests)?;
        next.tokens.merge(other.tokens)?;
        next.wallet.merge(other.wallet)?;
        next.usage.merge(&other.usage)?;
        next.token_partial_requests = next
            .token_partial_requests
            .checked_add(other.token_partial_requests)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        next.output_rates.merge(other.output_rates)?;
        *self = next;
        Ok(())
    }
}
impl RequestOutputRatesV22 {
    pub fn observe(
        status: RequestRecordStatus,
        mode: ActualResponseMode,
        output: Option<u64>,
        total_ms: u64,
        sent_ms: Option<u64>,
        first_token_ms: Option<u64>,
    ) -> Self {
        let missing = QualityOutputRate {
            missing_samples: 1,
            ..Default::default()
        };
        let inapplicable = QualityOutputRate {
            not_applicable_samples: 1,
            ..Default::default()
        };
        if status != RequestRecordStatus::Success
            || mode == ActualResponseMode::NotFormed
            || sent_ms.is_none()
            || output == Some(0)
        {
            return Self {
                generation: inapplicable,
                end_to_end: inapplicable,
            };
        }
        let Some(speed) = request_output_speed_v22(mode, output, total_ms, sent_ms, first_token_ms)
        else {
            return Self {
                generation: missing,
                end_to_end: missing,
            };
        };
        let sample = |tokens, interval| QualityOutputRate {
            output_tokens: u128::from(tokens),
            interval_ms: u128::from(interval),
            valid_samples: 1,
            ..Default::default()
        };
        Self {
            generation: if speed.approximate {
                if mode == ActualResponseMode::Streaming
                    && output.is_some_and(|n| n > 1)
                    && first_token_ms.is_none()
                {
                    missing
                } else {
                    inapplicable
                }
            } else {
                sample(speed.tokens, speed.interval_ms)
            },
            end_to_end: sample(
                output.expect("a valid speed requires saved output"),
                total_ms - sent_ms.unwrap(),
            ),
        }
    }
    pub fn merge(&mut self, other: Self) -> Result<(), super::quality::QualityError> {
        let mut next = *self;
        next.generation.merge(other.generation)?;
        next.end_to_end.merge(other.end_to_end)?;
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn personal_partial_usage_counts_merge_without_losing_zero_lower_bounds() {
        let mut totals = super::PersonalTotalsV22 {
            token_partial_requests: 1,
            ..Default::default()
        };
        totals.merge(totals).unwrap();
        assert_eq!(totals.token_partial_requests, 2);
        assert_eq!(totals.usage.known_token_lower_bound.known_sum, 0);
        let old = totals;
        assert!(
            totals
                .merge(super::PersonalTotalsV22 {
                    token_partial_requests: u64::MAX,
                    ..Default::default()
                })
                .is_err()
        );
        assert_eq!(totals, old);
    }
    use super::*;
    use crate::request_evidence::v22::{NonnegativeV22, UsageStatusV22};
    fn n(value: i64) -> Option<NonnegativeV22> {
        Some(NonnegativeV22::try_new(value).unwrap())
    }
    #[test]
    fn partial_usage_keeps_known_zero_cache_and_merges_the_same_input_samples() {
        let summary = UsageSummaryV22 {
            usage_status: Some(UsageStatusV22::FinalPartial),
            known_input_tokens: n(100),
            known_cache_read_input_tokens: n(0),
            known_output_tokens: n(20),
            known_input_images: n(2),
            known_output_images: n(3),
            known_token_lower_bound: n(120),
            ..Default::default()
        };
        let mut total = RequestUsageTotalsV22::observe(&summary).unwrap();
        assert_eq!(
            total.cache_ratio,
            CacheRatio::from_input(Some(100), Some(0))
        );
        let second = UsageSummaryV22 {
            known_cache_read_input_tokens: n(90),
            ..summary.clone()
        };
        total
            .merge(&RequestUsageTotalsV22::observe(&second).unwrap())
            .unwrap();
        let unknown = UsageSummaryV22 {
            known_cache_read_input_tokens: None,
            known_input_tokens: n(500),
            ..summary
        };
        total
            .merge(&RequestUsageTotalsV22::observe(&unknown).unwrap())
            .unwrap();
        assert_eq!(
            (
                total.cache_ratio.read_tokens,
                total.cache_ratio.total_input_tokens,
                total.cache_ratio.valid_components
            ),
            (90, 200, 2)
        );
        assert_eq!(total.input_tokens.known_sum, 700);
        assert_eq!(total.cache_read_input_tokens.unknown_samples, 1);
        assert_eq!(
            RequestUsageTotalsV22::observe(&UsageSummaryV22::default()).unwrap(),
            RequestUsageTotalsV22::default()
        );
        for (i, c) in [
            (Some(0), Some(0)),
            (Some(1), Some(2)),
            (None, Some(0)),
            (Some(10), None),
        ] {
            assert_eq!(CacheRatio::from_input(i, c), CacheRatio::default());
        }
    }

    #[test]
    fn saved_owner_totals_prefer_reported_all_modality_values_and_do_not_add_detail_again() {
        use crate::{request_evidence::v22::BillingV22, usage::v22::summarize_billing_usage_v22};
        let body=BillingV22::decode(br#"{"usage":[
            {"measure":"TOKEN","direction":"INPUT","modality":"ALL","cache_kind":"AGGREGATE","purpose":"STANDARD","accounting_role":"CHARGEABLE","quantity":"100","source":"PROVIDER_REPORTED"},
            {"measure":"TOKEN","direction":"INPUT","modality":"TEXT","cache_kind":"UNCACHED","purpose":"STANDARD","accounting_role":"CHARGEABLE","quantity":"90","source":"PROVIDER_REPORTED"},
            {"measure":"TOKEN","direction":"INPUT","modality":"TEXT","cache_kind":"READ","purpose":"STANDARD","accounting_role":"CHARGEABLE","quantity":"10","source":"PROVIDER_REPORTED"},
            {"measure":"TOKEN","direction":"OUTPUT","modality":"ALL","cache_kind":"NOT_APPLICABLE","purpose":"PROVIDER_TOTAL","quantity":"10","source":"PROVIDER_REPORTED"},
            {"measure":"TOKEN","direction":"OUTPUT","modality":"TEXT","cache_kind":"NOT_APPLICABLE","purpose":"STANDARD","accounting_role":"CHARGEABLE","quantity":"6","source":"PROVIDER_REPORTED"},
            {"measure":"TOKEN","direction":"OUTPUT","modality":"IMAGE","cache_kind":"NOT_APPLICABLE","purpose":"STANDARD","accounting_role":"CHARGEABLE","quantity":"4","source":"PROVIDER_REPORTED"},
            {"measure":"TOKEN","direction":"OUTPUT","modality":"TEXT","cache_kind":"NOT_APPLICABLE","purpose":"REASONING","accounting_role":"DETAIL","quantity":"3","source":"PROVIDER_REPORTED"}
        ]}"#).unwrap();
        let summary =
            summarize_billing_usage_v22(&body.usage, UsageStatusV22::FinalPartial).unwrap();
        assert_eq!(
            (
                summary.known_input_tokens.unwrap().get(),
                summary.known_output_tokens.unwrap().get(),
                summary.known_token_lower_bound.unwrap().get()
            ),
            (100, 10, 110)
        );
        let tokens = billing_token_totals_v22(&body.usage, &summary).unwrap();
        assert_eq!(
            (
                tokens.uncached_input.known_sum,
                tokens.cache_read_input.known_sum,
                tokens.output.known_sum
            ),
            (90, 10, 10)
        );
        assert_eq!(tokens.cache_write_input.known_samples, 0);
        assert_eq!(
            (
                tokens.cache_ratio.read_tokens,
                tokens.cache_ratio.total_input_tokens
            ),
            (10, 100)
        );
        assert_eq!(summary.primary_output_tokens.unwrap().get(), 10);
    }
    #[test]
    fn output_rates_sum_quantities_and_intervals_separately_and_exclude_failed_requests() {
        let mut total = RequestOutputRatesV22::observe(
            RequestRecordStatus::Success,
            ActualResponseMode::Streaming,
            Some(10),
            1000,
            Some(100),
            Some(500),
        );
        total
            .merge(RequestOutputRatesV22::observe(
                RequestRecordStatus::Success,
                ActualResponseMode::NonStreaming,
                Some(20),
                1100,
                Some(100),
                None,
            ))
            .unwrap();
        assert_eq!(
            (total.generation.output_tokens, total.generation.interval_ms),
            (9, 500)
        );
        assert_eq!(
            (total.end_to_end.output_tokens, total.end_to_end.interval_ms),
            (30, 1900)
        );
        for status in [RequestRecordStatus::Error, RequestRecordStatus::Cancelled] {
            assert!(
                request_output_speed_v22(
                    ActualResponseMode::Streaming,
                    Some(10),
                    1000,
                    Some(100),
                    Some(500)
                )
                .is_some()
            );
            let rate = RequestOutputRatesV22::observe(
                status,
                ActualResponseMode::Streaming,
                Some(10),
                1000,
                Some(100),
                Some(500),
            );
            assert_eq!(
                rate.generation.valid_samples + rate.end_to_end.valid_samples,
                0
            );
        }
    }
    #[test]
    fn one_token_missing_first_token_and_zero_generation_interval_use_approximate_end_to_end() {
        for (n, t) in [(1, Some(200)), (1, Some(50)), (10, None), (10, Some(200))] {
            let speed =
                request_output_speed_v22(ActualResponseMode::Streaming, Some(n), 200, Some(0), t)
                    .unwrap();
            assert_eq!(
                (speed.tokens, speed.interval_ms, speed.approximate),
                (n, 200, true)
            );
        }
        assert!(
            request_output_speed_v22(ActualResponseMode::NonStreaming, Some(1), 1, Some(0), None)
                .is_some()
        );
        for (n, e, s, t) in [
            (None, 10, Some(0), None),
            (Some(0), 10, Some(0), None),
            (Some(1), 10, None, None),
            (Some(1), 10, Some(10), None),
            (Some(2), 10, Some(5), Some(4)),
            (Some(2), 10, Some(5), Some(11)),
        ] {
            assert!(request_output_speed_v22(ActualResponseMode::Streaming, n, e, s, t).is_none());
        }
        assert!(
            request_output_speed_v22(
                ActualResponseMode::NonStreaming,
                Some(2),
                10,
                Some(0),
                Some(1)
            )
            .is_none()
        );
    }
    #[test]
    fn summary_and_rate_merge_overflow_leave_the_original_unchanged() {
        let mut total = RequestUsageTotalsV22::default();
        total.input_tokens.known_sum = u128::MAX;
        let mut other = RequestUsageTotalsV22::default();
        other.input_tokens.add(Some(1)).unwrap();
        let before = total.clone();
        assert!(total.merge(&other).is_err());
        assert_eq!(total, before);
        let mut rate = RequestOutputRatesV22::default();
        rate.generation.output_tokens = u128::MAX;
        let before = rate;
        let one = RequestOutputRatesV22::observe(
            RequestRecordStatus::Success,
            ActualResponseMode::Streaming,
            Some(2),
            10,
            Some(0),
            Some(1),
        );
        assert!(rate.merge(one).is_err());
        assert_eq!(rate, before);
    }

    #[test]
    fn saved_usd_shares_sum_exactly_without_inventing_source_currency_or_reason_flags() {
        use super::super::operations::*;
        use crate::request_evidence::v22::PricingStatusV22::*;
        for (picos, status) in [
            (Some(0), Unrated),
            (None, Rated),
            (Some(1), NotBillable),
            (Some(-1), PartiallyRated),
        ] {
            assert!(
                OperationsMoneyObservation {
                    amount: OperationsMoneyAmount::RecordedUsd { picos, status },
                    gaps: Default::default()
                }
                .validate()
                .is_err()
            );
        }
        let values = [
            OperationsMoneyObservation {
                amount: OperationsMoneyAmount::RecordedUsd {
                    picos: Some(7),
                    status: crate::request_evidence::v22::PricingStatusV22::Rated,
                },
                gaps: Default::default(),
            },
            OperationsMoneyObservation {
                amount: OperationsMoneyAmount::RecordedUsd {
                    picos: Some(2),
                    status: crate::request_evidence::v22::PricingStatusV22::PartiallyRated,
                },
                gaps: Default::default(),
            },
        ];
        let total = OperationsMoneyTotals::from_observations(&values).unwrap();
        assert_eq!(total.known_usd_picos, 9);
        assert!(total.source_picos.is_empty());
        assert_eq!((total.affected_requests, total.affected_components), (1, 1));
        assert_eq!(total.request_gaps, OperationsGapCounts::default());
        assert_eq!(total.complete_usd_picos(), None);
        let unknown = OperationsMoneyObservation {
            amount: OperationsMoneyAmount::RecordedUsd {
                picos: None,
                status: crate::request_evidence::v22::PricingStatusV22::Unrated,
            },
            gaps: Default::default(),
        };
        let total = OperationsMoneyTotals::from_observations([&unknown]).unwrap();
        assert_eq!(
            (total.unknown_amount_components, total.affected_requests),
            (1, 1)
        );
        let values = values.map(|mut v| {
            v.gaps.unpriced = true;
            v.gaps.unknown_usage = true;
            v
        });
        let total = OperationsMoneyTotals::from_observations(&values).unwrap();
        assert_eq!(
            (
                total.request_gaps.unpriced,
                total.request_gaps.unknown_usage,
                total.affected_requests
            ),
            (1, 1, 1)
        );
        let mut wide = total.clone();
        wide.known_usd_picos = i128::from(i64::MAX);
        wide.merge(&wide.clone()).unwrap();
        assert_eq!(wide.known_usd_picos, 2 * i128::from(i64::MAX));
    }

    #[test]
    fn posted_zero_is_known_even_when_settlement_is_incomplete_and_never_pending() {
        use super::super::self_statistics::*;
        use crate::{credit::AccountCurrency, request_evidence::v22::WalletSettlementStatusV22::*};
        for status in [NotRequired, Settled, PartiallySettled, Unsettled] {
            let value = SelfStatisticsWalletObservation::from_posted_request(
                status,
                AccountCurrency::Cny,
                0,
                None,
            )
            .unwrap();
            let total = SelfStatisticsWalletTotals::observe(value);
            assert_eq!(
                (
                    total.known_debit_picos,
                    total.known_requests,
                    total.unknown_requests,
                    total.pending_requests
                ),
                (0, 1, 0, 0)
            );
            assert_eq!(
                total.partial_requests,
                u64::from(matches!(status, PartiallySettled | Unsettled))
            );
        }
        assert!(
            SelfStatisticsWalletObservation::from_posted_request(
                PartiallySettled,
                AccountCurrency::Usd,
                10,
                Some(-10)
            )
            .is_ok()
        );
        for (status, amount, ledger) in [
            (Settled, 10, None),
            (Settled, 0, Some(0)),
            (Settled, 10, Some(-11)),
            (NotRequired, 10, Some(-10)),
            (Unsettled, 10, Some(-10)),
        ] {
            assert!(
                SelfStatisticsWalletObservation::from_posted_request(
                    status,
                    AccountCurrency::Usd,
                    amount,
                    ledger
                )
                .is_err()
            );
        }
    }
}
