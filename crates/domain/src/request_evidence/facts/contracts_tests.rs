use super::tests::{dispatched, tool, unsent};
use super::*;
use crate::usage::observation::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn id(value: i64) -> FactId {
    FactId::try_new(value).unwrap()
}
fn n(value: i64) -> Nonnegative {
    Nonnegative::try_new(value).unwrap()
}
fn owner() -> Billing {
    Billing {
        billing_profile_version_id: Some(id(10)),
        rate_card_version_id: Some(id(20)),
        ..Default::default()
    }
}
fn quantity() -> BillingUsage {
    serde_json::from_value(json!({"measure":"TOKEN","direction":"INPUT","modality":"TEXT","cache_kind":"UNCACHED","purpose":"STANDARD","accounting_role":"CHARGEABLE","quantity":"0","source":"PROVIDER_REPORTED"})).unwrap()
}

#[test]
fn exact_scalars_keep_large_values_and_reject_noncanonical_or_lossy_inputs() {
    for value in [
        json!(0),
        json!(-1),
        json!("-1"),
        json!("01"),
        json!("+1"),
        json!("-0"),
        json!("1.0"),
        json!("1e0"),
        json!("9223372036854775808"),
    ] {
        assert!(
            serde_json::from_value::<Nonnegative>(value.clone()).is_err(),
            "{value}"
        );
        assert!(serde_json::from_value::<FactId>(value).is_err());
    }
    for value in [0, 9_007_199_254_740_993, i64::MAX] {
        let encoded = serde_json::to_value(n(value)).unwrap();
        assert_eq!(encoded, json!(value.to_string()));
        assert_eq!(
            serde_json::from_value::<Nonnegative>(encoded)
                .unwrap()
                .get(),
            value
        );
    }
    assert!(serde_json::from_value::<FactId>(json!("0")).is_err());
    let mut input = unsent();
    input.record.received_at = MAX_SAFE_INTEGER + 1;
    assert!(TerminalRecord::try_new(input).is_err());
}

#[test]
fn owner_values_are_exclusive_provider_totals_have_no_role_and_dimensions_are_unique() {
    let mut body = owner();
    body.usage.push(quantity());
    body.validate().unwrap();
    body.usage[0].quantity = None;
    body.usage[0].source = None;
    body.usage[0].unknown_reason = Some(UsageUnknownReason::NotObserved);
    body.validate().unwrap();
    body.usage[0].quantity = Some(n(0));
    assert!(body.validate().is_err());
    body.usage[0] = quantity();
    body.usage[0].purpose = UsagePurpose::ProviderTotal;
    assert!(body.validate().is_err());
    body.usage[0].accounting_role = None;
    body.validate().unwrap();
    body.usage.push(body.usage[0].clone());
    assert!(body.validate().is_err());
}

#[test]
fn owner_references_require_their_actual_parents_and_adjustment_pair() {
    let mut body = owner();
    body.validate().unwrap();
    body.billing_profile_version_id = None;
    assert!(body.validate().is_err());
    body = owner();
    body.schedule = Some(ScheduleReference {
        schedule_version_id: id(30),
        matched: false,
    });
    body.rate_card_version_id = None;
    assert!(body.validate().is_err());
    body = owner();
    body.rate_card_version_id = None;
    body.pricing_adjustment_id = Some(id(40));
    assert!(body.validate().is_err());
    for factor in [0, 1000, 1_000_000] {
        body.adjustment_factor_permille = Some(factor);
        body.validate().unwrap();
    }
    body.adjustment_factor_permille = Some(1_000_001);
    assert!(body.validate().is_err());
    body.adjustment_factor_permille = Some(1000);
    body.pricing_adjustment_id = None;
    assert!(body.validate().is_err());
}

