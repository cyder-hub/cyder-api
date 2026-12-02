use super::*;
use crate::usage::observation::UsageProducerProfile;
use crate::{
    credit::PICOS_PER_UNIT,
    usage::observation::{
        IMAGE_OUTPUT_FINAL, TOKEN_INPUT_STANDARD, TOKEN_INPUT_TOTAL, TOKEN_OUTPUT_STANDARD,
        UsageQuantitySource, UsageUnknownReason,
    },
};

fn ms(value: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(value)
        .unwrap()
        .timestamp_millis()
}

fn dimensions(id: i64, primary: Option<i64>, logical: Option<i64>) -> SelfStatisticsDimensions {
    SelfStatisticsDimensions {
        request_record_id: id,
        received_at: 10_000 + id,
        user_id: 1,
        api_key_id: 2,
        primary: primary.map(|id| SelfStatisticsFrozenModel {
            id,
            name: format!("physical-{id}"),
        }),
        logical: logical.map(|id| SelfStatisticsFrozenModel {
            id,
            name: format!("logical-{id}"),
        }),
        operation: RequestOperation::Conversation,
    }
}

fn quantity(
    component: u16,
    key: UsageQuantityKey,
    value: Option<u64>,
) -> SelfStatisticsUsageQuantity {
    SelfStatisticsUsageQuantity {
        component_ordinal: component,
        key,
        role: SelfStatisticsUsageRole::Chargeable,
        value: value.map_or(
            UsageQuantityValue::Unknown {
                reason: UsageUnknownReason::NotObserved,
            },
            |quantity| UsageQuantityValue::Known {
                quantity,
                source: UsageQuantitySource::ProviderReported,
            },
        ),
    }
}

fn debit(amount: i64, status: CreditSettlementStatus) -> SelfStatisticsWalletObservation {
    SelfStatisticsWalletObservation::from_settlement(
        status,
        AccountCurrency::Cny,
        Some(amount),
        (amount > 0).then_some(-amount),
        &[Some(amount)],
    )
    .unwrap()
}

#[test]
fn six_presets_reject_seventh_and_custom_inputs_and_use_leap_month_boundaries() {
    let zone = StatisticsTimezone::parse("Asia/Shanghai").unwrap();
    let as_of = ms("2024-03-01T12:30:00+08:00");
    let cases = [
        (
            SelfStatisticsPreset::Today,
            "2024-03-01T00:00:00+08:00",
            as_of,
        ),
        (
            SelfStatisticsPreset::Yesterday,
            "2024-02-29T00:00:00+08:00",
            ms("2024-03-01T00:00:00+08:00"),
        ),
        (
            SelfStatisticsPreset::LastSevenDays,
            "2024-02-24T00:00:00+08:00",
            as_of,
        ),
        (
            SelfStatisticsPreset::LastThirtyDays,
            "2024-02-01T00:00:00+08:00",
            as_of,
        ),
        (
            SelfStatisticsPreset::ThisMonth,
            "2024-03-01T00:00:00+08:00",
            as_of,
        ),
        (
            SelfStatisticsPreset::LastMonth,
            "2024-02-01T00:00:00+08:00",
            ms("2024-03-01T00:00:00+08:00"),
        ),
    ];
    assert_eq!(cases.len(), SelfStatisticsPreset::ALL.len());
    for (preset, start, end) in cases {
        assert_eq!(
            preset.resolve(zone, as_of).unwrap(),
            StatisticsRange {
                start_ms: ms(start),
                end_ms: end
            }
        );
        let encoded = serde_json::to_string(&preset).unwrap();
        assert_eq!(
            serde_json::from_str::<SelfStatisticsPreset>(&encoded).unwrap(),
            preset
        );
    }
    for value in [
        r#""THIS_WEEK""#,
        r#""CUSTOM""#,
        r#"{"start_ms":0,"end_ms":1}"#,
    ] {
        assert!(serde_json::from_str::<SelfStatisticsPreset>(value).is_err());
    }
    for value in [
        r#"{"user_id":1}"#,
        r#"{"provider_id":1}"#,
        r#"{"cost":"ALL"}"#,
        r#"{"start_ms":0,"end_ms":1}"#,
        r#"{"model":{"kind":"PHYSICAL","id":1,"target":2}}"#,
    ] {
        assert!(
            serde_json::from_str::<SelfStatisticsFilters>(value).is_err(),
            "{value}"
        );
    }
    let january = SelfStatisticsPreset::LastMonth
        .resolve(zone, ms("2025-01-09T00:01:00+08:00"))
        .unwrap();
    assert_eq!(january.start_ms, ms("2024-12-01T00:00:00+08:00"));
    assert_eq!(january.end_ms, ms("2025-01-01T00:00:00+08:00"));
    let midnight = ms("2024-03-01T00:00:00+08:00");
    for preset in [SelfStatisticsPreset::Today, SelfStatisticsPreset::ThisMonth] {
        assert_eq!(
            preset.resolve(zone, midnight).unwrap(),
            StatisticsRange {
                start_ms: midnight,
                end_ms: midnight
            }
        );
    }
    assert!(StatisticsRange::from_preset(StatisticsPreset::Today, zone, midnight).is_err());
}

