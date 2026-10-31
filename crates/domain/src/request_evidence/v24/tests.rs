use super::*;
use crate::{enums::*, request_evidence::v22::*, usage::v2::*};
use serde_json::{Value, json};

fn n(value: i64) -> NonnegativeV22 {
    NonnegativeV22::try_new(value).unwrap()
}
fn id(value: i64) -> FactIdV22 {
    FactIdV22::try_new(value).unwrap()
}
pub(super) fn unsent() -> TerminalRecordInputV24 {
    serde_json::from_value(json!({
        "record": {"record_id":"1","request_id":"00000000-0000-0000-0000-000000000001","user_id":"2","api_key_id":"3","api_key_credential_id":"4","operation":"CONVERSATION","downstream_protocol":"OPENAI","status":"ERROR","visibility":"not_visible","error_code":"invalid_request_error","upstream_outcome":"NOT_DISPATCHED","actual_response_mode":"NOT_FORMED","received_at":1000,"persisted_at":1010,"total_duration_ms":10,"request_source":"STANDARD"},
        "data": {"request_record_id":"1","record_format_version":24,"primary_usage_flags":0,
            "primary_token_lower_bound":"0","primary_input_tokens":"0","primary_output_tokens":"0",
            "primary_uncached_input_tokens":"0","primary_cache_read_input_tokens":"0","primary_cache_write_input_tokens":"0","primary_input_images":"0","primary_output_images":"0",
            "primary_amount_picos":"0","primary_wallet_amount_picos":"0","primary_usd_amount_picos":"0",
            "primary_pricing_status":"NOT_BILLABLE","primary_cost_status":"NOT_BILLABLE","primary_wallet_settlement_status":"NOT_REQUIRED",
            "accounting_flags":0,"pricing_flags":0,"detail_json":{"terminal_stage":"PRE_DISPATCH"},"billing_json":{},"request_transform_status":"NOT_EXECUTED","response_transform_status":"NOT_EXECUTED"},
        "tools":[],"artifacts":[]
    })).unwrap()
}
pub(super) fn dispatched() -> TerminalRecordInputV24 {
    let mut input = unsent();
    let r = &mut input.record;
    r.model_id = Some(id(20));
    r.model_version_id = Some(id(21));
    r.provider_id = Some(id(10));
    r.provider_version_id = Some(id(11));
    r.provider_credential_id = Some(id(12));
    r.api_id = Some(crate::channel::ChannelApiId::ChatCompletions);
    r.upstream_request_sent_after_ms = Some(0);
    r.upstream_outcome = UpstreamOutcome::Failed;
    r.actual_response_mode = ActualResponseMode::Streaming;
    let d = &mut input.data;
    d.primary_usage_flags = UsageFlagsV24::default()
        .with_status(Some(UsageStatusV22::FinalPartial))
        .with_request_status(Some(UsageStatusV22::FinalPartial));
    d.primary_pricing_status = PricingStatusV22::PartiallyRated;
    d.primary_cost_status = PricingStatusV22::PartiallyRated;
    d.detail_json.terminal_stage = TerminalStageV22::Upstream;
    d.detail_json.upstream_request_sent_at = Some(1000);
    d.detail_json.actual_upstream_method = Some("POST".into());
    d.detail_json.actual_upstream_url =
        Some(CapturedUrlV22::capture("https://example.invalid/chat").unwrap());
    d.detail_json.producer_profile = Some(UsageProducerProfileV2::OpenAiConversation);
    d.detail_json.request_contract = Some(crate::channel::ApiRequestContractId::ChatCompletions);
    d.detail_json.rules_version = Some(6);
    d.billing_json.pricing_at = Some(1000);
    d.billing_json.billing_profile_version_id = Some(id(30));
    input
}
pub(super) fn tool(ordinal: u32) -> RequestRecordToolV24 {
    serde_json::from_value(json!({
        "request_record_id":"1","tool_ordinal":ordinal,"tool_kind":"IMAGE_MODEL","model_version_id":"40",
        "call_count":"0","usage_flags":2,"token_lower_bound":"0","input_tokens":"0","output_tokens":"0",
        "uncached_input_tokens":"0","cache_read_input_tokens":"0","cache_write_input_tokens":"0","input_images":"0","output_images":"0",
        "amount_picos":"0","wallet_amount_picos":"0","usd_amount_picos":"0",
        "pricing_status":"UNRATED","cost_status":"UNRATED","wallet_settlement_status":"UNSETTLED",
        "accounting_flags":0,"pricing_flags":0,"detail_json":{},"billing_json":{}
    })).unwrap()
}

