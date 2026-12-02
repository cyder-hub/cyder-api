use super::super::self_statistics::SelfStatisticsUsageRole;
use super::*;
use crate::{
    cost::rate_card::CurrencyCode,
    enums::{AccountCurrency, CreditSettlementStatus},
    usage::observation::{TOKEN_OUTPUT_STANDARD, UsageQuantitySource, UsageQuantityValue},
};

fn identity(id: i64, name: &str) -> OperationsFrozenIdentity {
    OperationsFrozenIdentity {
        id,
        name: Some(name.into()),
    }
}
fn known(currency: &str, amount: i64, usd: Option<i64>) -> OperationsMoneyObservation {
    OperationsMoneyObservation {
        amount: OperationsMoneyAmount::Known {
            currency: CurrencyCode::parse(currency).unwrap(),
            picos: amount,
            usd_picos: usd,
        },
        gaps: OperationsMoneyGaps {
            missing_fx: usd.is_none(),
            ..Default::default()
        },
    }
}
fn excluded() -> OperationsMoneyObservation {
    OperationsMoneyObservation {
        amount: OperationsMoneyAmount::Excluded(OperationsMoneyExclusion::Policy),
        gaps: Default::default(),
    }
}
fn debit(currency: AccountCurrency, amount: i64) -> SelfStatisticsWalletObservation {
    SelfStatisticsWalletObservation::from_settlement(
        CreditSettlementStatus::Settled,
        currency,
        Some(amount),
        (amount != 0).then_some(-amount),
        &[Some(amount)],
    )
    .unwrap()
}
fn component(
    ordinal: u16,
    model: i64,
    role: UsageComponentRole,
    tokens: u64,
) -> OperationsComponent {
    OperationsComponent::try_new(OperationsComponentInput {
        ordinal,
        role,
        model: Some(identity(model, &format!("frozen-model-{model}"))),
        provider: Some(identity(model + 100, "frozen-provider")),
        channel_api: Some(ChannelApiId::ChatCompletions),
        quantities: vec![SelfStatisticsUsageQuantity {
            component_ordinal: ordinal,
            key: TOKEN_OUTPUT_STANDARD,
            role: SelfStatisticsUsageRole::Chargeable,
            value: UsageQuantityValue::Known {
                quantity: tokens,
                source: UsageQuantitySource::ProviderReported,
            },
        }],
        valuation: known(
            "USD",
            i64::from(ordinal) * 10,
            Some(i64::from(ordinal) * 10),
        ),
        cost: excluded(),
    })
    .unwrap()
}
fn request(components: Vec<OperationsComponent>) -> OperationsRequest {
    OperationsRequest::try_new(
        OperationsDimensions {
            request_record_id: 7,
            received_at: 1_000,
            user: Some(identity(1, "frozen-user")),
            api_key: Some(identity(2, "frozen-key")),
            logical_model: Some(identity(3, "old-logical")),
            protocol: DownstreamProtocol::Openai,
            operation: RequestOperation::Conversation,
            status: RequestRecordStatus::Success,
            response_mode: Some(ActualResponseMode::Streaming),
            source: OperationsTrafficSource::Traffic,
            failure_category: None,
        },
        components,
        debit(AccountCurrency::Usd, 7),
    )
    .unwrap()
}
fn selection(view: OperationsView, grouping: OperationsGrouping) -> OperationsSelection {
    OperationsSelection {
        view,
        grouping,
        money_metric: OperationsMoneyMetric::Valuation,
        filters: Default::default(),
    }
}
fn source() -> OperationsRequest {
    request(vec![
        component(1, 10, UsageComponentRole::Primary, 11),
        component(2, 20, UsageComponentRole::HostedImageTool, 13),
        component(3, 20, UsageComponentRole::HostedImageTool, 17),
    ])
}