#[test]
fn saved_price_amounts_are_structural_facts_and_do_not_rerate_quantity_or_unit_price() {
    let mut body = owner();
    let mut usage = quantity();
    usage.quantity = None;
    usage.source = None;
    usage.unknown_reason = Some(UsageUnknownReason::NotObserved);
    usage.price = Some(BillingPrice {
        unit_amount_picos: n(1),
        amount_picos: n(77),
    });
    body.usage.push(usage);
    body.request_charge = Some(RequestCharge {
        unit_amount_picos: n(1),
        amount_picos: n(9),
        issues: vec![],
    });
    body.validate().unwrap();
    body.usage[0].accounting_role = Some(BillingUsageRole::Detail);
    assert!(body.validate().is_err());
    body.usage[0].accounting_role = Some(BillingUsageRole::Chargeable);
    body.rate_card_version_id = None;
    assert!(body.validate().is_err());
}

#[test]
fn image_prices_require_final_specified_unique_results_without_duplicate_aggregate_charges() {
    let mut body = owner();
    let image:BillingImage=serde_json::from_value(json!({"result_id":"6:native1","result_class":"FINAL","source":"PROVIDER_RESPONSE","downstream_materialized":false,
        "spec":{"dimensions":{"width":1,"height":1,"source":"PROVIDER_REPORTED"}},"price":{"unit_amount_picos":"1","amount_picos":"77"}})).unwrap();
    body.images.push(image.clone());
    body.validate().unwrap();
    body.images[0].result_class = ImageResultClass::Preview;
    assert!(body.validate().is_err());
    body.images[0] = image.clone();
    body.images[0].spec = None;
    assert!(body.validate().is_err());
    body.images[0] = image.clone();
    body.images[0].spec = Some(BillingImageSpec::default());
    assert!(body.validate().is_err());
    body.images[0] = image.clone();
    body.images.push(image.clone());
    assert!(body.validate().is_err());
    body.images = vec![image];
    let mut aggregate:BillingUsage=serde_json::from_value(json!({"measure":"IMAGE","direction":"OUTPUT","modality":"IMAGE","cache_kind":"NOT_APPLICABLE","purpose":"FINAL_IMAGE","accounting_role":"CHARGEABLE","quantity":"1","source":"PROVIDER_REPORTED"})).unwrap();
    aggregate.price = Some(BillingPrice {
        unit_amount_picos: n(1),
        amount_picos: n(1),
    });
    body.usage.push(aggregate);
    assert!(body.validate().is_err());
    body.usage[0].price = None;
    body.validate().unwrap();
}

#[test]
fn issue_locations_and_owner_total_budget_preserve_dispatch_basis_exceptions() {
    let mut body = owner();
    body.usage.push(quantity());
    let issue = PricingIssue {
        code: PricingIssueCode::MissingPrice,
        selector: None,
        at_dispatch: None,
    };
    body.usage[0].issues.push(issue.clone());
    body.validate().unwrap();
    body.usage[0].issues.push(issue.clone());
    assert!(body.validate().is_err());
    body.usage[0].issues = vec![PricingIssue {
        selector: Some(body.usage[0].dimension()),
        ..issue.clone()
    }];
    assert!(body.validate().is_err());
    body.usage[0].issues.clear();
    body.issues = vec![PricingIssue {
        selector: Some(body.usage[0].dimension()),
        ..issue
    }];
    assert!(body.validate().is_err());
    body.issues[0].at_dispatch = Some(DispatchPriceBasis {
        input_total_tokens: None,
        image_spec: None,
    });
    body.validate().unwrap();
    body.issues = (0..MAX_PRICING_ISSUES)
        .map(|value| PricingIssue {
            code: PricingIssueCode::MissingPrice,
            selector: None,
            at_dispatch: Some(DispatchPriceBasis {
                input_total_tokens: Some(n(value as i64)),
                image_spec: None,
            }),
        })
        .collect();
    body.validate().unwrap();
    body.issues.push(PricingIssue {
        code: PricingIssueCode::MissingPrice,
        selector: None,
        at_dispatch: Some(DispatchPriceBasis {
            input_total_tokens: Some(n(MAX_PRICING_ISSUES as i64)),
            image_spec: None,
        }),
    });
    assert!(body.validate().is_err());
}

