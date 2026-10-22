//! Synthetic domain shapes only; database existence/ownership is the Writer's
//! later batched-reference gate, never inferred from these sample identifiers.
use super::*;
use crate::{enums::*, request_evidence::*, usage::v2::*};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn id(value: i64) -> FactIdV22 {
    FactIdV22::try_new(value).unwrap()
}
fn n(value: i64) -> NonnegativeV22 {
    NonnegativeV22::try_new(value).unwrap()
}
fn unsent() -> TerminalRecordInputV22 {
    serde_json::from_value(json!({
        "record": {"record_id":"9007199254740993","request_id":"00000000-0000-0000-0000-000000000001","user_id":"2","api_key_id":"3","api_key_credential_id":"4","operation":"CONVERSATION","downstream_protocol":"OPENAI","status":"ERROR","visibility":"not_visible","error_code":"invalid_request_error","upstream_outcome":"NOT_DISPATCHED","actual_response_mode":"NOT_FORMED","received_at":1000,"persisted_at":1010,"total_duration_ms":10},
        "data": {"request_record_id":"9007199254740993","record_format_version":22,"pricing_amount_picos":"0","cost_amount_picos":"0","wallet_amount_picos":"0","pricing_usd_amount_picos":"0","cost_usd_amount_picos":"0","wallet_usd_amount_picos":"0","pricing_status":"NOT_BILLABLE","cost_status":"NOT_BILLABLE","wallet_settlement_status":"NOT_REQUIRED","has_pricing_adjustment":false,"primary_pricing_issue_flags":0,"detail_json":{"terminal_stage":"PRE_DISPATCH"},"billing_json":{}},
        "tool":null,"artifacts":[]
    })).unwrap()
}
fn quantity(key: UsageQuantityKey, value: i64) -> UsageV22 {
    UsageV22 {
        measure: key.measure,
        direction: key.direction,
        modality: key.modality,
        cache_kind: key.cache,
        purpose: key.purpose,
        accounting_role: Some(BillingUsageRoleV22::Chargeable),
        quantity: Some(n(value)),
        source: Some(UsageQuantitySource::ProviderReported),
        unknown_reason: None,
        price: None,
        issues: vec![],
    }
}
fn selected(input: &mut TerminalRecordInputV22) {
    let r = &mut input.record;
    r.model_id = Some(id(20));
    r.model_version_id = Some(id(21));
    r.provider_id = Some(id(10));
    r.provider_version_id = Some(id(11));
    r.provider_credential_id = Some(id(12));
    r.api_id = Some(crate::channel::ChannelApiId::ChatCompletions);
    r.requested_model_name = Some("captured-model".into());
}
fn dispatched() -> TerminalRecordInputV22 {
    let mut input = unsent();
    selected(&mut input);
    let r = &mut input.record;
    r.status = RequestRecordStatus::Success;
    r.error_code = None;
    r.visibility = ResponseVisibility::BodyStarted;
    r.actual_response_mode = ActualResponseMode::Streaming;
    r.upstream_outcome = UpstreamOutcome::Succeeded;
    r.upstream_http_status = Some(200);
    let d = &mut input.data;
    d.upstream_request_sent_after_ms = Some(0);
    d.first_response_body_after_ms = Some(0);
    d.first_token_after_ms = Some(0);
    d.usage_status = Some(UsageStatusV22::FinalComplete);
    d.known_token_lower_bound = Some(n(0));
    d.known_input_tokens = Some(n(0));
    d.known_cache_read_input_tokens = Some(n(0));
    d.known_output_tokens = Some(n(0));
    d.primary_output_tokens = Some(n(0));
    d.pricing_currency_code = Some(MoneyCurrencyV22::Usd);
    d.pricing_status = PricingStatusV22::Rated;
    d.cost_status = PricingStatusV22::Rated;
    let detail = &mut d.detail_json;
    detail.terminal_stage = TerminalStageV22::DownstreamDelivery;
    detail.upstream_request_sent_at = Some(1000);
    detail.upstream_response_headers_after_ms = Some(0);
    detail.upstream_first_body_chunk_after_ms = Some(0);
    detail.max_upstream_response_idle_ms = Some(0);
    detail.downstream_http_status = Some(200);
    detail.actual_upstream_method = Some("POST".into());
    detail.actual_upstream_url =
        Some(CapturedUrlV22::capture("https://provider.example/v1/chat?key=synthetic").unwrap());
    detail.downstream_url =
        Some(CapturedUrlV22::capture("/ai/chat/completions?model=captured-model").unwrap());
    detail.request_contract = Some(crate::channel::ApiRequestContractId::ChatCompletions);
    detail.rules_version = Some(6);
    detail.selection_reason = Some(ChannelApiSelectionReason::ProtocolMatch);
    detail.producer_profile = Some(UsageProducerProfileV2::OpenAiConversation);
    let b = &mut d.billing_json;
    b.billing_profile_version_id = Some(id(30));
    b.rate_card_version_id = Some(id(31));
    b.pricing_at = Some(1000);
    b.usage = vec![
        quantity(TOKEN_INPUT_STANDARD, 0),
        quantity(TOKEN_OUTPUT_STANDARD, 0),
    ];
    input
}
fn with_tool() -> TerminalRecordInputV22 {
    let mut input = dispatched();
    let d = &mut input.data;
    d.pricing_amount_picos = Some(n(1));
    d.cost_amount_picos = Some(n(1));
    d.pricing_usd_amount_picos = Some(n(1));
    d.cost_usd_amount_picos = Some(n(1));
    d.known_output_images = Some(n(1));
    let mut tool = ToolBillingV22 {
        billing_profile_version_id: Some(id(40)),
        rate_card_version_id: Some(id(41)),
        source_currency_code: Some(MoneyCurrencyV22::Cny),
        wallet_amount_picos: Some(n(0)),
        ..ToolBillingV22::default()
    };
    let mut q = quantity(IMAGE_OUTPUT_FINAL, 1);
    q.price = Some(PriceV22 {
        unit_amount_picos: n(6),
        amount_picos: n(6),
    });
    tool.usage.push(q);
    d.billing_json.tool = Some(tool);
    d.billing_json.fx.push(FxReferenceV22 {
        fx_rate_fact_id: id(50),
        uses: vec![FxUseV22::ToolToPricing],
        issues: vec![],
    });
    input.tool = Some(RequestRecordToolV22 {
        request_record_id: input.record.record_id,
        tool_model_version_id: id(61),
        tool_pricing_usd_amount_picos: Some(n(1)),
        tool_cost_usd_amount_picos: Some(n(1)),
        tool_wallet_usd_amount_picos: Some(n(0)),
        primary_pricing_status: PricingStatusV22::Rated,
        tool_pricing_status: PricingStatusV22::Rated,
        primary_cost_status: PricingStatusV22::Rated,
        tool_cost_status: PricingStatusV22::Rated,
        primary_wallet_settlement_status: WalletSettlementStatusV22::NotRequired,
        tool_wallet_settlement_status: WalletSettlementStatusV22::NotRequired,
        tool_pricing_issue_flags: 0,
    });
    input
}