#[test]
fn request_owns_all_leaves_money_and_wallet_once_under_frozen_primary() {
    let r = source();
    let result = project_operations_request(
        &r,
        selection(OperationsView::Request, OperationsGrouping::Physical),
    )
    .unwrap();
    assert_eq!(result.total.requests.total().unwrap(), 1);
    assert_eq!(result.total.component_count, 3);
    assert_eq!(result.total.tokens.output.known_sum, 41);
    assert_eq!(result.total.valuation.complete_usd_picos(), Some(60));
    assert_eq!(result.total.cost.complete_usd_picos(), Some(0));
    assert_eq!(
        result
            .total
            .wallet
            .as_ref()
            .unwrap()
            .complete_debit_picos(AccountCurrency::Usd),
        Some(7)
    );
    assert_eq!(result.groups.len(), 1);
    assert_eq!(
        result.groups[&OperationsGroup::Physical(10)]
            .label
            .as_ref()
            .unwrap()
            .name,
        "frozen-model-10"
    );
    let logical = project_operations_request(
        &r,
        selection(OperationsView::Request, OperationsGrouping::Logical),
    )
    .unwrap();
    assert_eq!(logical.total, result.total);
    assert_eq!(
        logical.groups[&OperationsGroup::Logical(3)]
            .label
            .as_ref()
            .unwrap()
            .name,
        "old-logical"
    );
}

#[test]
fn component_groups_count_unique_parents_and_cannot_sum_group_request_counts() {
    let result = project_operations_request(
        &source(),
        selection(OperationsView::Component, OperationsGrouping::Physical),
    )
    .unwrap();
    assert_eq!(result.total.requests.total().unwrap(), 1);
    assert_eq!(result.total.component_count, 3);
    assert_eq!(result.total.tokens.output.known_sum, 41);
    assert!(result.total.wallet.is_none());
    assert_eq!(
        result.groups[&OperationsGroup::Physical(20)]
            .totals
            .requests
            .total()
            .unwrap(),
        1
    );
    assert_eq!(
        result.groups[&OperationsGroup::Physical(20)]
            .totals
            .component_count,
        2
    );
    assert_eq!(
        result.groups[&OperationsGroup::Physical(20)]
            .totals
            .tokens
            .output
            .known_sum,
        30
    );
    assert_eq!(
        result
            .groups
            .values()
            .map(|g| g.totals.requests.total().unwrap())
            .sum::<u64>(),
        2
    );
    assert_eq!(
        result
            .groups
            .values()
            .map(|g| g.totals.valuation.known_usd_picos)
            .sum::<i128>(),
        60
    );
}

#[test]
fn component_logical_group_preserves_request_binding_and_parent_dedup() {
    let result = project_operations_request(
        &source(),
        selection(OperationsView::Component, OperationsGrouping::Logical),
    )
    .unwrap();
    assert_eq!(result.groups.len(), 1);
    assert_eq!(
        result.groups[&OperationsGroup::Logical(3)].totals,
        result.total
    );
}

#[test]
fn conjunctive_filters_use_primary_in_request_and_actual_target_in_component() {
    let r = source();
    let mut s = selection(OperationsView::Component, OperationsGrouping::Physical);
    s.filters = OperationsFilters {
        user_id: Some(1),
        api_key_id: Some(2),
        primary_model_id: Some(10),
        logical_model_id: Some(3),
        physical_model_id: Some(20),
        provider_id: Some(120),
        channel_api: Some(ChannelApiId::ChatCompletions),
        protocol: Some(DownstreamProtocol::Openai),
        operation: Some(RequestOperation::Conversation),
        status: Some(RequestRecordStatus::Success),
        response_mode: Some(ActualResponseMode::Streaming),
        source: Some(OperationsTrafficSource::Traffic),
        failure_category: None,
    };
    let matched = project_operations_request(&r, s).unwrap();
    assert_eq!(matched.total.tokens.output.known_sum, 30);
    assert_eq!(matched.total.requests.total().unwrap(), 1);
    s.view = OperationsView::Request;
    assert_eq!(
        project_operations_request(&r, s)
            .unwrap()
            .total
            .requests
            .total()
            .unwrap(),
        0
    );
    s.filters.physical_model_id = Some(10);
    s.filters.provider_id = Some(110);
    assert_eq!(
        project_operations_request(&r, s)
            .unwrap()
            .total
            .tokens
            .output
            .known_sum,
        41
    );
    s.filters.user_id = Some(999);
    assert_eq!(
        project_operations_request(&r, s)
            .unwrap()
            .total
            .requests
            .total()
            .unwrap(),
        0
    );
    s.filters.user_id = Some(1);
    s.filters.api_key_id = Some(999);
    assert_eq!(
        project_operations_request(&r, s)
            .unwrap()
            .total
            .requests
            .total()
            .unwrap(),
        0
    );
}