#[test]
fn personal_calendar_presets_cover_dst_short_and_long_days() {
    let zone = StatisticsTimezone::parse("America/New_York").unwrap();
    for (now, expected_hours) in [
        ("2024-03-11T12:00:00-04:00", 23),
        ("2024-11-04T12:00:00-05:00", 25),
    ] {
        let range = SelfStatisticsPreset::Yesterday
            .resolve(zone, ms(now))
            .unwrap();
        assert_eq!(range.span_ms(), expected_hours * 3_600_000);
        let rolling = SelfStatisticsPreset::LastSevenDays
            .resolve(zone, ms(now))
            .unwrap();
        assert_eq!(rolling.end_ms, ms(now));
        assert!(rolling.start_ms < range.start_ms);
    }
    assert!(SelfStatisticsPreset::Today.resolve(zone, -1).is_err());
}

#[test]
fn frozen_dual_identity_and_model_filter_are_independent_of_grouping() {
    let cases = [
        (
            Some(7),
            Some(9),
            SelfStatisticsGroup::Physical(7),
            SelfStatisticsGroup::Logical(9),
        ),
        (
            Some(7),
            None,
            SelfStatisticsGroup::Physical(7),
            SelfStatisticsGroup::PhysicalDirect,
        ),
        (
            None,
            Some(9),
            SelfStatisticsGroup::Unknown,
            SelfStatisticsGroup::Logical(9),
        ),
        (
            None,
            None,
            SelfStatisticsGroup::Unknown,
            SelfStatisticsGroup::Unknown,
        ),
    ];
    for (primary, logical, physical_group, logical_group) in cases {
        let frozen = dimensions(1, primary, logical);
        assert_eq!(
            frozen.group(SelfStatisticsGrouping::Physical),
            physical_group
        );
        assert_eq!(frozen.group(SelfStatisticsGrouping::Logical), logical_group);
        for (filter, expected) in [
            (
                SelfStatisticsModelFilter::Physical { id: 7 },
                primary == Some(7),
            ),
            (
                SelfStatisticsModelFilter::Logical { id: 9 },
                logical == Some(9),
            ),
        ] {
            let filters = SelfStatisticsFilters {
                model: Some(filter),
                ..SelfStatisticsFilters::default()
            }
            .validate()
            .unwrap();
            assert_eq!(filters.matches(&frozen), expected);
            let mut other = frozen.clone();
            other.api_key_id += 1;
            assert!(
                !SelfStatisticsFilters {
                    api_key_id: Some(frozen.api_key_id),
                    ..filters
                }
                .matches(&other)
            );
            other.operation = RequestOperation::Embedding;
            assert!(
                !SelfStatisticsFilters {
                    operation: Some(RequestOperation::Conversation),
                    ..filters
                }
                .matches(&other)
            );
        }
    }
    // A later Logical rebind produces a different request dimension only.
    let historic = dimensions(1, Some(7), Some(9));
    let current = dimensions(2, Some(8), Some(9));
    assert_eq!(
        historic.group(SelfStatisticsGrouping::Physical),
        SelfStatisticsGroup::Physical(7)
    );
    assert_eq!(
        current.group(SelfStatisticsGrouping::Physical),
        SelfStatisticsGroup::Physical(8)
    );
    for model in [
        SelfStatisticsModelFilter::Physical { id: 0 },
        SelfStatisticsModelFilter::Logical { id: -1 },
    ] {
        assert!(
            SelfStatisticsFilters {
                model: Some(model),
                ..SelfStatisticsFilters::default()
            }
            .validate()
            .is_err()
        );
    }
}

