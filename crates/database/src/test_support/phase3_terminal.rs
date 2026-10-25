//! Current30 synthetic calculator fixtures; never adapts saved historical requests.
pub use super::phase2_terminal::{seed, seed_tool, seed_with_pricing, sensitive};
use crate::{terminal_v22::TerminalRequestInputV22, terminal_v23::TerminalRequestInputV23};
use cyder_domain::{cost::accounting::AccountingMode, request_evidence::v23::*};

pub fn input(
    record: i64,
    mode: AccountingMode,
    adjustment: Option<(i64, u32)>,
) -> TerminalRequestInputV23 {
    extend_calculator_fixture(
        super::phase2_terminal::input(record, mode, adjustment),
        RequestSourceV23::Standard,
        TransformStatusV23::Unknown,
        TransformStatusV23::Unknown,
        None,
    )
}
pub fn input_with_output(
    record: i64,
    mode: AccountingMode,
    adjustment: Option<(i64, u32)>,
    output: u64,
) -> TerminalRequestInputV23 {
    extend_calculator_fixture(
        super::phase2_terminal::input_with_output(record, mode, adjustment, output),
        RequestSourceV23::Standard,
        TransformStatusV23::Unknown,
        TransformStatusV23::Unknown,
        None,
    )
}
pub fn input_with_tool(record: i64) -> TerminalRequestInputV23 {
    extend_calculator_fixture(
        super::phase2_terminal::input_with_tool(record),
        RequestSourceV23::Standard,
        TransformStatusV23::Unknown,
        TransformStatusV23::Unknown,
        None,
    )
}

/// Only shared synthetic calculator inputs are reused. New source and observed
/// statuses are explicit fixture facts; retired diagnostic context is discarded.
pub fn extend_calculator_fixture(
    value: TerminalRequestInputV22,
    source: RequestSourceV23,
    request: TransformStatusV23,
    response: TransformStatusV23,
    diagnostic: Option<DiagnosticV23>,
) -> TerminalRequestInputV23 {
    let mut graph = serde_json::to_value(value.terminal.input()).unwrap();
    graph["record"]["request_source"] = serde_json::to_value(source).unwrap();
    let sent = graph["data"]
        .as_object_mut()
        .unwrap()
        .remove("upstream_request_sent_after_ms")
        .unwrap();
    graph["record"]["upstream_request_sent_after_ms"] = sent;
    graph["data"]["record_format_version"] = serde_json::json!(23);
    graph["data"]["request_transform_status"] = serde_json::to_value(request).unwrap();
    graph["data"]["response_transform_status"] = serde_json::to_value(response).unwrap();
    graph["data"]["diagnostic_json"] = serde_json::to_value(diagnostic).unwrap();
    TerminalRequestInputV23::new(
        TerminalRecordV23::try_new(serde_json::from_value(graph).unwrap()).unwrap(),
        value.usage,
        value.pricing,
        value.sensitive,
    )
}

use cyder_domain::{cost::rating::v22::*, request_evidence::v22::*, usage::v22::*};
fn amount(n: Option<i64>) -> Option<NonnegativeV22> {
    n.map(|n| NonnegativeV22::try_new(n).unwrap())
}
pub fn rated_input(
    mut graph: TerminalRecordInputV23,
    usage: NormalizedRequestUsageV22,
    context: Option<FrozenRequestPricingV22>,
) -> TerminalRequestInputV23 {
    let r = rate_request_v22(usage.clone(), context.as_ref()).unwrap();
    let d = &mut graph.data;
    d.usage_status = r.usage_summary.usage_status;
    d.known_token_lower_bound = r.usage_summary.known_token_lower_bound;
    d.known_input_tokens = r.usage_summary.known_input_tokens;
    d.known_cache_read_input_tokens = r.usage_summary.known_cache_read_input_tokens;
    d.known_output_tokens = r.usage_summary.known_output_tokens;
    d.known_input_images = r.usage_summary.known_input_images;
    d.known_output_images = r.usage_summary.known_output_images;
    d.primary_output_tokens = r.usage_summary.primary_output_tokens;
    d.pricing_currency_code = r.money.pricing_currency_code;
    d.wallet_currency_code = r.money.wallet_currency_code;
    d.pricing_amount_picos = amount(r.money.pricing_amount_picos);
    d.cost_amount_picos = amount(r.money.cost_amount_picos);
    d.wallet_amount_picos = amount(Some(r.money.wallet_amount_picos)).unwrap();
    d.pricing_usd_amount_picos = amount(r.money.pricing_usd_amount_picos);
    d.cost_usd_amount_picos = amount(r.money.cost_usd_amount_picos);
    d.wallet_usd_amount_picos = amount(r.money.wallet_usd_amount_picos);
    d.pricing_status = r.money.pricing_status;
    d.cost_status = r.money.cost_status;
    d.wallet_settlement_status = r.money.wallet_settlement_status;
    d.has_pricing_adjustment = r.money.has_pricing_adjustment;
    d.primary_pricing_issue_flags = r.money.primary_pricing_issue_flags;
    d.billing_json = r.billing;
    graph.tool = r.tool.map(|t| RequestRecordToolV22 {
        request_record_id: graph.record.record_id,
        tool_model_version_id: t.tool_model_version_id,
        tool_pricing_usd_amount_picos: amount(t.tool_pricing_usd_amount_picos),
        tool_cost_usd_amount_picos: amount(t.tool_cost_usd_amount_picos),
        tool_wallet_usd_amount_picos: amount(t.tool_wallet_usd_amount_picos),
        primary_pricing_status: t.primary_pricing_status,
        tool_pricing_status: t.tool_pricing_status,
        primary_cost_status: t.primary_cost_status,
        tool_cost_status: t.tool_cost_status,
        primary_wallet_settlement_status: t.primary_wallet_settlement_status,
        tool_wallet_settlement_status: t.tool_wallet_settlement_status,
        tool_pricing_issue_flags: t.tool_pricing_issue_flags,
    });
    TerminalRequestInputV23::new(
        TerminalRecordV23::try_new(graph).unwrap(),
        usage,
        context.map(Box::new),
        None,
    )
}