#[test]
fn typed_failure_filter_remains_conjunctive_with_parent_and_component_filters() {
    use super::super::quality::QualityFailureCategory;
    let mut r = source();
    r.dimensions.status = RequestRecordStatus::Error;
    r.dimensions.failure_category = Some(QualityFailureCategory::UpstreamRateLimit);
    let mut s = selection(OperationsView::Component, OperationsGrouping::Physical);
    s.filters.user_id = Some(1);
    s.filters.physical_model_id = Some(20);
    s.filters.failure_category = Some(QualityFailureCategory::UpstreamRateLimit);
    assert_eq!(
        project_operations_request(&r, s)
            .unwrap()
            .total
            .requests
            .error,
        1
    );
    s.filters.failure_category = Some(QualityFailureCategory::UserRateLimit);
    assert_eq!(
        project_operations_request(&r, s)
            .unwrap()
            .total
            .requests
            .error,
        0
    );
    s.filters.failure_category = Some(QualityFailureCategory::UpstreamRateLimit);
    s.filters.user_id = Some(2);
    assert_eq!(
        project_operations_request(&r, s)
            .unwrap()
            .total
            .requests
            .error,
        0
    );
}

#[test]
fn deleted_and_rebound_current_models_have_no_effect_on_frozen_groups_or_key_names() {
    let r = source();
    let mut s = selection(OperationsView::Request, OperationsGrouping::Logical);
    s.filters.api_key_id = Some(2);
    s.filters.logical_model_id = Some(3);
    let result = project_operations_request(&r, s).unwrap();
    assert_eq!(
        result.groups[&OperationsGroup::Logical(3)]
            .label
            .as_ref()
            .unwrap()
            .name,
        "old-logical"
    );
    assert_eq!(
        r.dimensions().api_key.as_ref().unwrap().name.as_deref(),
        Some("frozen-key")
    );
    // No current catalog or Key configuration can be supplied to this function.
    s.filters.primary_model_id = Some(99);
    assert_eq!(
        project_operations_request(&r, s)
            .unwrap()
            .total
            .requests
            .total()
            .unwrap(),
        0
    );
}

#[test]
fn direct_unknown_and_missing_primary_keep_their_actual_attribution() {
    let mut r = source();
    r.dimensions.logical_model = None;
    let direct = project_operations_request(
        &r,
        selection(OperationsView::Request, OperationsGrouping::Logical),
    )
    .unwrap();
    assert!(direct.groups.contains_key(&OperationsGroup::PhysicalDirect));
    r.components
        .retain(|c| c.input.role != UsageComponentRole::Primary);
    let unknown = project_operations_request(
        &r,
        selection(OperationsView::Request, OperationsGrouping::Physical),
    )
    .unwrap();
    assert!(unknown.groups.contains_key(&OperationsGroup::Unknown));
    assert_eq!(unknown.total.tokens.output.known_sum, 30);
    let component = project_operations_request(
        &r,
        selection(OperationsView::Component, OperationsGrouping::Physical),
    )
    .unwrap();
    assert!(
        component
            .groups
            .contains_key(&OperationsGroup::Physical(20))
    );
    r.components.clear();
    assert_eq!(
        project_operations_request(
            &r,
            selection(OperationsView::Request, OperationsGrouping::Physical)
        )
        .unwrap()
        .total
        .requests
        .total()
        .unwrap(),
        1
    );
    assert_eq!(
        project_operations_request(
            &r,
            selection(OperationsView::Component, OperationsGrouping::Physical)
        )
        .unwrap()
        .total
        .requests
        .total()
        .unwrap(),
        0
    );
}