#[test]
fn exact_ordinary_layout_keeps_root_entities_and_owner_only_columns() {
    let input = unsent();
    let root = serde_json::to_value(&input.record).unwrap();
    let data = serde_json::to_value(&input.data).unwrap();
    let tool = serde_json::to_value(tool(0)).unwrap();
    assert_eq!(root.as_object().unwrap().len(), 30);
    assert_eq!(data.as_object().unwrap().len(), 28);
    assert_eq!(tool.as_object().unwrap().len(), 26);
    for name in ["logical_model_id", "model_id", "provider_id"] {
        assert!(root.get(name).is_some());
    }
    let fields = "request_record_id record_format_version first_response_body_after_ms first_token_after_ms primary_usage_flags primary_token_lower_bound primary_input_tokens primary_output_tokens primary_uncached_input_tokens primary_cache_read_input_tokens primary_cache_write_input_tokens primary_input_images primary_output_images primary_pricing_currency_code wallet_currency_code primary_amount_picos primary_wallet_amount_picos primary_usd_amount_picos primary_pricing_status primary_cost_status primary_wallet_settlement_status accounting_flags pricing_flags request_transform_status response_transform_status detail_json billing_json diagnostic_json";
    assert_eq!(
        data.as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>(),
        fields.split_whitespace().collect()
    );
    let fields = "request_record_id tool_ordinal tool_kind model_version_id upstream_reported_model call_count usage_flags token_lower_bound input_tokens output_tokens uncached_input_tokens cache_read_input_tokens cache_write_input_tokens input_images output_images pricing_currency_code amount_picos wallet_amount_picos usd_amount_picos pricing_status cost_status wallet_settlement_status accounting_flags pricing_flags detail_json billing_json";
    assert_eq!(
        tool.as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>(),
        fields.split_whitespace().collect()
    );
}

#[test]
fn zero_one_many_tools_and_search_without_model_are_closed_and_roundtrip() {
    for count in [0, 1, 3, 513] {
        let mut input = dispatched();
        input.tools = (0..count).rev().map(tool).collect();
        if let Some(tool) = input.tools.first_mut() {
            tool.tool_kind = ToolKindV24::Search;
            tool.model_version_id = None;
        }
        let terminal = TerminalRecordV24::try_new(input).unwrap();
        assert_eq!(terminal.input().tools.len(), count as usize);
        assert!(
            terminal
                .input()
                .tools
                .windows(2)
                .all(|w| w[0].tool_ordinal < w[1].tool_ordinal)
        );
        assert_eq!(
            TerminalRecordV24::decode(&terminal.encode().unwrap()).unwrap(),
            terminal
        );
        assert_eq!(
            terminal.canonical_size_bytes(),
            terminal.encode().unwrap().len()
        );
    }
    for kind in [ToolKindV24::ImageModel, ToolKindV24::AdvisorModel] {
        let mut input = dispatched();
        let mut tool = tool(0);
        tool.tool_kind = kind;
        tool.model_version_id = None;
        input.tools.push(tool);
        assert_eq!(
            TerminalRecordV24::try_new(input).unwrap_err().field,
            "tool.model_version_id"
        );
    }
    let mut input = dispatched();
    input.tools = vec![tool(1), tool(1)];
    assert!(TerminalRecordV24::try_new(input).is_err());
    for mutate in [
        |t: &mut RequestRecordToolV24| t.request_record_id = id(2),
        |t: &mut RequestRecordToolV24| t.tool_ordinal = u32::MAX,
        |t: &mut RequestRecordToolV24| t.call_count = n(1),
    ] {
        let mut input = dispatched();
        let mut t = tool(0);
        mutate(&mut t);
        input.tools.push(t);
        assert!(TerminalRecordV24::try_new(input).is_err());
    }
}