#[test]
fn tool_call_count_known_bit_is_independent_of_known_zero_and_cannot_enter_primary_flags() {
    let mut input = dispatched();
    input.tools.push(tool(7));
    let t = &mut input.tools[0];
    t.usage_flags =
        UsageFlags::try_new(t.usage_flags.bits() | UsageFlags::CALL_COUNT_KNOWN).unwrap();
    TerminalRecord::try_new(input.clone()).unwrap();
    input.tools[0].call_count = n(2);
    TerminalRecord::try_new(input.clone()).unwrap();
    input.tools[0].usage_flags = UsageFlags::try_new(2).unwrap();
    assert!(TerminalRecord::try_new(input.clone()).is_err());
    input.tools.clear();
    input.data.primary_usage_flags =
        UsageFlags::try_new(input.data.primary_usage_flags.bits() | UsageFlags::CALL_COUNT_KNOWN)
            .unwrap();
    assert!(TerminalRecord::try_new(input).is_err());
    assert!(UsageFlags::try_new(1 << 20).is_err());
    assert!(
        UsageFlags::default()
            .with_request_status(Some(UsageStatus::FinalComplete))
            .validate_location(true)
            .is_err()
    );
}

#[test]
fn fx_uses_reference_actual_owner_ordinals_and_have_unique_scoped_issues() {
    let mut input = dispatched();
    input.tools.push(tool(7));
    let reference:FxReference=serde_json::from_value(json!({"fx_rate_fact_id":"50","uses":[{"tool_ordinal":null,"use":"PRICING_TO_USD"},{"tool_ordinal":7,"use":"USD_TO_WALLET"}]})).unwrap();
    input.data.billing_json.fx.push(reference);
    TerminalRecord::try_new(input.clone()).unwrap();
    input.data.billing_json.fx[0].uses[1].tool_ordinal = Some(8);
    assert!(TerminalRecord::try_new(input.clone()).is_err());
    input.data.billing_json.fx[0].uses[1].tool_ordinal = Some(7);
    let duplicate = input.data.billing_json.fx[0].uses[0];
    input.data.billing_json.fx[0].uses.push(duplicate);
    assert!(TerminalRecord::try_new(input).is_err());
}

#[test]
fn patch_empty_plan_is_preserved_and_relations_cannot_invent_rule_endpoints() {
    let mut input = dispatched();
    let empty = PatchEvidence {
        version_ids: vec![],
        planned_rules: Some(vec![]),
        result: PatchApplicationResult::NotNeeded,
        evaluation_issue: None,
        overrides: vec![],
        conflicts: vec![],
        failed_rule: None,
    };
    input.data.detail_json.patch = Some(empty);
    let record = TerminalRecord::try_new(input.clone()).unwrap();
    let detail: Value = serde_json::from_str(&record.detail_json()).unwrap();
    assert_eq!(detail["patch"]["planned_rules"], json!([]));
    let rule = PatchRuleReference {
        version_id: id(40),
        rule_ordinal: 1,
    };
    input.data.detail_json.patch.as_mut().unwrap().planned_rules = Some(vec![rule]);
    assert!(TerminalRecord::try_new(input).is_err());
}

#[test]
fn saved_diagnostics_keep_required_objects_closed_reasons_and_whole_body_bounds() {
    let complete = json!({"request":{"events":[]},"response":{"events":[]}});
    let parsed = Diagnostic::decode(&serde_json::to_vec(&complete).unwrap()).unwrap();
    assert_eq!(serde_json::to_value(parsed).unwrap(), complete);
    for value in [
        json!({}),
        json!({"request":[],"response":{"events":[]}}),
        json!({"request":{"events":null},"response":{"events":[]}}),
        json!({"request":{"events":[],"unavailable_reason":"UNSUPPORTED"},"response":{"events":[]}}),
        json!({"request":{"events":[],"unexpected":true},"response":{"events":[]}}),
    ] {
        assert!(Diagnostic::decode(&serde_json::to_vec(&value).unwrap()).is_err());
    }
    assert!(
        Diagnostic::decode(br#"{"request":{"events":[],"events":[]},"response":{"events":[]}}"#)
            .is_err()
    );
    assert!(Diagnostic::decode(&vec![b' '; MAX_TERMINAL_BYTES + 1]).is_err());
    let keys: BTreeSet<_> = complete
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, BTreeSet::from(["request", "response"]));
}