#[test]
fn effective_leaves_exclude_containers_totals_and_details_and_reject_duplicates() {
    let mut c = component(1, 10, UsageComponentRole::Primary, 5).input;
    for role in [
        SelfStatisticsUsageRole::BillableContainer,
        SelfStatisticsUsageRole::ReconciliationTotal,
        SelfStatisticsUsageRole::Detail,
    ] {
        let mut q = c.quantities[0];
        q.role = role;
        q.value = UsageQuantityValue::Known {
            quantity: 500,
            source: UsageQuantitySource::ProviderReported,
        };
        c.quantities.push(q);
    }
    assert_eq!(
        OperationsComponent::try_new(c.clone())
            .unwrap()
            .tokens()
            .output
            .known_sum,
        5
    );
    c.quantities.push(c.quantities[0]);
    assert_eq!(
        OperationsComponent::try_new(c),
        Err(OperationsError::Personal(
            SelfStatisticsError::DuplicateTokenLeaf
        ))
    );
}

#[test]
fn gap_counts_overlap_but_affected_requests_and_components_do_not() {
    let mut r = source();
    for c in &mut r.components {
        c.input.valuation = OperationsMoneyObservation {
            amount: OperationsMoneyAmount::Unknown,
            gaps: OperationsMoneyGaps {
                unpriced: true,
                unknown_usage: true,
                pending_projection: true,
                ..Default::default()
            },
        };
    }
    let result = project_operations_request(
        &r,
        selection(OperationsView::Request, OperationsGrouping::Physical),
    )
    .unwrap();
    let amount = &result.total.valuation;
    assert_eq!(amount.affected_requests, 1);
    assert_eq!(amount.affected_components, 3);
    assert_eq!(amount.request_gaps.unpriced, 1);
    assert_eq!(amount.request_gaps.unknown_usage, 1);
    assert_eq!(amount.component_gaps.unpriced, 3);
    assert_eq!(amount.component_gaps.unknown_usage, 3);
    assert_eq!(amount.complete_usd_picos(), None);
    assert_eq!(result.total.cost.complete_usd_picos(), Some(0));
}

#[test]
fn source_currencies_and_missing_fx_remain_separate_from_wallet_debit() {
    let mut r = source();
    r.components[0].input.valuation = known("EUR", 100, Some(120));
    r.components[1].input.valuation = known("CNY", 700, None);
    r.components[2].input.valuation = known("USD", 30, Some(30));
    let result = project_operations_request(
        &r,
        selection(OperationsView::Request, OperationsGrouping::Physical),
    )
    .unwrap();
    let amount = result.total.valuation;
    assert_eq!(
        amount.source_picos[&CurrencyCode::parse("EUR").unwrap()],
        100
    );
    assert_eq!(
        amount.source_picos[&CurrencyCode::parse("CNY").unwrap()],
        700
    );
    assert_eq!(amount.known_usd_picos, 150);
    assert_eq!(amount.complete_usd_picos(), None);
    assert_eq!(amount.component_gaps.missing_fx, 1);
    assert_eq!(
        result
            .total
            .wallet
            .unwrap()
            .complete_debit_picos(AccountCurrency::Usd),
        Some(7)
    );
}

#[test]
fn policy_and_zero_usage_exclusion_do_not_manufacture_missing_fees() {
    let mut r = source();
    for c in &mut r.components {
        c.input.valuation = OperationsMoneyObservation {
            amount: OperationsMoneyAmount::Excluded(OperationsMoneyExclusion::ZeroUsage),
            gaps: Default::default(),
        };
    }
    let result = project_operations_request(
        &r,
        selection(OperationsView::Request, OperationsGrouping::Physical),
    )
    .unwrap();
    assert_eq!(result.total.valuation.affected_requests, 0);
    assert_eq!(result.total.valuation.excluded_components, 3);
    assert_eq!(result.total.valuation.complete_usd_picos(), Some(0));
}