#[test]
fn saved_money_survives_missing_or_inconsistent_quantity_and_line_price() {
    let mut input = dispatched();
    input.data.primary_pricing_currency_code = Some(MoneyCurrencyV22::Usd);
    input.data.wallet_currency_code = Some(MoneyCurrencyV22::Cny);
    input.data.primary_amount_picos = n(77);
    input.data.primary_usd_amount_picos = n(77);
    input.data.primary_wallet_amount_picos = n(101);
    input.data.accounting_flags = AccountingFlagsV24::try_new(7).unwrap();
    input.data.primary_wallet_settlement_status = WalletSettlementStatusV22::PartiallySettled;
    input.data.billing_json.rate_card_version_id = Some(id(31));
    let q: UsageV22 = serde_json::from_value(json!({"measure":"TOKEN","direction":"OUTPUT","modality":"TEXT","cache_kind":"NOT_APPLICABLE","purpose":"STANDARD","accounting_role":"CHARGEABLE","quantity":"2","source":"PROVIDER_REPORTED","price":{"unit_amount_picos":"1","amount_picos":"77"}})).unwrap();
    input.data.billing_json.usage.push(q);
    let terminal = TerminalRecordV24::try_new(input.clone()).unwrap();
    assert_eq!(terminal.cost_debit_picos(), Some(-101));
    input.data.billing_json.usage[0].quantity = None;
    input.data.billing_json.usage[0].source = None;
    input.data.billing_json.usage[0].unknown_reason = Some(UsageUnknownReason::NotObserved);
    let missing = TerminalRecordV24::try_new(input).unwrap();
    assert_eq!(missing.input().data.money(), terminal.input().data.money());
    assert_eq!(missing.input().data.primary_token_lower_bound, n(0));
    assert_eq!(
        TerminalRecordV24::decode(&missing.encode().unwrap()).unwrap(),
        missing
    );
}

#[test]
fn participation_flags_allow_w0_u_positive_and_w_positive_u0_but_reject_fictitious_debits() {
    for (p, w, u, bits) in [(1, 0, 1, 2), (1, 1, 0, 6), (0, 0, 0, 0), (1, 0, 1, 1)] {
        OwnerMoneyV24 {
            pricing_currency: Some(MoneyCurrencyV22::Usd),
            wallet_currency: Some(MoneyCurrencyV22::Cny),
            amount_picos: n(p),
            wallet_amount_picos: n(w),
            usd_amount_picos: n(u),
            accounting_flags: AccountingFlagsV24::try_new(bits).unwrap(),
        }
        .validate()
        .unwrap();
    }
    for (w, bits) in [(0, 4), (1, 0), (1, 2), (1, 4)] {
        assert!(
            AccountingFlagsV24::try_new(bits)
                .unwrap()
                .validate_wallet(w)
                .is_err()
        );
    }
    for bits in [8, 16, u32::MAX] {
        assert!(AccountingFlagsV24::try_new(bits).is_err());
        assert!(PricingFlagsV24::try_new(bits).is_err());
    }
    assert!(!PricingFlagsV24::try_new(4).unwrap().has_issue());
    assert!(PricingFlagsV24::try_new(5).unwrap().has_issue());
    assert!(UsageFlagsV24::try_new(1 << 20).is_err());
    assert!(
        UsageFlagsV24::try_new(UsageFlagsV24::CALL_COUNT_KNOWN)
            .unwrap()
            .validate_location(false)
            .is_err()
    );
    assert!(
        UsageFlagsV24::default()
            .with_request_status(Some(UsageStatusV22::FinalPartial))
            .validate_location(true)
            .is_err()
    );
}