#[test]
fn immutable_persisted_user_owner_is_required_without_username_or_evidence_version_gates() {
    let mut frozen = dimensions(1, Some(7), None);
    frozen.validate().unwrap();
    for user_id in [0, -1] {
        frozen.user_id = user_id;
        assert_eq!(frozen.validate(), Err(SelfStatisticsError::UntrustedOwner));
        assert!(
            self_request_totals(
                &frozen,
                RequestRecordStatus::Success,
                1,
                None,
                TokenTotals::default(),
                SelfStatisticsWalletObservation::Unknown
            )
            .is_err()
        );
    }
    frozen.user_id = 1;
    frozen.primary.as_mut().unwrap().id = 0;
    assert_eq!(frozen.validate(), Err(SelfStatisticsError::InvalidIdentity));
}

#[test]
fn display_label_uses_evidence_time_and_request_id_even_when_ingestion_is_reversed() {
    let mut old = dimensions(10, Some(7), Some(9));
    old.primary.as_mut().unwrap().name = "old".into();
    let mut latest = old.clone();
    latest.request_record_id = 11; // Equal received_at uses the stable ID.
    latest.primary.as_mut().unwrap().name = "renamed".into();
    let older_id = old.label(SelfStatisticsGrouping::Physical).unwrap();
    let latest_label = latest.label(SelfStatisticsGrouping::Physical).unwrap();
    for sequence in [[&older_id, &latest_label], [&latest_label, &older_id]] {
        let mut label = sequence[0].clone();
        label.merge_latest(sequence[1]);
        assert_eq!(label, latest_label);
    }
    latest.received_at -= 1;
    latest.request_record_id = 99;
    let mut label = latest_label.clone();
    label.merge_latest(&latest.label(SelfStatisticsGrouping::Physical).unwrap());
    assert_eq!(label, latest_label);
    assert!(
        dimensions(1, Some(7), None)
            .label(SelfStatisticsGrouping::Logical)
            .is_none()
    );
}

#[test]
fn text_leaves_count_all_components_once_and_exclude_parent_image_and_reasoning_details() {
    let mut container = quantity(0, TOKEN_INPUT_TOTAL, Some(1_000));
    container.role = SelfStatisticsUsageRole::BillableContainer;
    let mut detail = quantity(0, TOKEN_OUTPUT_STANDARD, Some(999));
    detail.role = SelfStatisticsUsageRole::Detail;
    let mut reconciliation = quantity(0, TOKEN_INPUT_TOTAL, Some(2_000));
    reconciliation.role = SelfStatisticsUsageRole::ReconciliationTotal;
    let mut read = TOKEN_INPUT_STANDARD;
    read.cache = UsageCache::Read;
    let mut write = read;
    write.cache = UsageCache::Write;
    let mut tool = quantity(1, TOKEN_OUTPUT_STANDARD, Some(7));
    tool.role = SelfStatisticsUsageRole::BillableLeaf;
    let mut invocation = quantity(0, TOKEN_INPUT_STANDARD, Some(400));
    invocation.key.scope = UsageObservationScope::Invocation;
    let mut reasoning = quantity(0, TOKEN_OUTPUT_STANDARD, Some(500));
    reasoning.key.purpose = UsagePurpose::Reasoning;
    let totals = self_token_totals([
        quantity(0, TOKEN_INPUT_STANDARD, Some(10)),
        quantity(0, write, Some(2)),
        quantity(0, read, Some(3)),
        quantity(0, TOKEN_OUTPUT_STANDARD, Some(5)),
        tool,
        container,
        reconciliation,
        detail,
        invocation,
        reasoning,
        quantity(1, IMAGE_OUTPUT_FINAL, Some(1)),
    ])
    .unwrap();
    assert_eq!(totals.total_known_lower_bound().unwrap(), 27);
    assert_eq!(totals.output.known_samples, 2);
    assert_eq!(totals.cache_ratio.ratio_parts(), Some((3, 15)));
    assert_eq!(totals.cache_ratio.valid_components, 1);
    assert_eq!(
        self_usage_fact_totals(&RequestUsageFact::not_applicable()).unwrap(),
        TokenTotals::default()
    );
}