#[test]
fn wallet_is_request_only_verified_and_currency_isolated() {
    let mut s = selection(OperationsView::Component, OperationsGrouping::Physical);
    s.money_metric = OperationsMoneyMetric::WalletDebit;
    assert_eq!(
        project_operations_request(&source(), s),
        Err(OperationsError::ComponentWalletDebit)
    );
    let mut wallet = OperationsWalletTotals::observe(debit(AccountCurrency::Usd, 7));
    wallet
        .merge(&OperationsWalletTotals::observe(debit(
            AccountCurrency::Cny,
            11,
        )))
        .unwrap();
    assert_eq!(wallet.complete_debit_picos(AccountCurrency::Usd), Some(7));
    assert_eq!(wallet.complete_debit_picos(AccountCurrency::Cny), Some(11));
    wallet
        .merge(&OperationsWalletTotals::observe(
            SelfStatisticsWalletObservation::Pending,
        ))
        .unwrap();
    assert_eq!(wallet.complete_debit_picos(AccountCurrency::Usd), None);
    let mut r = source();
    r.dimensions.user = None;
    assert_eq!(
        OperationsRequest::try_new(r.dimensions, r.components, r.wallet),
        Err(OperationsError::UntrustedWalletOwner)
    );
}

#[test]
fn invalid_frozen_inputs_are_rejected_without_guessing_current_identity() {
    let r = source();
    let mut dims = r.dimensions.clone();
    dims.api_key.as_mut().unwrap().id = 0;
    assert_eq!(
        OperationsRequest::try_new(dims, r.components.clone(), r.wallet),
        Err(OperationsError::InvalidIdentity)
    );
    assert_eq!(
        OperationsRequest::try_new(
            r.dimensions.clone(),
            vec![r.components[0].clone(), r.components[0].clone()],
            r.wallet
        ),
        Err(OperationsError::InvalidComponents)
    );
    let mut tools = r.components.clone();
    tools[1].input.role = UsageComponentRole::Primary;
    assert_eq!(
        OperationsRequest::try_new(r.dimensions, tools, r.wallet),
        Err(OperationsError::InvalidComponents)
    );
    let mut c = component(1, 10, UsageComponentRole::Primary, 1).input;
    c.quantities[0].component_ordinal = 9;
    assert_eq!(
        OperationsComponent::try_new(c),
        Err(OperationsError::InvalidUsage)
    );
    assert!(serde_json::from_str::<OperationsFilters>("{\"key_secret\":\"bad\"}").is_err());
    assert_eq!(
        OperationsFilters {
            api_key_id: Some(-1),
            ..Default::default()
        }
        .validate(),
        Err(OperationsError::InvalidIdentity)
    );
}

#[test]
fn wide_sums_and_failed_merge_are_exact_and_atomic() {
    let mut r = source();
    for c in &mut r.components {
        c.input.valuation = known("USD", i64::MAX, Some(i64::MAX));
    }
    let a = project_operations_request(
        &r,
        selection(OperationsView::Request, OperationsGrouping::Physical),
    )
    .unwrap();
    assert_eq!(a.total.valuation.known_usd_picos, i128::from(i64::MAX) * 3);
    let mut total = OperationsTotals::empty(OperationsView::Request);
    total.merge(&a.total).unwrap();
    total.valuation.known_usd_picos = i128::MAX;
    let before = total.clone();
    assert_eq!(
        total.merge(&a.total),
        Err(OperationsError::Arithmetic(
            StatisticsArithmeticError::Overflow
        ))
    );
    assert_eq!(total, before);
    let mut counts = OperationsRequestCounts {
        success: u64::MAX,
        ..Default::default()
    };
    let before = counts;
    assert!(
        counts
            .merge(OperationsRequestCounts::one(RequestRecordStatus::Error))
            .is_err()
    );
    assert_eq!(counts, before);
}

#[test]
fn inconsistent_fx_unknown_zero_and_negative_money_do_not_become_valid_totals() {
    assert_eq!(
        known("USD", 7, Some(8)).validate(),
        Err(OperationsError::InvalidMoney)
    );
    assert_eq!(
        known("USD", 7, None).validate(),
        Err(OperationsError::InvalidMoney)
    );
    assert_eq!(
        known("EUR", -1, Some(0)).validate(),
        Err(OperationsError::InvalidMoney)
    );
    assert_eq!(
        OperationsMoneyObservation {
            amount: OperationsMoneyAmount::Unknown,
            gaps: Default::default()
        }
        .validate(),
        Err(OperationsError::InvalidMoney)
    );
    let mut x = excluded();
    x.gaps.pending_projection = true;
    assert_eq!(x.validate(), Err(OperationsError::InvalidMoney));
}