#[test]
fn debit_sum_includes_every_tool_and_rejects_request_ledger_overflow() {
    let mut input = dispatched();
    input.data.wallet_currency_code = Some(MoneyCurrencyV22::Usd);
    input.tools = vec![tool(0), tool(1)];
    for t in &mut input.tools {
        t.pricing_currency_code = Some(MoneyCurrencyV22::Usd);
        t.accounting_flags = AccountingFlagsV24::try_new(6).unwrap();
        t.wallet_amount_picos = n(1);
    }
    assert_eq!(
        TerminalRecordV24::try_new(input.clone())
            .unwrap()
            .cost_debit_picos(),
        Some(-2)
    );
    input.tools[0].wallet_amount_picos = n(i64::MAX);
    assert_eq!(
        TerminalRecordV24::try_new(input).unwrap_err().field,
        "wallet"
    );
}

#[test]
fn only_v24_closed_objects_are_accepted_and_historical_diagnostic_absence_is_explicit() {
    let input = unsent();
    for mutate in [
        |v: &mut Value| v["data"]["record_format_version"] = json!(23),
        |v: &mut Value| v["tool"] = Value::Null,
        |v: &mut Value| v["data"]["billing_json"]["tool"] = json!({}),
        |v: &mut Value| v["data"]["billing_json"] = json!([]),
        |v: &mut Value| v["data"]["primary_amount_picos"] = json!(2),
        |v: &mut Value| v["data"]["primary_amount_picos"] = json!("-1"),
        |v: &mut Value| v["data"]["primary_amount_picos"] = json!("01"),
    ] {
        let mut value = serde_json::to_value(&input).unwrap();
        mutate(&mut value);
        assert!(TerminalRecordV24::decode(&serde_json::to_vec(&value).unwrap()).is_err());
    }
    assert!(TerminalRecordV24::decode(br#"{"tools":[],"tools":[]}"#).is_err());
    let mut historical = input;
    historical.data.diagnostic_json = Some(DiagnosticV24::historical_not_collected());
    let terminal = TerminalRecordV24::try_new(historical).unwrap();
    assert!(
        terminal
            .diagnostic_json()
            .unwrap()
            .contains("HISTORICAL_NOT_COLLECTED")
    );
    assert_eq!(
        TerminalRecordV24::decode(&terminal.encode().unwrap()).unwrap(),
        terminal
    );
}

#[test]
fn tool_capacity_and_historical_references_are_part_of_the_single_terminal() {
    let mut input = dispatched();
    let mut tools = Vec::with_capacity(64);
    let mut t = tool(7);
    let mut name = String::with_capacity(8192);
    name.push_str("observed model");
    let name_capacity = name.capacity();
    t.upstream_reported_model = Some(name);
    t.billing_json.billing_profile_version_id = Some(id(41));
    tools.push(t);
    let tool_capacity = tools.capacity() * std::mem::size_of::<RequestRecordToolV24>();
    input.tools = tools;
    let terminal = TerminalRecordV24::try_new(input).unwrap();
    assert!(
        terminal.owned_size_bytes().unwrap()
            >= std::mem::size_of::<TerminalRecordV24>() + name_capacity + tool_capacity
    );
    let references = terminal.historical_references();
    assert_eq!(references.primary.model_version_id, Some(id(21)));
    assert_eq!(references.tools.len(), 1);
    assert_eq!(references.tools[0].tool_ordinal, 7);
    assert_eq!(references.tools[0].owner.model_version_id, Some(id(40)));
    assert_eq!(
        references.tools[0].owner.billing_profile_version_id,
        Some(id(41))
    );
}