#[test]
fn absent_not_applicable_and_unknown_token_leaves_have_distinct_coverage() {
    let mut not_applicable = quantity(1, TOKEN_INPUT_STANDARD, Some(0));
    not_applicable.value = UsageQuantityValue::NotApplicable;
    let totals = self_token_totals([
        quantity(0, TOKEN_INPUT_STANDARD, Some(0)),
        quantity(0, TOKEN_OUTPUT_STANDARD, None),
        not_applicable,
    ])
    .unwrap();
    assert_eq!(totals.uncached_input.known_sum, 0);
    assert_eq!(totals.uncached_input.known_samples, 1);
    assert_eq!(totals.uncached_input.unknown_samples, 0);
    assert_eq!(totals.output.unknown_samples, 1);
    assert_eq!(totals.cache_write_input.known_samples, 0);
    assert_eq!(totals.cache_write_input.unknown_samples, 0);
    assert_eq!(totals.cache_ratio.valid_components, 0);
    let duplicate = quantity(0, TOKEN_INPUT_STANDARD, Some(1));
    assert_eq!(
        self_token_totals([duplicate, duplicate]),
        Err(SelfStatisticsError::DuplicateTokenLeaf)
    );
    assert_eq!(
        self_token_totals([quantity(0, TOKEN_INPUT_STANDARD, Some(u64::MAX))]),
        Err(SelfStatisticsError::Arithmetic(
            StatisticsArithmeticError::Overflow
        ))
    );
}

#[test]
fn current_frozen_usage_fact_adapter_preserves_known_and_missing_leaf_semantics() {
    use crate::{
        model::BillingScene,
        usage::observation::{
            RequestUsageObservation, UsageComponentIdentity, UsageComponentObservation,
            UsageComponentRole, UsageFactFinality, UsageObservationSemantics,
        },
    };
    let identity = UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::Conversation,
        10,
        20,
        30,
        "public",
        "native",
    )
    .unwrap();
    let mut component =
        UsageComponentObservation::new(identity, UsageProducerProfile::ResponsesConversation)
            .unwrap();
    component
        .observe_quantity(
            TOKEN_INPUT_STANDARD,
            11,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
    let mut request = RequestUsageObservation::default();
    request.add_component(component).unwrap();
    let frozen = request.freeze(UsageFactFinality::Final).unwrap();
    let tokens = self_usage_fact_totals(&frozen).unwrap();
    assert_eq!(tokens.uncached_input.known_sum, 11);
    assert_eq!(tokens.uncached_input.known_samples, 1);
    // The producer freezes its required unobserved output explicitly as unknown.
    assert_eq!(tokens.output.unknown_samples, 1);
    assert_eq!(tokens.cache_write_input.unknown_samples, 0);
}

#[test]
fn primary_one_plus_tool_two_is_one_request_and_three_units_actual_debit() {
    let one = i64::try_from(PICOS_PER_UNIT).unwrap();
    let wallet = SelfStatisticsWalletObservation::from_settlement(
        CreditSettlementStatus::Settled,
        AccountCurrency::Cny,
        Some(3 * one),
        Some(-3 * one),
        &[Some(one), Some(2 * one)],
    )
    .unwrap();
    let frozen = dimensions(1, Some(7), Some(9));
    let totals = self_request_totals(
        &frozen,
        RequestRecordStatus::Success,
        10,
        Some(3),
        self_token_totals([
            quantity(0, TOKEN_INPUT_STANDARD, Some(10)),
            quantity(1, TOKEN_OUTPUT_STANDARD, Some(5)),
        ])
        .unwrap(),
        wallet,
    )
    .unwrap();
    assert_eq!(totals.requests.total_count().unwrap(), 1);
    assert_eq!(totals.wallet.known_debit_picos, 3 * PICOS_PER_UNIT);
    assert_eq!(totals.wallet.known_requests, 1);
    assert_eq!(totals.tokens.total_known_lower_bound().unwrap(), 15);
    assert_eq!(
        frozen.group(SelfStatisticsGrouping::Physical),
        SelfStatisticsGroup::Physical(7)
    );
}