#[test]
fn frozen_label_uses_source_time_and_request_id_for_latest_name() {
    let mut label = SelfStatisticsLabel {
        received_at: 100,
        request_record_id: 2,
        name: "original".into(),
    };
    label.merge_latest(&SelfStatisticsLabel {
        received_at: 99,
        request_record_id: 3,
        name: "late-ingested".into(),
    });
    assert_eq!(label.name, "original");
    label.merge_latest(&SelfStatisticsLabel {
        received_at: 100,
        request_record_id: 3,
        name: "renamed-frozen".into(),
    });
    assert_eq!(label.name, "renamed-frozen");
}

#[test]
fn image_leaves_and_unknown_non_text_usage_survive_both_views_without_containers() {
    use crate::usage::observation::{
        UsageCache, UsageDirection, UsageMeasure, UsageModality, UsageObservationScope,
        UsagePurpose, UsageQuantityKey, UsageUnknownReason,
    };
    let image = UsageQuantityKey {
        measure: UsageMeasure::Image,
        direction: UsageDirection::Output,
        modality: UsageModality::Image,
        cache: UsageCache::NotApplicable,
        purpose: UsagePurpose::FinalImage,
        scope: UsageObservationScope::Component,
    };
    let mut c = component(2, 20, UsageComponentRole::HostedImageTool, 0).input;
    c.quantities = vec![SelfStatisticsUsageQuantity {
        component_ordinal: 2,
        key: image,
        role: SelfStatisticsUsageRole::BillableLeaf,
        value: UsageQuantityValue::Known {
            quantity: 2,
            source: UsageQuantitySource::GatewayObserved,
        },
    }];
    let mut container = c.quantities[0];
    container.role = SelfStatisticsUsageRole::BillableContainer;
    c.quantities.push(container);
    let mut r = request(vec![
        component(1, 10, UsageComponentRole::Primary, 5),
        OperationsComponent::try_new(c.clone()).unwrap(),
    ]);
    for view in [OperationsView::Request, OperationsView::Component] {
        let total = project_operations_request(&r, selection(view, OperationsGrouping::Physical))
            .unwrap()
            .total;
        assert_eq!(total.usage.quantities[&image].known_sum, 2);
        assert_eq!(total.usage.quantities[&image].known_samples, 1);
        assert_eq!(total.tokens.output.known_sum, 5);
    }
    c.quantities[0].value = UsageQuantityValue::Unknown {
        reason: UsageUnknownReason::NotObserved,
    };
    r.components[1] = OperationsComponent::try_new(c).unwrap();
    let total = project_operations_request(
        &r,
        selection(OperationsView::Request, OperationsGrouping::Physical),
    )
    .unwrap()
    .total;
    assert_eq!(total.usage.quantities[&image].known_samples, 0);
    assert_eq!(total.usage.quantities[&image].unknown_samples, 1);
}

#[test]
fn missing_all_fx_does_not_claim_a_known_zero_usd_subtotal() {
    let mut r = source();
    for c in &mut r.components {
        c.input.valuation = known("EUR", 100, None);
    }
    let total = project_operations_request(
        &r,
        selection(OperationsView::Request, OperationsGrouping::Physical),
    )
    .unwrap()
    .total;
    assert_eq!(total.valuation.known_source_components, 3);
    assert_eq!(total.valuation.known_usd_components, 0);
    assert_eq!(total.valuation.known_usd_subtotal_picos(), None);
    assert_eq!(total.valuation.complete_usd_picos(), None);
    assert_eq!(
        total.valuation.source_picos[&CurrencyCode::parse("EUR").unwrap()],
        300
    );
}