#[test]
fn v22_explicitly_excluded_zero_tool_share_does_not_require_a_known_request_cost() {
    let mut input = with_tool();
    input.data.usage_status = Some(UsageStatusV22::FinalPartial);
    input.data.known_output_tokens = None;
    input.data.primary_output_tokens = None;
    input.data.pricing_status = PricingStatusV22::PartiallyRated;
    input.data.cost_status = PricingStatusV22::Unrated;
    input.data.cost_amount_picos = None;
    input.data.cost_usd_amount_picos = None;
    let q = input
        .data
        .billing_json
        .usage
        .iter_mut()
        .find(|q| q.direction == UsageDirection::Output)
        .unwrap();
    q.quantity = None;
    q.source = None;
    q.unknown_reason = Some(UsageUnknownReason::NotObserved);
    q.price = None;
    input.data.primary_pricing_issue_flags = 2;
    let t = input.tool.as_mut().unwrap();
    t.primary_pricing_status = PricingStatusV22::Unrated;
    t.primary_cost_status = PricingStatusV22::Unrated;
    t.tool_cost_status = PricingStatusV22::NotBillable;
    t.tool_cost_usd_amount_picos = Some(n(0));
    assert!(TerminalRecordV22::try_new(input.clone()).is_ok());
    let mut bad = input.clone();
    bad.tool.as_mut().unwrap().tool_cost_status = PricingStatusV22::Rated;
    assert!(TerminalRecordV22::try_new(bad).is_err());
    input.tool.as_mut().unwrap().tool_cost_usd_amount_picos = Some(n(1));
    assert!(TerminalRecordV22::try_new(input).is_err());
}
fn patch_empty() -> PatchV22 {
    PatchV22 {
        version_ids: vec![],
        planned_rules: Some(vec![]),
        result: PatchApplicationResultV22::NotNeeded,
        evaluation_issue: None,
        overrides: vec![],
        conflicts: vec![],
        failed_rule: None,
    }
}
fn artifact(request_record_id: FactIdV22) -> RequestArtifactV22 {
    RequestArtifactV22 {
        request_record_id,
        artifact_kind: ArtifactKindV4::DownstreamResponse,
        storage_backend: Some(ArtifactStorageBackendV4::Local),
        object_state: ArtifactObjectStateV4::Present,
        object_state_updated_at: 1010,
        captured_at: 1009,
        partial_reason: None,
        failure_code: None,
        content_type: ArtifactContentTypeV4::Json,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: Some(n(0)),
        stored_size_bytes: Some(n(20)),
        content_sha256: Some("a".repeat(64)),
        object_sha256: Some("b".repeat(64)),
    }
}
fn valid(input: TerminalRecordInputV22) -> TerminalRecordV22 {
    TerminalRecordV22::try_new(input).unwrap()
}
fn reject(input: TerminalRecordInputV22, field: &str) {
    let e = TerminalRecordV22::try_new(input).unwrap_err();
    assert_eq!(e.field, field, "{e}");
}
fn decode_reject(value: Value) {
    assert!(TerminalRecordV22::decode(&serde_json::to_vec(&value).unwrap()).is_err());
}

