use super::*;
use crate::{
    enums::{
        ActualResponseMode, ProxyErrorCode, RequestOperation, RequestRecordStatus, UpstreamOutcome,
    },
    statistics::{
        StatisticsArithmeticError,
        operations::*,
        self_statistics::{SelfStatisticsUsageQuantity, SelfStatisticsUsageRole},
    },
    usage::observation::{
        TOKEN_OUTPUT_STANDARD, UsageComponentRole, UsageFactFinality, UsageQuantitySource,
        UsageQuantityValue,
    },
};

fn histogram(values: impl IntoIterator<Item = u64>) -> QualityHistogram {
    let mut h = QualityHistogram::default();
    for value in values {
        h.add(value).unwrap();
    }
    h
}
fn component(role: UsageComponentRole, quantity: Option<u64>) -> OperationsComponent {
    let excluded = OperationsMoneyObservation {
        amount: OperationsMoneyAmount::Excluded(OperationsMoneyExclusion::Policy),
        gaps: Default::default(),
    };
    OperationsComponent::try_new(OperationsComponentInput {
        ordinal: 1,
        role,
        model: None,
        provider: None,
        channel_api: None,
        quantities: vec![SelfStatisticsUsageQuantity {
            component_ordinal: 1,
            key: TOKEN_OUTPUT_STANDARD,
            role: SelfStatisticsUsageRole::Chargeable,
            value: quantity.map_or(
                UsageQuantityValue::Unknown {
                    reason: crate::usage::observation::UsageUnknownReason::NotObserved,
                },
                |quantity| UsageQuantityValue::Known {
                    quantity,
                    source: UsageQuantitySource::ProviderReported,
                },
            ),
        }],
        valuation: excluded.clone(),
        cost: excluded,
    })
    .unwrap()
}
fn input(primary: &OperationsComponent) -> QualityRequestInput<'_> {
    QualityRequestInput {
        status: RequestRecordStatus::Success,
        operation: RequestOperation::Conversation,
        response_mode: Some(ActualResponseMode::Streaming),
        dispatched: Some(true),
        timing: QualityTiming {
            total_duration_ms: Some(1100),
            upstream_request_sent_after_ms: Some(100),
            first_response_body_after_ms: Some(150),
            first_token_after_ms: Some(300),
        },
        primary: Some(primary),
        primary_finality: Some(UsageFactFinality::Final),
    }
}
fn failure(code: Option<ProxyErrorCode>, http: Option<u16>) -> QualityFailureEvidence {
    QualityFailureEvidence {
        status: RequestRecordStatus::Error,
        code,
        dispatched: Some(true),
        upstream_outcome: Some(UpstreamOutcome::Failed),
        upstream_http_status: http,
        user_known: true,
        primary_model_known: true,
    }
}

#[test]
fn fixed_integer_bucket_boundaries_include_zero_max_and_overflow() {
    let bounds = quality_histogram_bounds();
    assert_eq!(&bounds[..3], &[0, 1, 2]);
    assert_eq!(bounds.last(), Some(&86_400_000));
    for (index, &upper) in bounds.iter().enumerate() {
        assert_eq!(quality_histogram_bucket(upper), index as u16);
        let (lower, maximum) = quality_histogram_interval(index as u16).unwrap();
        assert_eq!(quality_histogram_bucket(lower), index as u16);
        assert_eq!(maximum, Some(upper));
        if index >= 2 {
            let previous = bounds[index - 1];
            assert_eq!(
                upper,
                (previous + 1)
                    .max((previous * 105).div_ceil(100))
                    .min(86_400_000)
            );
        }
        if index > 0 && upper < 20 {
            assert_eq!(upper - lower, 0);
        }
    }
    let overflow = quality_histogram_bucket(86_400_001);
    assert_eq!(
        quality_histogram_interval(overflow),
        Some((86_400_001, None))
    );
    assert_eq!(quality_histogram_bucket(u64::MAX), overflow);
    assert!(quality_histogram_interval(overflow + 1).is_none());
}