#[test]
fn invalid_aggregate_money_is_rejected_atomically_before_currency_merge() {
    let mut value = OperationsMoneyTotals::default();
    let original = value.clone();
    let invalid = OperationsMoneyTotals {
        known_usd_picos: -1,
        ..Default::default()
    };
    assert_eq!(value.merge(&invalid), Err(OperationsError::InvalidMoney));
    assert_eq!(value, original);
    let mut wallet = OperationsWalletTotals::observe(debit(AccountCurrency::Usd, 7));
    let original = wallet.clone();
    let mut other = OperationsWalletTotals::observe(debit(AccountCurrency::Cny, 11));
    let total = other
        .currencies
        .remove(&CurrencyCode::parse("CNY").unwrap())
        .unwrap();
    other
        .currencies
        .insert(CurrencyCode::parse("USD").unwrap(), total);
    assert_eq!(wallet.merge(&other), Err(OperationsError::InvalidMoney));
    assert_eq!(wallet, original);
}

#[test]
fn request_only_money_gaps_do_not_invent_components_or_duplicate_parent_counts() {
    let gap = OperationsMoneyGaps {
        pending_settlement: true,
        ..OperationsMoneyGaps::default()
    };
    let empty = OperationsMoneyTotals::default()
        .with_request_gaps(gap)
        .unwrap();
    assert_eq!(empty.affected_requests, 1);
    assert_eq!(empty.affected_components, 0);
    assert_eq!(empty.component_gaps, OperationsGapCounts::default());
    assert_eq!(empty.request_gaps.pending_settlement, 1);
    assert_eq!(empty.complete_usd_picos(), None);
    let repeated = empty.clone().with_request_gaps(gap).unwrap();
    assert_eq!(repeated, empty);
    let mut aggregate = empty.clone();
    aggregate.merge(&empty).unwrap();
    assert_eq!(
        aggregate.with_request_gaps(gap),
        Err(OperationsError::InvalidMoney)
    );

    let observation = OperationsMoneyObservation {
        amount: OperationsMoneyAmount::Excluded(OperationsMoneyExclusion::Policy),
        gaps: OperationsMoneyGaps::default(),
    };
    assert_eq!(
        OperationsMoneyTotals::from_observations(std::iter::repeat_n(&observation, 9)),
        Err(OperationsError::InvalidComponents)
    );
}

#[test]
fn frozen_identity_names_accept_source_valid_unicode_without_changing_labels() {
    for name in [
        "中".repeat(100),
        "名".repeat(120),
        "🦀".repeat(120),
        "a".repeat(256),
    ] {
        let frozen = identity(1, &name);
        frozen.validate().unwrap();
        assert_eq!(frozen.name.as_deref(), Some(name.as_str()));
        let mut input = component(1, 10, UsageComponentRole::Primary, 11).input;
        input.provider = Some(frozen.clone());
        let component = OperationsComponent::try_new(input).unwrap();
        let mut dimensions = source().dimensions;
        dimensions.api_key = Some(frozen);
        let request =
            OperationsRequest::try_new(dimensions, vec![component], debit(AccountCurrency::Usd, 7))
                .unwrap();
        for view in [OperationsView::Request, OperationsView::Component] {
            let projected =
                project_operations_request(&request, selection(view, OperationsGrouping::Physical))
                    .unwrap();
            assert_eq!(projected.total.requests.total().unwrap(), 1);
            assert_eq!(projected.total.tokens.output.known_sum, 11);
        }
    }
}

#[test]
fn frozen_identity_names_remain_bounded_in_characters_and_allow_missing_history() {
    for name in [
        String::new(),
        "a".repeat(257),
        "中".repeat(257),
        "🦀".repeat(257),
    ] {
        assert_eq!(
            identity(1, &name).validate(),
            Err(OperationsError::InvalidIdentity)
        );
    }
    assert!(identity(1, &"🦀".repeat(256)).validate().is_ok());
    assert!(
        OperationsFrozenIdentity { id: 1, name: None }
            .validate()
            .is_ok()
    );
    assert_eq!(
        OperationsFrozenIdentity { id: 0, name: None }.validate(),
        Err(OperationsError::InvalidIdentity)
    );
}