#[test]
fn v22_all_82_columns_have_exact_types_nullability_and_source_mapping() {
    let manifest: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../database/tests/fixtures/database_refactor_phase2/target-manifest.json"
    )))
    .unwrap();
    let input = with_tool();
    let row = artifact(input.record.record_id);
    let shapes = [
        (
            "request_record",
            serde_json::to_value(&input.record).unwrap(),
            28,
        ),
        (
            "request_record_data",
            serde_json::to_value(&input.data).unwrap(),
            28,
        ),
        (
            "request_record_tool",
            serde_json::to_value(input.tool.as_ref().unwrap()).unwrap(),
            12,
        ),
        ("request_artifact", serde_json::to_value(row).unwrap(), 14),
    ];
    assert_eq!(FIELD_CONTRACTS_V22.len(), 82);
    for (table, shape, count) in shapes {
        let fields = FIELD_CONTRACTS_V22
            .iter()
            .filter(|f| f.table == table)
            .collect::<Vec<_>>();
        assert_eq!(fields.len(), count);
        assert_eq!(shape.as_object().unwrap().len(), count);
        let columns = manifest["tables"][table]["columns"].as_array().unwrap();
        for (field, column) in fields.into_iter().zip(columns) {
            assert_eq!(field.column, column["name"].as_str().unwrap());
            assert_eq!(field.nullable, column["nullable"].as_bool().unwrap());
            assert_eq!(field.source, column["source"].as_str().unwrap());
            assert!(!field.rust_type.is_empty());
            assert!(shape.get(field.column).is_some());
            let mut probe = shape.clone();
            probe[field.column] = Value::Null;
            let accepts_null = match table {
                "request_record" => serde_json::from_value::<RequestRecordV22>(probe).is_ok(),
                "request_record_data" => {
                    serde_json::from_value::<RequestRecordDataV22>(probe).is_ok()
                }
                "request_record_tool" => {
                    serde_json::from_value::<RequestRecordToolV22>(probe).is_ok()
                }
                "request_artifact" => serde_json::from_value::<RequestArtifactV22>(probe).is_ok(),
                _ => unreachable!(),
            };
            assert_eq!(
                accepts_null, field.nullable,
                "{}.{} wire nullability",
                table, field.column
            );
        }
    }
    assert_eq!(
        MAX_TERMINAL_V22_BYTES,
        super::super::v21::MAX_EVIDENCE_ENVELOPE_V21_BYTES
    );
}

#[test]
fn v22_unsent_and_selected_unsent_keep_unknown_usage_null_without_fake_debit() {
    for selected_target in [false, true] {
        let mut input = unsent();
        if selected_target {
            selected(&mut input);
        }
        let terminal = valid(input);
        let value: Value = serde_json::from_slice(&terminal.encode().unwrap()).unwrap();
        assert!(value["data"]["usage_status"].is_null());
        assert!(value["data"]["known_token_lower_bound"].is_null());
        assert_eq!(value["data"]["wallet_amount_picos"], "0");
        assert_eq!(terminal.billing_json(), "{}");
        assert_eq!(
            TerminalRecordV22::decode(&terminal.encode().unwrap()).unwrap(),
            terminal
        );
    }
    let mut bad = unsent();
    bad.data.known_output_tokens = Some(n(0));
    reject(bad, "dispatch");
    let mut bad = unsent();
    bad.data.wallet_amount_picos = n(1);
    reject(bad, "dispatch");
}

#[test]
fn v22_observed_invalid_calling_names_and_unsent_connection_failure_are_retained() {
    for name in ["", "  ", "model\ninvalid"] {
        let mut input = unsent();
        input.record.requested_model_name = Some(name.into());
        let terminal = valid(input);
        assert_eq!(
            terminal.input().record.requested_model_name.as_deref(),
            Some(name)
        );
    }
    let mut input = unsent();
    selected(&mut input);
    input.record.upstream_outcome = UpstreamOutcome::Failed;
    let terminal = valid(input);
    assert!(terminal.input().data.usage_status.is_none());
    assert_eq!(terminal.input().data.wallet_amount_picos.get(), 0);
}

#[test]
fn v22_codec_preserves_zero_false_absence_and_values_above_2_to_53() {
    let mut input = dispatched();
    input.data.detail_json.retry_after_seconds = Some(0);
    input.data.detail_json.patch = Some(patch_empty());
    input.data.billing_json.schedule = Some(ScheduleReferenceV22 {
        schedule_version_id: id(9_007_199_254_740_995),
        matched: false,
    });
    input.data.billing_json.usage[0].quantity = Some(n(9_007_199_254_740_993));
    input.data.known_input_tokens = Some(n(9_007_199_254_740_993));
    input.data.known_token_lower_bound = Some(n(9_007_199_254_740_993));
    let terminal = valid(input);
    let encoded = terminal.encode().unwrap();
    let value: Value = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(value["record"]["record_id"], "9007199254740993");
    assert_eq!(value["data"]["known_input_tokens"], "9007199254740993");
    assert_eq!(value["data"]["first_token_after_ms"], 0);
    let detail: Value = serde_json::from_str(&terminal.detail_json()).unwrap();
    let billing: Value = serde_json::from_str(&terminal.billing_json()).unwrap();
    assert_eq!(detail["retry_after_seconds"], 0);
    assert!(detail.get("error_summary").is_none());
    assert_eq!(billing["schedule"]["matched"], false);
    assert_eq!(detail["patch"]["planned_rules"], json!([]));
    assert_eq!(TerminalRecordV22::decode(&encoded).unwrap(), terminal);
}

#[test]
fn v22_numeric_contract_rejects_json_numbers_negative_overflow_and_noncanonical_strings() {
    for raw in [
        json!(1),
        json!(-1),
        json!("-1"),
        json!("01"),
        json!("+1"),
        json!("1.0"),
        json!("9223372036854775808"),
    ] {
        assert!(serde_json::from_value::<NonnegativeV22>(raw).is_err());
    }
    assert!(serde_json::from_value::<FactIdV22>(json!("0")).is_err());
    assert_eq!(
        serde_json::from_value::<NonnegativeV22>(json!("9223372036854775807"))
            .unwrap()
            .get(),
        i64::MAX
    );
    let mut value = serde_json::to_value(unsent()).unwrap();
    value["record"]["user_id"] = json!(9007199254740993_u64);
    decode_reject(value);
    let mut input = unsent();
    input.record.received_at = MAX_SAFE_INTEGER_V22 + 1;
    reject(input, "received_at");
}