#[test]
fn debit_requires_exact_ledger_and_allocations_and_zero_requires_settled_evidence() {
    let valid = SelfStatisticsWalletObservation::from_settlement;
    assert_eq!(
        valid(
            CreditSettlementStatus::PartiallySettled,
            AccountCurrency::Cny,
            Some(0),
            None,
            &[None]
        )
        .unwrap(),
        SelfStatisticsWalletObservation::Unknown
    );
    assert_eq!(
        valid(
            CreditSettlementStatus::PartiallySettled,
            AccountCurrency::Cny,
            Some(0),
            None,
            &[Some(1)]
        ),
        Err(SelfStatisticsError::DebitMismatch)
    );
    for (status, amount, delta, allocations) in [
        (
            CreditSettlementStatus::Settled,
            Some(3),
            Some(-2),
            vec![Some(3)],
        ),
        (
            CreditSettlementStatus::Settled,
            Some(3),
            Some(-3),
            vec![Some(2)],
        ),
        (
            CreditSettlementStatus::Settled,
            Some(3),
            Some(3),
            vec![Some(3)],
        ),
        (
            CreditSettlementStatus::Settled,
            Some(-3),
            Some(-3),
            vec![Some(3)],
        ),
        (
            CreditSettlementStatus::Settled,
            Some(3),
            Some(-3),
            vec![Some(-1), Some(4)],
        ),
        (
            CreditSettlementStatus::Settled,
            Some(3),
            Some(i64::MIN),
            vec![Some(3)],
        ),
        (CreditSettlementStatus::Unsettled, None, None, vec![Some(0)]),
    ] {
        assert_eq!(
            valid(status, AccountCurrency::Cny, amount, delta, &allocations),
            Err(SelfStatisticsError::DebitMismatch)
        );
    }
    let known_zero = SelfStatisticsWalletTotals::observe(debit(0, CreditSettlementStatus::Settled));
    assert_eq!(known_zero.known_requests, 1);
    assert_eq!(known_zero.complete_debit_picos(), Some(0));
    assert_eq!(
        valid(
            CreditSettlementStatus::Unsettled,
            AccountCurrency::Cny,
            None,
            None,
            &[]
        )
        .unwrap(),
        SelfStatisticsWalletObservation::Unknown
    );
    assert_eq!(
        valid(
            CreditSettlementStatus::Settled,
            AccountCurrency::Cny,
            Some(3),
            None,
            &[Some(3)]
        )
        .unwrap(),
        SelfStatisticsWalletObservation::Pending
    );
    let partial =
        SelfStatisticsWalletTotals::observe(debit(3, CreditSettlementStatus::PartiallySettled));
    assert_eq!(partial.known_debit_picos, 3);
    assert_eq!(partial.partial_requests, 1);
    assert_eq!(partial.complete_debit_picos(), None);
}