#[test]
fn quantile_intervals_contain_exact_sorted_oracle_at_every_boundary() {
    let mut values = vec![0, u64::MAX, 86_400_000, 86_400_001];
    for &bound in quality_histogram_bounds().iter().skip(1) {
        values.extend([bound - 1, bound, bound + 1]);
    }
    for index in 0..5000 {
        values.push((index * 7919) % 100_000_000);
    }
    let h = histogram(values.iter().copied());
    values.sort_unstable();
    assert_eq!(
        h.snapshot().sum_ms,
        values.iter().map(|v| u128::from(*v)).sum()
    );
    assert_eq!(h.snapshot().min_ms, values.first().copied());
    assert_eq!(h.snapshot().max_ms, values.last().copied());
    for percentile in [QualityPercentile::P95, QualityPercentile::P99] {
        let q = h.quantile(percentile).unwrap();
        let exact = values[q.rank as usize - 1];
        assert!(q.lower_ms <= exact);
        assert!(q.upper_ms.is_none_or(|upper| exact <= upper));
        assert!(!q.unstable);
    }
}

#[test]
fn percentile_low_sample_thresholds_and_overflow_remain_explicit() {
    assert!(
        QualityHistogram::default()
            .quantile(QualityPercentile::P95)
            .is_none()
    );
    for (count, p95_unstable, p99_unstable) in [
        (1, true, true),
        (19, true, true),
        (20, false, true),
        (99, false, true),
        (100, false, false),
    ] {
        let h = histogram(std::iter::repeat_n(0, count));
        for (p, unstable) in [
            (QualityPercentile::P95, p95_unstable),
            (QualityPercentile::P99, p99_unstable),
        ] {
            let q = h.quantile(p).unwrap();
            assert_eq!((q.lower_ms, q.upper_ms, q.unstable), (0, Some(0), unstable));
        }
    }
    let h = histogram([86_400_001, u64::MAX]);
    let q = h.quantile(QualityPercentile::P95).unwrap();
    assert_eq!(
        (q.lower_ms, q.upper_ms, q.overflow),
        (86_400_001, None, true)
    );
    assert_eq!(
        h.mean_ms().unwrap(),
        QualityRatio {
            numerator: 86_400_001 + u128::from(u64::MAX),
            denominator: 2
        }
    );
}

#[test]
fn merged_quantiles_use_counts_instead_of_average_of_percentiles() {
    let mut a = histogram(std::iter::repeat_n(1, 99));
    let b = histogram([1000]);
    let old_a = a.quantile(QualityPercentile::P95).unwrap();
    let old_b = b.quantile(QualityPercentile::P95).unwrap();
    a.merge(&b).unwrap();
    let q = a.quantile(QualityPercentile::P95).unwrap();
    assert_eq!(q.upper_ms, Some(1));
    assert_ne!(q.lower_ms, (old_a.lower_ms + old_b.lower_ms) / 2);
    assert_eq!(a, histogram(std::iter::repeat_n(1, 99).chain([1000])));
}

#[test]
fn histograms_reject_unknown_fields_bad_counts_ranges_and_moments() {
    let source = histogram([0, 1, 1000, 86_400_001]);
    assert_eq!(
        QualityHistogram::try_from_snapshot(source.snapshot().clone()).unwrap(),
        source
    );
    let mut old = serde_json::to_value(source.snapshot()).unwrap();
    assert!(old.get("version").is_none());
    old["version"] = serde_json::json!(1);
    assert!(serde_json::from_value::<QualityHistogramSnapshot>(old).is_err());
    for mode in 1..8 {
        let mut value = source.snapshot().clone();
        match mode {
            1 => value.count += 1,
            2 => value.sum_ms = 0,
            3 => value.min_ms = None,
            4 => value.max_ms = Some(0),
            5 => {
                value.buckets.insert(u16::MAX, 1);
            }
            6 => {
                value.buckets.insert(0, 0);
            }
            _ => value.sum_ms = u128::MAX,
        }
        assert_eq!(
            QualityHistogram::try_from_snapshot(value),
            Err(QualityError::InvalidHistogram)
        );
    }
    let mut empty = QualityHistogram::default().snapshot().clone();
    empty.sum_ms = 1;
    assert!(QualityHistogram::try_from_snapshot(empty).is_err());
}