#[test]
fn v22_unknown_observation_is_exclusive_and_does_not_duplicate_missing_usage_issue() {
    let mut input = dispatched();
    input.data.usage_status = Some(UsageStatusV22::FinalPartial);
    let q = &mut input.data.billing_json.usage[0];
    q.quantity = None;
    q.source = None;
    q.unknown_reason = Some(UsageUnknownReason::NotObserved);
    let terminal = valid(input.clone());
    let body: Value = serde_json::from_str(&terminal.billing_json()).unwrap();
    let q = &body["usage"][0];
    assert!(q.get("quantity").is_none());
    assert!(q.get("source").is_none());
    assert_eq!(q["unknown_reason"], "NOT_OBSERVED");
    input.data.billing_json.usage[0].quantity = Some(n(0));
    reject(input.clone(), "usage.value");
    input.data.billing_json.usage[0].quantity = None;
    input.data.usage_status = Some(UsageStatusV22::FinalComplete);
    reject(input, "usage_status");
    let mut raw: Value = serde_json::from_slice(&terminal.encode().unwrap()).unwrap();
    raw["data"]["billing_json"]["usage"][0]["issues"] = json!([{"code":"MISSING_USAGE"}]);
    decode_reject(raw);
}

#[test]
fn v22_provider_total_omits_redundant_accounting_role_and_dimensions_are_unique() {
    let mut input = dispatched();
    let mut total = quantity(TOKEN_INPUT_TOTAL, 0);
    total.purpose = UsagePurpose::ProviderTotal;
    total.accounting_role = None;
    input.data.billing_json.usage.push(total);
    valid(input.clone());
    input
        .data
        .billing_json
        .usage
        .last_mut()
        .unwrap()
        .accounting_role = Some(BillingUsageRoleV22::Detail);
    reject(input, "usage.accounting_role");
    let mut input = dispatched();
    let duplicate = input.data.billing_json.usage[0].clone();
    input.data.billing_json.usage.push(duplicate);
    reject(input, "usage");
}

#[test]
fn v22_tool_is_single_flat_owned_shape_and_references_are_batchable() {
    let terminal = valid(with_tool());
    let refs = terminal.historical_references();
    assert_eq!(refs.primary.model_version_id, Some(id(21)));
    assert_eq!(refs.primary.rate_card_version_id, Some(id(31)));
    assert_eq!(refs.tool.unwrap().model_version_id, Some(id(61)));
    assert_eq!(refs.fx_rate_fact_ids, [id(50)]);
    let b: Value = serde_json::from_str(&terminal.billing_json()).unwrap();
    for forbidden in [
        "components",
        "primary",
        "schema_version",
        "canonical_sha256",
        "currency_code",
    ] {
        assert!(b.get(forbidden).is_none());
    }
    assert!(b["tool"].get("model_version_id").is_none());
    assert_eq!(
        TerminalRecordV22::decode(&terminal.encode().unwrap()).unwrap(),
        terminal
    );
    let mut wrong = with_tool();
    wrong.tool = None;
    reject(wrong, "tool");
    let mut wrong = with_tool();
    wrong.data.billing_json.tool = None;
    reject(wrong, "tool");
    for forbidden in [
        "components",
        "primary",
        "pricing_quantity",
        "schema_version",
    ] {
        let mut raw: Value = serde_json::from_slice(&terminal.encode().unwrap()).unwrap();
        raw["data"]["billing_json"][forbidden] = json!([]);
        decode_reject(raw);
    }
    let mut raw: Value = serde_json::from_slice(&terminal.encode().unwrap()).unwrap();
    raw["data"]["billing_json"]["tool"]["request_charge"] =
        json!({"unit_amount_picos":"1","amount_picos":"1"});
    decode_reject(raw);
}

#[test]
fn v22_historical_reference_objects_reject_serde_positional_array_coercion() {
    let terminal = valid(dispatched());
    let mut raw: Value = serde_json::from_slice(&terminal.encode().unwrap()).unwrap();
    raw["data"]["billing_json"]["schedule"] = json!(["70", false]);
    decode_reject(raw);
    let mut raw: Value = serde_json::from_slice(&terminal.encode().unwrap()).unwrap();
    raw["data"]["detail_json"]["patch"] =
        json!({"version_ids":["70"],"planned_rules":[["70",0]],"result":"APPLIED"});
    decode_reject(raw);
}

#[test]
fn v22_patch_empty_evaluation_differs_from_absence_and_preserves_rule_order() {
    let absent = valid(dispatched());
    assert!(
        serde_json::from_str::<Value>(&absent.detail_json())
            .unwrap()
            .get("patch")
            .is_none()
    );
    let mut input = dispatched();
    let a = PatchRuleReferenceV22 {
        version_id: id(71),
        rule_ordinal: 1,
    };
    let b = PatchRuleReferenceV22 {
        version_id: id(70),
        rule_ordinal: 1,
    };
    let mut p = patch_empty();
    p.version_ids = vec![id(70), id(71)];
    p.planned_rules = Some(vec![a, b]);
    p.result = PatchApplicationResultV22::Applied;
    input.data.detail_json.patch = Some(p);
    let terminal = valid(input.clone());
    let detail: Value = serde_json::from_str(&terminal.detail_json()).unwrap();
    assert_eq!(detail["patch"]["planned_rules"][0]["version_id"], "71");
    assert_eq!(
        terminal.historical_references().patch_version_ids,
        [id(70), id(71)]
    );
    input
        .data
        .detail_json
        .patch
        .as_mut()
        .unwrap()
        .planned_rules
        .as_mut()
        .unwrap()
        .push(a);
    reject(input, "patch.planned_rules");
}