#[test]
fn both_groupings_sum_to_whole_filtered_set_for_every_status_and_identity_shape() {
    let mut rows = Vec::new();
    for (index, (primary, logical)) in [
        (Some(7), Some(9)),
        (Some(8), Some(9)),
        (Some(7), None),
        (None, Some(9)),
        (None, None),
    ]
    .into_iter()
    .enumerate()
    {
        for status in RequestRecordStatus::ALL {
            let frozen = dimensions(rows.len() as i64 + 1, primary, logical);
            let wallet = if index == 4 {
                SelfStatisticsWalletObservation::Unknown
            } else if index == 3 {
                SelfStatisticsWalletObservation::Pending
            } else {
                debit((index + 1) as i64, CreditSettlementStatus::Settled)
            };
            let totals = self_request_totals(
                &frozen,
                status,
                10,
                None,
                self_token_totals([
                    quantity(0, TOKEN_INPUT_STANDARD, Some(10)),
                    quantity(1, TOKEN_OUTPUT_STANDARD, None),
                ])
                .unwrap(),
                wallet,
            )
            .unwrap();
            rows.push((frozen, totals));
        }
    }
    for model in [
        None,
        Some(SelfStatisticsModelFilter::Physical { id: 7 }),
        Some(SelfStatisticsModelFilter::Logical { id: 9 }),
    ] {
        let filter = SelfStatisticsFilters {
            model,
            ..SelfStatisticsFilters::default()
        }
        .validate()
        .unwrap();
        let selected = rows
            .iter()
            .filter(|(row, _)| filter.matches(row))
            .collect::<Vec<_>>();
        let mut total = SelfStatisticsTotals::default();
        for (_, sample) in &selected {
            total.merge(*sample).unwrap();
        }
        for grouping in [
            SelfStatisticsGrouping::Physical,
            SelfStatisticsGrouping::Logical,
        ] {
            let mut groups = BTreeMap::<SelfStatisticsGroup, SelfStatisticsTotals>::new();
            for (frozen, sample) in &selected {
                groups
                    .entry(frozen.group(grouping))
                    .or_default()
                    .merge(*sample)
                    .unwrap();
            }
            let mut sum = SelfStatisticsTotals::default();
            for group in groups.values() {
                sum.merge(*group).unwrap();
            }
            assert_eq!(sum, total);
            assert_eq!(total.requests.total_count().unwrap(), selected.len() as u64);
            assert_eq!(total.requests.success_count, selected.len() as u64 / 3);
            assert_eq!(total.requests.error_count, selected.len() as u64 / 3);
            assert_eq!(total.requests.cancelled_count, selected.len() as u64 / 3);
            assert_eq!(
                total.tokens.uncached_input.known_sum,
                selected.len() as u128 * 10
            );
            assert_eq!(total.tokens.output.unknown_samples, selected.len() as u64);
            assert_eq!(
                total.requests.failure_count().unwrap(),
                total.requests.error_count + total.requests.cancelled_count
            );
        }
    }
}

#[test]
fn aggregation_overflow_and_currency_conflict_do_not_partially_mutate_totals() {
    let mut total = SelfStatisticsTotals {
        wallet: SelfStatisticsWalletTotals::observe(debit(1, CreditSettlementStatus::Settled)),
        ..SelfStatisticsTotals::default()
    };
    let original = total;
    let usd = SelfStatisticsWalletObservation::from_settlement(
        CreditSettlementStatus::Settled,
        AccountCurrency::Usd,
        Some(1),
        Some(-1),
        &[Some(1)],
    )
    .unwrap();
    assert_eq!(
        total.merge(SelfStatisticsTotals {
            wallet: SelfStatisticsWalletTotals::observe(usd),
            ..SelfStatisticsTotals::default()
        }),
        Err(SelfStatisticsError::MixedCurrency)
    );
    assert_eq!(total, original);
    total.wallet.known_debit_picos = i128::MAX;
    let original = total;
    assert_eq!(
        total.merge(SelfStatisticsTotals {
            wallet: SelfStatisticsWalletTotals::observe(debit(1, CreditSettlementStatus::Settled)),
            ..SelfStatisticsTotals::default()
        }),
        Err(SelfStatisticsError::Arithmetic(
            StatisticsArithmeticError::Overflow
        ))
    );
    assert_eq!(total, original);
    total = SelfStatisticsTotals::default();
    total.requests.cancelled_count = u64::MAX;
    let original = total;
    let sample = self_request_totals(
        &dimensions(1, None, None),
        RequestRecordStatus::Cancelled,
        0,
        None,
        TokenTotals::default(),
        SelfStatisticsWalletObservation::Unknown,
    )
    .unwrap();
    assert!(total.merge(sample).is_err());
    assert_eq!(total, original);
}