#[test]
fn histogram_and_quality_merges_fail_atomically_on_overflow() {
    let mut full = QualityHistogram::try_from_snapshot(QualityHistogramSnapshot {
        buckets: [(0, u64::MAX)].into(),
        count: u64::MAX,
        sum_ms: 0,
        min_ms: Some(0),
        max_ms: Some(0),
    })
    .unwrap();
    let original = full.clone();
    assert!(matches!(
        full.add(0),
        Err(QualityError::Arithmetic(
            StatisticsArithmeticError::Overflow
        ))
    ));
    assert_eq!(full, original);
    assert!(full.merge(&histogram([1])).is_err());
    assert_eq!(full, original);
    let mut a = OperationsQualityTotals::default();
    a.output_rate.valid_samples = u64::MAX;
    let old = a.clone();
    let b = OperationsQualityTotals {
        total_duration: QualityMetric {
            histogram: histogram([20]),
            ..Default::default()
        },
        output_rate: QualityOutputRate {
            valid_samples: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(a.merge(&b).is_err());
    assert_eq!(a, old);
}

#[test]
fn latency_milestones_keep_entry_first_body_dispatch_ttft_and_terminal_distinct() {
    let p = component(UsageComponentRole::Primary, Some(80));
    let value = OperationsQualityTotals::observe(&input(&p), QualitySelection::default()).unwrap();
    assert_eq!(
        value.total_duration.histogram.mean_ms().unwrap().numerator,
        1100
    );
    assert_eq!(
        value.first_response.histogram.mean_ms().unwrap().numerator,
        150
    );
    assert_eq!(value.ttft.histogram.mean_ms().unwrap().numerator, 200);
    assert_eq!(
        value.output_rate.tokens_per_second().unwrap().unwrap(),
        QualityRatio {
            numerator: 80_000,
            denominator: 800
        }
    );
}

#[test]
fn missing_and_inapplicable_quality_samples_never_fall_back_to_headers_or_zero() {
    let p = component(UsageComponentRole::Primary, Some(80));
    let mut i = input(&p);
    i.timing = QualityTiming::default();
    i.dispatched = None;
    i.response_mode = None;
    let q = OperationsQualityTotals::observe(&i, QualitySelection::default()).unwrap();
    assert_eq!(
        (
            q.total_duration.missing_samples,
            q.first_response.missing_samples,
            q.ttft.missing_samples,
            q.output_rate.missing_samples
        ),
        (1, 1, 1, 1)
    );
    i.response_mode = Some(ActualResponseMode::NotFormed);
    i.dispatched = Some(false);
    let q = OperationsQualityTotals::observe(&i, QualitySelection::default()).unwrap();
    assert_eq!(
        (
            q.first_response.not_applicable_samples,
            q.ttft.not_applicable_samples,
            q.output_rate.not_applicable_samples
        ),
        (1, 1, 1)
    );
    let mut i = input(&p);
    i.timing.upstream_request_sent_after_ms = None;
    assert_eq!(
        OperationsQualityTotals::observe(&i, QualitySelection::default())
            .unwrap()
            .ttft
            .missing_samples,
        1
    );
    let mut i = input(&p);
    i.timing.first_token_after_ms = None;
    assert_eq!(
        OperationsQualityTotals::observe(&i, QualitySelection::default())
            .unwrap()
            .ttft
            .missing_samples,
        1
    );
}

#[test]
fn default_latency_samples_are_successful_but_terminal_counts_remain_separate() {
    let p = component(UsageComponentRole::Primary, Some(80));
    let mut total = OperationsQualityTotals::default();
    for status in RequestRecordStatus::ALL {
        let mut i = input(&p);
        i.status = status;
        total
            .merge(&OperationsQualityTotals::observe(&i, QualitySelection::default()).unwrap())
            .unwrap();
        let explicit = OperationsQualityTotals::observe(
            &i,
            QualitySelection {
                status: Some(status),
            },
        )
        .unwrap();
        assert_eq!(explicit.total_duration.histogram.snapshot().count, 1);
        if status != RequestRecordStatus::Success {
            assert_eq!(explicit.output_rate.not_applicable_samples, 1);
        }
    }
    assert_eq!(
        (
            total.requests.success,
            total.requests.error,
            total.requests.cancelled
        ),
        (1, 1, 1)
    );
    assert_eq!(total.total_duration.histogram.snapshot().count, 1);
}

#[test]
fn output_rate_excludes_tools_nonfinal_unknown_failure_nonstream_and_zero_intervals() {
    let primary = component(UsageComponentRole::Primary, Some(80));
    let tool = component(UsageComponentRole::HostedImageTool, Some(9000));
    let unknown = component(UsageComponentRole::Primary, None);
    for (component, finality, missing) in [
        (&tool, Some(UsageFactFinality::Final), true),
        (&unknown, Some(UsageFactFinality::Final), true),
        (&primary, Some(UsageFactFinality::NonFinal), true),
        (&primary, None, true),
    ] {
        let mut i = input(component);
        i.primary_finality = finality;
        let rate = OperationsQualityTotals::observe(&i, QualitySelection::default())
            .unwrap()
            .output_rate;
        assert_eq!(rate.valid_samples, 0);
        assert_eq!(rate.missing_samples, u64::from(missing));
    }
    for mode in [
        ActualResponseMode::NonStreaming,
        ActualResponseMode::NotFormed,
    ] {
        let mut i = input(&primary);
        i.response_mode = Some(mode);
        if mode == ActualResponseMode::NotFormed {
            i.timing.first_response_body_after_ms = None;
        }
        assert_eq!(
            OperationsQualityTotals::observe(&i, QualitySelection::default())
                .unwrap()
                .output_rate
                .not_applicable_samples,
            1
        );
    }
    let mut i = input(&primary);
    i.timing.total_duration_ms = i.timing.first_token_after_ms;
    assert_eq!(
        OperationsQualityTotals::observe(&i, QualitySelection::default())
            .unwrap()
            .output_rate
            .not_applicable_samples,
        1
    );
    let mut i = input(&primary);
    i.operation = RequestOperation::ImageGeneration;
    let q = OperationsQualityTotals::observe(&i, QualitySelection::default()).unwrap();
    assert_eq!(q.output_rate.not_applicable_samples, 1);
    assert_eq!(q.ttft.not_applicable_samples, 1);
}

#[test]
fn gateway_output_rate_is_ratio_of_total_tokens_to_total_eligible_intervals() {
    let a = component(UsageComponentRole::Primary, Some(80));
    let b = component(UsageComponentRole::Primary, Some(100));
    let mut total =
        OperationsQualityTotals::observe(&input(&a), QualitySelection::default()).unwrap();
    let mut i = input(&b);
    i.timing.total_duration_ms = Some(2300);
    total
        .merge(&OperationsQualityTotals::observe(&i, QualitySelection::default()).unwrap())
        .unwrap();
    let rate = total.output_rate.tokens_per_second().unwrap().unwrap();
    assert_eq!(
        rate,
        QualityRatio {
            numerator: 180_000,
            denominator: 2800
        }
    );
    assert_ne!(rate.numerator / rate.denominator, 75);
}

#[test]
fn backward_or_inconsistent_timing_is_rejected_instead_of_unsigned_wrapping() {
    let p = component(UsageComponentRole::Primary, Some(80));
    for mode in 0..4 {
        let mut i = input(&p);
        match mode {
            0 => i.timing.first_token_after_ms = Some(90),
            1 => i.timing.total_duration_ms = Some(100),
            2 => i.dispatched = Some(false),
            _ => i.response_mode = Some(ActualResponseMode::NotFormed),
        };
        assert!(matches!(
            OperationsQualityTotals::observe(&i, QualitySelection::default()),
            Err(QualityError::InvalidTiming)
        ));
    }
}

#[test]
fn every_typed_proxy_error_is_classified_exhaustively_without_arbitrary_text() {
    for code in ProxyErrorCode::ALL {
        assert_eq!(retained_proxy_error_code(code.as_str()), Some(code));
        let http = match code {
            ProxyErrorCode::UpstreamAuthenticationError => Some(401),
            ProxyErrorCode::UpstreamRateLimitError => Some(429),
            ProxyErrorCode::UpstreamServiceError => Some(503),
            ProxyErrorCode::UpstreamUnexpectedStatusError => Some(302),
            _ => None,
        };
        let mut evidence = failure(Some(code), http);
        if code.is_cancellation() {
            evidence.status = RequestRecordStatus::Cancelled;
        }
        assert_ne!(
            classify_quality_failure(evidence).unwrap().category,
            QualityFailureCategory::Unknown,
            "{code:?}"
        );
    }
    for text in [
        "upstream_SECRET_url_429",
        "upstream_future_error",
        "rate_limit_error SECRET",
        "",
    ] {
        assert!(retained_proxy_error_code(text).is_none());
    }
}

#[test]
fn downstream_user_limits_are_independent_of_proven_upstream_429() {
    let mut user = failure(Some(ProxyErrorCode::RateLimitError), None);
    user.dispatched = Some(false);
    user.upstream_outcome = Some(UpstreamOutcome::NotDispatched);
    let user = classify_quality_failure(user).unwrap();
    assert_eq!(user.category, QualityFailureCategory::UserRateLimit);
    assert!(!user.upstream_429_proven);
    assert_eq!(user.scope, QualityFailureScope::User);
    let upstream = classify_quality_failure(failure(
        Some(ProxyErrorCode::UpstreamRateLimitError),
        Some(429),
    ))
    .unwrap();
    assert_eq!(upstream.category, QualityFailureCategory::UpstreamRateLimit);
    assert!(upstream.upstream_429_proven);
    assert!(!upstream.upstream_availability_failure);
    assert!(
        !classify_quality_failure(failure(Some(ProxyErrorCode::UpstreamRateLimitError), None))
            .unwrap()
            .upstream_429_proven
    );
    assert_eq!(
        classify_quality_failure(failure(
            Some(ProxyErrorCode::UpstreamRateLimitError),
            Some(503)
        ))
        .unwrap()
        .category,
        QualityFailureCategory::Unknown
    );
}

#[test]
fn missing_dispatch_identity_and_successful_upstream_never_invent_provider_failure() {
    for dispatched in [None, Some(false)] {
        let mut f = failure(Some(ProxyErrorCode::UpstreamTimeoutError), Some(504));
        f.dispatched = dispatched;
        f.user_known = false;
        f.primary_model_known = false;
        let c = classify_quality_failure(f).unwrap();
        assert_eq!(c.category, QualityFailureCategory::Unknown);
        assert_eq!(c.scope, QualityFailureScope::Global);
        assert!(!c.upstream_availability_failure);
    }
    let mut f = failure(Some(ProxyErrorCode::DownstreamSendError), Some(200));
    f.upstream_outcome = Some(UpstreamOutcome::Succeeded);
    let c = classify_quality_failure(f).unwrap();
    assert_eq!(c.category, QualityFailureCategory::DownstreamSend);
    assert!(!c.upstream_availability_failure);
    f.status = RequestRecordStatus::Cancelled;
    let c = classify_quality_failure(f).unwrap();
    assert_eq!(c.category, QualityFailureCategory::Cancelled);
    assert!(!c.upstream_availability_failure);
    f.status = RequestRecordStatus::Success;
    assert!(classify_quality_failure(f).is_none());
    assert_eq!(
        classify_quality_persistence_failure().scope,
        QualityFailureScope::Global
    );
}

#[test]
fn actual_upstream_outcome_and_status_support_safe_unknown_code_attribution() {
    for (http, expected, availability) in [
        (401, QualityFailureCategory::UpstreamAuthentication, false),
        (403, QualityFailureCategory::UpstreamAuthentication, false),
        (429, QualityFailureCategory::UpstreamRateLimit, false),
        (408, QualityFailureCategory::UpstreamTimeout, true),
        (504, QualityFailureCategory::UpstreamTimeout, true),
        (503, QualityFailureCategory::UpstreamService, true),
        (400, QualityFailureCategory::UpstreamRequest, false),
    ] {
        let c = classify_quality_failure(failure(None, Some(http))).unwrap();
        assert_eq!(c.category, expected);
        assert_eq!(c.upstream_availability_failure, availability);
    }
    assert_eq!(
        classify_quality_failure(failure(None, None))
            .unwrap()
            .category,
        QualityFailureCategory::Unknown
    );
    let c = classify_quality_failure(failure(
        Some(ProxyErrorCode::ProtocolTransformError),
        Some(503),
    ))
    .unwrap();
    assert_eq!(c.category, QualityFailureCategory::Transform);
    assert!(!c.upstream_availability_failure);
    let c =
        classify_quality_failure(failure(Some(ProxyErrorCode::ServerError), Some(429))).unwrap();
    assert_eq!(c.category, QualityFailureCategory::Gateway);
    assert!(!c.upstream_429_proven);
}

#[test]
fn small_and_large_quantiles_match_sort_oracle_after_arbitrary_partition_merges() {
    let mut seed = 17u64;
    for size in [1, 2, 19, 20, 99, 100, 1001, 10_000] {
        let mut values = Vec::new();
        let mut partitions = [
            QualityHistogram::default(),
            QualityHistogram::default(),
            QualityHistogram::default(),
        ];
        for index in 0..size {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let value = seed % 100_000_000;
            values.push(value);
            partitions[index % 3].add(value).unwrap();
        }
        let mut merged = QualityHistogram::default();
        for partition in partitions {
            merged.merge(&partition).unwrap();
        }
        assert_eq!(merged, histogram(values.iter().copied()));
        values.sort_unstable();
        for percentile in [QualityPercentile::P95, QualityPercentile::P99] {
            let q = merged.quantile(percentile).unwrap();
            let exact = values[q.rank as usize - 1];
            assert!(q.lower_ms <= exact && q.upper_ms.is_none_or(|upper| exact <= upper));
        }
    }
}

#[test]
fn histogram_exact_extrema_must_occur_even_inside_the_same_bucket() {
    // Locate an interval that admits three different exact values.
    let (_, &upper) = quality_histogram_bounds()
        .iter()
        .enumerate()
        .find(|(i, upper)| **upper >= 100 && **upper - quality_histogram_bounds()[i - 1] >= 3)
        .unwrap();
    let source = histogram([upper - 2, upper]);
    let mut corrupted = source.snapshot().clone();
    corrupted.sum_ms = u128::from(upper) * 2;
    assert!(QualityHistogram::try_from_snapshot(corrupted).is_err());
    let mut corrupted = source.snapshot().clone();
    corrupted.sum_ms = u128::from(upper - 2) * 2;
    assert!(QualityHistogram::try_from_snapshot(corrupted).is_err());
    assert_eq!(
        QualityHistogram::try_from_snapshot(source.snapshot().clone()).unwrap(),
        source
    );
}

#[test]
fn current_validated_timing_adapts_without_losing_relative_milestones() {
    use crate::request_evidence::{RequestTiming, RequestTimingInput};
    let timing = RequestTiming::try_new(RequestTimingInput {
        received_at: 1000,
        total_duration_ms: 1100,
        upstream_request_sent_at: Some(1100),
        upstream_request_sent_after_ms: Some(100),
        upstream_response_headers_after_ms: Some(110),
        upstream_first_body_chunk_after_ms: Some(130),
        first_response_body_after_ms: Some(150),
        first_token_after_ms: Some(300),
        max_upstream_response_idle_ms: Some(20),
    })
    .unwrap();
    let quality = QualityTiming::from_request(&timing).unwrap();
    assert_eq!(quality.first_response_body_after_ms, Some(150));
    assert_eq!(
        quality.first_token_after_ms.unwrap() - quality.upstream_request_sent_after_ms.unwrap(),
        200
    );
    let mut invalid = timing;
    invalid.total_duration_ms = -1;
    assert_eq!(
        QualityTiming::from_request(&invalid),
        Err(QualityError::InvalidTiming)
    );
}

#[test]
fn typed_error_families_preserve_diagnostic_granularity() {
    use ProxyErrorCode as Code;
    use QualityFailureCategory as Category;
    for (code, expected) in [
        (Code::AuthenticationError, Category::Identity),
        (Code::ApiKeyDisabledError, Category::Identity),
        (Code::ApiKeyExpiredError, Category::Identity),
        (Code::PermissionError, Category::Authorization),
        (Code::RateLimitError, Category::UserRateLimit),
        (Code::ConcurrencyLimitError, Category::UserConcurrency),
        (Code::QuotaExhaustedError, Category::UserQuota),
        (Code::CreditBalanceExhausted, Category::Balance),
        (Code::InvalidRequestError, Category::Request),
        (Code::RequestBodyTooLargeError, Category::Request),
        (Code::UnsupportedCapabilityError, Category::Request),
        (Code::RequestPatchConflictError, Category::Request),
        (
            Code::ConfigurationRestartRequiredError,
            Category::Configuration,
        ),
        (Code::ProviderConfigurationError, Category::Configuration),
        (Code::ProtocolTransformError, Category::Transform),
        (Code::BillingServiceUnavailable, Category::Gateway),
        (Code::ServerError, Category::Gateway),
        (Code::DownstreamSendError, Category::DownstreamSend),
        (Code::ImageCapacityUnavailable, Category::Capacity),
        (Code::UpstreamConnectError, Category::Network),
        (Code::UpstreamRequestError, Category::Network),
        (
            Code::UpstreamResponseError,
            Category::UpstreamIncompleteResponse,
        ),
        (Code::UpstreamTimeoutError, Category::UpstreamTimeout),
        (Code::UpstreamInvalidRequestError, Category::UpstreamRequest),
        (
            Code::UpstreamPayloadTooLargeError,
            Category::UpstreamRequest,
        ),
        (
            Code::UpstreamAuthenticationError,
            Category::UpstreamAuthentication,
        ),
        (Code::UpstreamRateLimitError, Category::UpstreamRateLimit),
        (Code::UpstreamServiceError, Category::UpstreamService),
        (Code::SensitiveContentBlocked, Category::SensitiveContent),
        (
            Code::SensitiveContentRuleConflict,
            Category::SensitiveContent,
        ),
        (
            Code::SensitiveContentReplacementCollision,
            Category::SensitiveContent,
        ),
        (
            Code::SensitiveContentLimitExceeded,
            Category::SensitiveContent,
        ),
        (
            Code::SensitiveContentPolicyUnavailable,
            Category::SensitiveContent,
        ),
        (Code::SensitiveContentBusy, Category::SensitiveContent),
        (
            Code::SensitiveContentProcessingFailed,
            Category::SensitiveContent,
        ),
    ] {
        assert_eq!(
            classify_quality_failure(failure(Some(code), None))
                .unwrap()
                .category,
            expected,
            "{code:?}"
        );
    }
    assert_eq!(
        classify_quality_persistence_failure().category,
        Category::Persistence
    );
}