#[test]
fn v22_patch_block_and_application_failure_keep_only_actual_rule_locations() {
    let mut input = unsent();
    selected(&mut input);
    let rule = PatchRuleReferenceV22 {
        version_id: id(70),
        rule_ordinal: 1,
    };
    let mut p = patch_empty();
    p.version_ids = vec![id(70)];
    p.planned_rules = None;
    p.result = PatchApplicationResultV22::NotApplied;
    p.evaluation_issue = Some(PatchEvaluationIssueV22 {
        code: PatchEvaluationIssueCodeV22::InvalidRules,
        rule: Some(rule),
    });
    input.data.detail_json.patch = Some(p);
    valid(input.clone());
    input.data.detail_json.patch.as_mut().unwrap().planned_rules = Some(vec![]);
    reject(input.clone(), "patch.evaluation_issue");
    let p = input.data.detail_json.patch.as_mut().unwrap();
    p.evaluation_issue = None;
    p.planned_rules = Some(vec![rule]);
    p.result = PatchApplicationResultV22::Failed;
    p.failed_rule = Some(rule);
    valid(input.clone());
    input.data.detail_json.patch.as_mut().unwrap().failed_rule = Some(PatchRuleReferenceV22 {
        version_id: id(70),
        rule_ordinal: 2,
    });
    reject(input, "patch.failed_rule");
}

#[test]
fn v22_unapplied_patch_and_unproved_currency_inheritance_cannot_claim_dispatch() {
    let mut input = dispatched();
    let mut p = patch_empty();
    p.version_ids = vec![id(70)];
    p.planned_rules = Some(vec![PatchRuleReferenceV22 {
        version_id: id(70),
        rule_ordinal: 1,
    }]);
    p.result = PatchApplicationResultV22::NotApplied;
    input.data.detail_json.patch = Some(p);
    reject(input, "patch.result");
    let mut input = with_tool();
    input.data.billing_json.rate_card_version_id = None;
    input
        .data
        .billing_json
        .tool
        .as_mut()
        .unwrap()
        .source_currency_code = None;
    reject(input, "tool.source_currency_code");
}

#[test]
fn v22_patch_requires_explicit_versions_and_real_relation_endpoints() {
    let mut input = dispatched();
    input.data.detail_json.patch = Some(patch_empty());
    let mut raw = serde_json::to_value(&input).unwrap();
    raw["data"]["detail_json"]["patch"]
        .as_object_mut()
        .unwrap()
        .remove("version_ids");
    decode_reject(raw);
    let p = input.data.detail_json.patch.as_mut().unwrap();
    p.version_ids = vec![id(70)];
    p.overrides.push(PatchRelationV22 {
        lower: PatchRuleReferenceV22 {
            version_id: id(70),
            rule_ordinal: 1,
        },
        higher: PatchRuleReferenceV22 {
            version_id: id(71),
            rule_ordinal: 1,
        },
    });
    reject(input, "patch.relations");
}

#[test]
fn v22_urls_are_actual_full_redacted_and_never_truncated() {
    let path = format!(
        "https://name:synthetic@provider.example/{}?key=synthetic&other=kept#fragment",
        "p".repeat(8192)
    );
    let url = CapturedUrlV22::capture(&path).unwrap();
    assert!(url.as_str().len() > 8192);
    assert!(!url.as_str().contains("synthetic"));
    assert!(!url.as_str().contains("fragment"));
    assert!(url.as_str().contains("other=kept"));
    assert!(serde_json::from_value::<CapturedUrlV22>(json!(path)).is_err());
    assert!(CapturedUrlV22::capture("unknown").is_err());
    let mut input = dispatched();
    input.data.detail_json.actual_upstream_url = Some(url.clone());
    let terminal = valid(input);
    let detail: Value = serde_json::from_str(&terminal.detail_json()).unwrap();
    assert_eq!(detail["actual_upstream_url"], url.as_str());
    assert!(detail.get("actual_upstream_url_original_bytes").is_none());
    assert_eq!(
        TerminalRecordV22::decode(&terminal.encode().unwrap()).unwrap(),
        terminal
    );
}

#[test]
fn v22_image_identity_and_specification_are_local_and_count_price_is_not_duplicated() {
    let mut input = with_tool();
    let tool = input.data.billing_json.tool.as_mut().unwrap();
    tool.usage[0].price = None;
    tool.images.push(ImageV22 {
        result_id: "final-image".into(),
        result_class: ImageResultClass::Final,
        source: ImageResultSource::StreamEvent,
        downstream_materialized: false,
        spec: Some(ImageSpecV22 {
            dimensions: Some(ImageDimensionsV22 {
                width: 1024,
                height: 1024,
                source: ImageSpecSource::DecodedHeader,
            }),
            resolution: Some(ImageLabelV22 {
                value: "1K".into(),
                source: ImageSpecSource::ContractGuaranteed,
            }),
            quality: None,
        }),
        price: Some(PriceV22 {
            unit_amount_picos: n(6),
            amount_picos: n(6),
        }),
        issues: vec![],
    });
    let terminal = valid(input.clone());
    let b: Value = serde_json::from_str(&terminal.billing_json()).unwrap();
    assert_eq!(b["tool"]["images"][0]["downstream_materialized"], false);
    assert!(
        b["tool"]["images"][0]["spec"]["resolution"]
            .get("namespace")
            .is_none()
    );
    input.data.billing_json.tool.as_mut().unwrap().usage[0].price = Some(PriceV22 {
        unit_amount_picos: n(6),
        amount_picos: n(6),
    });
    reject(input.clone(), "image.price");
    input.data.billing_json.tool.as_mut().unwrap().usage[0].price = None;
    let duplicate = input.data.billing_json.tool.as_ref().unwrap().images[0].clone();
    input
        .data
        .billing_json
        .tool
        .as_mut()
        .unwrap()
        .images
        .push(duplicate);
    reject(input, "image.result_id");
}

#[test]
fn v22_full_old_image_identity_fits_without_namespace_collision_or_truncation() {
    let namespace = "n".repeat(MAX_USAGE_ID_BYTES);
    let native = "i".repeat(MAX_USAGE_ID_BYTES);
    let full = format!("{}:{namespace}{native}", namespace.len());
    assert_eq!(full.len(), MAX_IMAGE_RESULT_ID_V22_BYTES);
    let mut input = with_tool();
    input
        .data
        .billing_json
        .tool
        .as_mut()
        .unwrap()
        .images
        .push(ImageV22 {
            result_id: full.clone(),
            result_class: ImageResultClass::Final,
            source: ImageResultSource::ProviderResponse,
            downstream_materialized: true,
            spec: None,
            price: None,
            issues: vec![],
        });
    let terminal = valid(input);
    assert_eq!(
        TerminalRecordV22::decode(&terminal.encode().unwrap()).unwrap(),
        terminal
    );
    assert_eq!(
        terminal
            .input()
            .data
            .billing_json
            .tool
            .as_ref()
            .unwrap()
            .images[0]
            .result_id,
        full
    );
}

#[test]
fn v22_invalid_spec_shapes_preview_prices_and_unknown_usage_prices_fail() {
    let mut missing_spec = with_tool();
    let tool = missing_spec.data.billing_json.tool.as_mut().unwrap();
    tool.usage[0].price = None;
    tool.images.push(ImageV22 {
        result_id: "missing-spec".into(),
        result_class: ImageResultClass::Final,
        source: ImageResultSource::ProviderResponse,
        downstream_materialized: false,
        spec: None,
        price: Some(PriceV22 {
            unit_amount_picos: n(6),
            amount_picos: n(6),
        }),
        issues: vec![],
    });
    reject(missing_spec, "image.price");
    let mut input = dispatched();
    input.data.billing_json.images.push(ImageV22 {
        result_id: "preview".into(),
        result_class: ImageResultClass::Preview,
        source: ImageResultSource::ProviderResponse,
        downstream_materialized: true,
        spec: Some(ImageSpecV22::default()),
        price: None,
        issues: vec![],
    });
    reject(input.clone(), "image.spec");
    input.data.billing_json.images[0].spec = Some(ImageSpecV22 {
        dimensions: Some(ImageDimensionsV22 {
            width: 0,
            height: 1,
            source: ImageSpecSource::ProviderReported,
        }),
        ..ImageSpecV22::default()
    });
    reject(input.clone(), "image.dimensions");
    input.data.billing_json.images[0].spec = None;
    input.data.billing_json.images[0].price = Some(PriceV22 {
        unit_amount_picos: n(1),
        amount_picos: n(1),
    });
    reject(input, "image.price");
    let mut input = dispatched();
    input.data.usage_status = Some(UsageStatusV22::FinalPartial);
    let q = &mut input.data.billing_json.usage[0];
    q.quantity = None;
    q.source = None;
    q.unknown_reason = Some(UsageUnknownReason::NotObserved);
    q.price = Some(PriceV22 {
        unit_amount_picos: n(1),
        amount_picos: n(0),
    });
    reject(input, "usage.price");
}

#[test]
fn v22_primary_producer_and_final_image_price_cannot_be_reclassified() {
    let mut input = dispatched();
    input.data.detail_json.producer_profile = Some(UsageProducerProfileV2::Embedding);
    reject(input, "producer_profile");
    let mut input = with_tool();
    let q = &mut input.data.billing_json.tool.as_mut().unwrap().usage[0];
    q.purpose = UsagePurpose::Standard;
    reject(input, "usage.price");
    let mut input = dispatched();
    input
        .data
        .billing_json
        .usage
        .push(quantity(IMAGE_OUTPUT_FINAL, 1));
    reject(input, "usage.dimension");
}

#[test]
fn v22_fixed_line_amount_and_known_zero_price_are_verified_without_currency_copies() {
    let mut input = dispatched();
    let q = &mut input.data.billing_json.usage[0];
    q.quantity = Some(n(1));
    q.price = Some(PriceV22 {
        unit_amount_picos: n(500_000),
        amount_picos: n(1),
    });
    valid(input.clone());
    input.data.billing_json.usage[0]
        .price
        .as_mut()
        .unwrap()
        .amount_picos = n(0);
    reject(input, "usage.price");
    let mut input = dispatched();
    input.data.billing_json.request_charge = Some(RequestChargeV22 {
        unit_amount_picos: n(0),
        amount_picos: n(0),
        issues: vec![],
    });
    let terminal = valid(input);
    let b: Value = serde_json::from_str(&terminal.billing_json()).unwrap();
    assert_eq!(b["request_charge"]["amount_picos"], "0");
    assert!(b["request_charge"].get("quantity").is_none());
}

#[test]
fn v22_pricing_context_and_adjustment_hit_flags_cannot_be_invented() {
    let mut input = dispatched();
    input.data.billing_json.billing_profile_version_id = None;
    reject(input, "dispatch");
    let mut input = dispatched();
    input.data.billing_json.pricing_adjustment_id = Some(id(60));
    reject(input, "billing.references");
    let mut input = dispatched();
    input.data.billing_json.pricing_adjustment_id = Some(id(60));
    input.data.billing_json.adjustment_factor_ppm = Some(1_000_000);
    reject(input.clone(), "has_pricing_adjustment");
    input.data.has_pricing_adjustment = true;
    valid(input.clone());
    input.data.billing_json.adjustment_factor_ppm = Some(10_000_001);
    reject(input, "billing.references");
    let mut input = unsent();
    input.data.billing_json.billing_profile_version_id = Some(id(30));
    input.data.billing_json.pricing_at = Some(1000);
    reject(input, "billing.references");
}

#[test]
fn v22_fx_reference_has_one_fact_nonempty_distinct_real_uses_and_scoped_overflow() {
    let input = with_tool();
    valid(input.clone());
    let mut wrong = input.clone();
    wrong.data.billing_json.fx[0].uses.clear();
    reject(wrong, "fx.uses");
    let mut wrong = input.clone();
    wrong.data.billing_json.fx[0]
        .uses
        .push(FxUseV22::ToolToPricing);
    reject(wrong, "fx.uses");
    let mut wrong = input.clone();
    wrong.data.billing_json.fx[0]
        .uses
        .push(FxUseV22::PricingToUsd);
    reject(wrong, "fx.uses");
    let mut wrong = input.clone();
    wrong
        .data
        .billing_json
        .fx
        .push(wrong.data.billing_json.fx[0].clone());
    reject(wrong, "fx");
    let mut wrong = input.clone();
    wrong.data.billing_json.fx[0].issues.push(FxIssueV22 {
        usage: FxUseV22::ToolToWallet,
        code: FxIssueCodeV22::Overflow,
    });
    reject(wrong, "fx.issues");
    // A wallet conversion can fail while pricing/cost and the actual zero
    // debit remain known. Global pricing/USD overflow is handled in task 5.
    let mut good = dispatched();
    good.data.wallet_currency_code = Some(MoneyCurrencyV22::Cny);
    good.data.wallet_settlement_status = WalletSettlementStatusV22::Unsettled;
    good.data.billing_json.fx.push(FxReferenceV22 {
        fx_rate_fact_id: id(50),
        uses: vec![FxUseV22::PrimaryToWallet],
        issues: vec![FxIssueV22 {
            usage: FxUseV22::PrimaryToWallet,
            code: FxIssueCodeV22::Overflow,
        }],
    });
    valid(good);
}

#[test]
fn v22_nested_issues_do_not_repeat_selectors_or_other_locations() {
    let mut input = dispatched();
    let issue = PricingIssueV22 {
        code: PricingIssueCodeV22::MissingPrice,
        selector: None,
        at_dispatch: None,
    };
    input.data.billing_json.usage[0].issues.push(issue.clone());
    valid(input.clone());
    input.data.billing_json.usage[0].issues.push(issue);
    reject(input, "issues");
    let mut input = dispatched();
    input.data.billing_json.issues.push(PricingIssueV22 {
        code: PricingIssueCodeV22::MissingPrice,
        selector: Some(input.data.billing_json.usage[0].dimension()),
        at_dispatch: None,
    });
    reject(input.clone(), "billing.issues");
    input.data.billing_json.issues[0].at_dispatch = Some(DispatchPriceBasisV22 {
        input_total_tokens: Some(n(999)),
        image_spec: None,
    });
    let terminal = valid(input);
    let b: Value = serde_json::from_str(&terminal.billing_json()).unwrap();
    assert_eq!(b["issues"][0]["at_dispatch"]["input_total_tokens"], "999");
}

#[test]
fn v22_artifact_capture_metadata_uses_existing_integrity_and_lifecycle_contract() {
    let mut input = dispatched();
    input.artifacts.push(artifact(input.record.record_id));
    let terminal = valid(input.clone());
    assert_eq!(
        TerminalRecordV22::decode(&terminal.encode().unwrap()).unwrap(),
        terminal
    );
    input.artifacts[0].object_state = ArtifactObjectStateV4::Missing;
    input.artifacts[0].object_state_updated_at = 1020;
    valid(input.clone());
    input.artifacts[0].partial_reason = Some(ArtifactPartialReasonV4::ExecutionInterrupted);
    valid(input.clone());
    input.artifacts.push(input.artifacts[0].clone());
    reject(input, "artifact");
    let mut input = unsent();
    let mut row = artifact(input.record.record_id);
    row.failure_code = Some(ArtifactFailureCodeV4::WriterUnavailable);
    row.storage_backend = None;
    row.stored_size_bytes = None;
    row.content_sha256 = None;
    row.object_sha256 = None;
    row.object_state = ArtifactObjectStateV4::NotCreated;
    input.artifacts.push(row);
    valid(input.clone());
    input.artifacts[0].storage_backend = Some(ArtifactStorageBackendV4::S3);
    reject(input, "artifact");
}

#[test]
fn v22_invalid_dispatch_timing_format_identity_and_status_fail_closed() {
    let mut input = dispatched();
    input.data.record_format_version = 21;
    reject(input, "data");
    let mut input = dispatched();
    input.data.request_record_id = id(123);
    reject(input, "data");
    let mut input = dispatched();
    input.record.model_version_id = None;
    reject(input, "record.identity");
    let mut input = dispatched();
    input.data.first_token_after_ms = Some(11);
    reject(input, "offset");
    let mut input = dispatched();
    input.record.actual_response_mode = ActualResponseMode::NonStreaming;
    reject(input, "first_token_after_ms");
    let mut input = dispatched();
    input.data.usage_status = Some(UsageStatusV22::NonFinal);
    reject(input, "usage_status");
    let mut input = dispatched();
    input.data.pricing_amount_picos = None;
    reject(input, "pricing_status");
}

#[test]
fn v22_bounds_and_duplicate_json_keys_are_enforced() {
    let mut input = dispatched();
    let q = input.data.billing_json.usage[0].clone();
    input.data.billing_json.usage = vec![q; MAX_QUANTITIES_PER_COMPONENT + 1];
    reject(input, "billing.collections");
    let mut input = dispatched();
    input.data.detail_json.patch = Some(PatchV22 {
        version_ids: (1..=5).map(id).collect(),
        ..patch_empty()
    });
    reject(input, "patch.version_ids");
    let input = valid(unsent());
    let encoded = String::from_utf8(input.encode().unwrap()).unwrap();
    let duplicate = encoded.replacen(
        "\"record_format_version\":22",
        "\"record_format_version\":22,\"record_format_version\":22",
        1,
    );
    assert!(TerminalRecordV22::decode(duplicate.as_bytes()).is_err());
    let mut input = unsent();
    input.record.requested_model_name = Some("x".repeat(MAX_TERMINAL_V22_BYTES));
    reject(input, "terminal");
}

#[test]
fn v22_shared_source_enum_encoding_and_four_table_inventory_are_preserved() {
    assert_eq!(
        serde_json::to_string(&UsageQuantitySource::ProviderReported).unwrap(),
        "\"PROVIDER_REPORTED\""
    );
    assert_eq!(
        serde_json::to_string(&ImageSpecSource::RequestDeclared).unwrap(),
        "\"REQUEST_DECLARED\""
    );
    let tables = FIELD_CONTRACTS_V22
        .iter()
        .map(|c| c.table)
        .collect::<BTreeSet<_>>();
    assert_eq!(tables.len(), 4);
}

#[test]
fn v22_patch_reference_keeps_the_existing_one_based_immutable_rule_range() {
    for ordinal in [1, crate::payload::MAX_REQUEST_PATCH_RULES as u16] {
        let mut input = dispatched();
        let mut patch = patch_empty();
        patch.version_ids = vec![id(70)];
        patch.planned_rules = Some(vec![PatchRuleReferenceV22 {
            version_id: id(70),
            rule_ordinal: ordinal,
        }]);
        patch.result = PatchApplicationResultV22::Applied;
        input.data.detail_json.patch = Some(patch);
        valid(input);
    }
    for ordinal in [0, crate::payload::MAX_REQUEST_PATCH_RULES as u16 + 1] {
        let mut input = dispatched();
        let mut patch = patch_empty();
        patch.version_ids = vec![id(70)];
        patch.planned_rules = Some(vec![PatchRuleReferenceV22 {
            version_id: id(70),
            rule_ordinal: ordinal,
        }]);
        patch.result = PatchApplicationResultV22::Applied;
        input.data.detail_json.patch = Some(patch);
        reject(input, "patch.planned_rules");
    }
}

#[test]
fn native_payload_budget_counts_spare_allocations_even_when_canonical_json_is_unchanged() {
    let small = valid(unsent());
    let mut input = unsent();
    input.data.billing_json.usage = Vec::with_capacity(16_384);
    let allocated = valid(input);
    assert_eq!(allocated.encode().unwrap(), small.encode().unwrap());
    assert_eq!(
        allocated.canonical_size_bytes(),
        small.canonical_size_bytes()
    );
    assert!(
        allocated.owned_size_bytes().unwrap() > small.owned_size_bytes().unwrap() + 1024 * 1024
    );
}

#[test]
fn artifact_native_capture_preserves_facts_without_manifest_copies() {
    let request = unsent().record.request_id;
    let complete = ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
        request_id: request.clone(),
        artifact_kind: ArtifactKindV4::DownstreamRequest,
        content_type: ArtifactContentTypeV4::Binary,
        content_encoding: ArtifactContentEncodingV4::Other,
        original_size_bytes: 2,
        stored_size_bytes: 20,
        content_sha256: "a".repeat(64),
        object_sha256: "b".repeat(64),
        storage_backend: ArtifactStorageBackendV4::S3,
        object_key: ArtifactObjectKeyV1::for_request(&request, ArtifactKindV4::DownstreamRequest),
        captured_at: 1000,
    })
    .unwrap();
    let row = RequestArtifactV22::from_capture(id(4), &request, &complete).unwrap();
    assert_eq!(row.capture_outcome(), ArtifactCaptureOutcomeV4::Complete);
    assert_eq!(row.content_encoding, ArtifactContentEncodingV4::Other);
    assert_eq!(row.original_size_bytes.unwrap().get(), 2);
    let encoded = serde_json::to_value(&row).unwrap();
    assert_eq!(encoded.as_object().unwrap().len(), 14);
    for name in [
        "object_key",
        "capture_outcome",
        "manifest_payload",
        "manifest_sha256",
        "last_verified_at",
    ] {
        assert!(encoded.get(name).is_none());
    }
    let other = RequestRecordId::parse("00000000-0000-0000-0000-000000000002").unwrap();
    assert!(RequestArtifactV22::from_capture(id(4), &other, &complete).is_err());
    let failed = ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
        request_id: request.clone(),
        artifact_kind: ArtifactKindV4::UpstreamResponse,
        failure_code: ArtifactFailureCodeV4::WriterUnavailable,
        content_type: ArtifactContentTypeV4::Unknown,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: Some(0),
        captured_at: 1000,
    })
    .unwrap();
    let mut row = RequestArtifactV22::from_capture(id(4), &request, &failed).unwrap();
    assert_eq!(row.capture_outcome(), ArtifactCaptureOutcomeV4::Failed);
    assert!(row.storage_backend.is_none());
    row.partial_reason = Some(ArtifactPartialReasonV4::Timeout);
    assert!(row.validate_for_request(&request).is_err());
}
