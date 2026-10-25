//! First-write validation compares recomputed values, never a terminal hash.
use super::*;
use crate::request_evidence::{terminal_core::TerminalCore, v23::TerminalRecordV23};

impl RatedRequestV22 {
    pub fn verify_terminal(&self, terminal: &TerminalRecordV22) -> Result<(), PricingV22Error> {
        self.verify_terminal_core(&TerminalCore::from(terminal.input()))
    }

    fn verify_terminal_core(&self, input: &TerminalCore<'_>) -> Result<(), PricingV22Error> {
        let data = &input.data;
        let usage = &self.usage_summary;
        let money = &self.money;
        let amount = |value: Option<NonnegativeV22>| value.map(NonnegativeV22::get);
        if data.billing_json != &self.billing
            || (
                data.usage_status,
                data.known_token_lower_bound,
                data.known_input_tokens,
                data.known_cache_read_input_tokens,
                data.known_output_tokens,
                data.known_input_images,
                data.known_output_images,
                data.primary_output_tokens,
            ) != (
                usage.usage_status,
                usage.known_token_lower_bound,
                usage.known_input_tokens,
                usage.known_cache_read_input_tokens,
                usage.known_output_tokens,
                usage.known_input_images,
                usage.known_output_images,
                usage.primary_output_tokens,
            )
            || (
                data.pricing_currency_code,
                data.wallet_currency_code,
                amount(data.pricing_amount_picos),
                amount(data.cost_amount_picos),
                data.wallet_amount_picos.get(),
                amount(data.pricing_usd_amount_picos),
                amount(data.cost_usd_amount_picos),
                amount(data.wallet_usd_amount_picos),
            ) != (
                money.pricing_currency_code,
                money.wallet_currency_code,
                money.pricing_amount_picos,
                money.cost_amount_picos,
                money.wallet_amount_picos,
                money.pricing_usd_amount_picos,
                money.cost_usd_amount_picos,
                money.wallet_usd_amount_picos,
            )
            || (
                data.pricing_status,
                data.cost_status,
                data.wallet_settlement_status,
                data.has_pricing_adjustment,
                data.primary_pricing_issue_flags,
            ) != (
                money.pricing_status,
                money.cost_status,
                money.wallet_settlement_status,
                money.has_pricing_adjustment,
                money.primary_pricing_issue_flags,
            )
        {
            return Err(PricingV22Error::InvalidContext(
                "terminal differs from recomputed usage/pricing",
            ));
        }
        match (&self.tool, &input.tool) {
            (None, None) => Ok(()),
            (Some(expected), Some(actual))
                if (
                    actual.tool_model_version_id,
                    amount(actual.tool_pricing_usd_amount_picos),
                    amount(actual.tool_cost_usd_amount_picos),
                    amount(actual.tool_wallet_usd_amount_picos),
                ) == (
                    expected.tool_model_version_id,
                    expected.tool_pricing_usd_amount_picos,
                    expected.tool_cost_usd_amount_picos,
                    expected.tool_wallet_usd_amount_picos,
                ) && (
                    actual.primary_pricing_status,
                    actual.tool_pricing_status,
                    actual.primary_cost_status,
                    actual.tool_cost_status,
                    actual.primary_wallet_settlement_status,
                    actual.tool_wallet_settlement_status,
                    actual.tool_pricing_issue_flags,
                ) == (
                    expected.primary_pricing_status,
                    expected.tool_pricing_status,
                    expected.primary_cost_status,
                    expected.tool_cost_status,
                    expected.primary_wallet_settlement_status,
                    expected.tool_wallet_settlement_status,
                    expected.tool_pricing_issue_flags,
                ) =>
            {
                Ok(())
            }
            _ => Err(PricingV22Error::InvalidContext(
                "terminal differs from recomputed tool contribution",
            )),
        }
    }
}

/// Validates one initial submission. Retry identity is checked by the Store
/// before this work, so an already committed request returns its original result.
pub fn verify_terminal_pricing_v22(
    terminal: &TerminalRecordV22,
    usage: NormalizedRequestUsageV22,
    context: Option<&FrozenRequestPricingV22>,
) -> Result<RatedRequestV22, PricingV22Error> {
    verify_terminal_pricing(&TerminalCore::from(terminal.input()), usage, context)
}

pub fn verify_terminal_pricing_v23(
    terminal: &TerminalRecordV23,
    usage: NormalizedRequestUsageV22,
    context: Option<&FrozenRequestPricingV22>,
) -> Result<RatedRequestV22, PricingV22Error> {
    verify_terminal_pricing(&TerminalCore::from(terminal.input()), usage, context)
}

fn verify_terminal_pricing(
    input: &TerminalCore<'_>,
    usage: NormalizedRequestUsageV22,
    context: Option<&FrozenRequestPricingV22>,
) -> Result<RatedRequestV22, PricingV22Error> {
    if input.data.upstream_request_sent_after_ms.is_some() != context.is_some()
        || context.is_some_and(|context| {
            input.record.model_version_id != Some(context.primary.0.model_version_id)
                || input.data.billing_json.pricing_at != Some(context.pricing_at)
        })
    {
        return Err(PricingV22Error::InvalidContext(
            "terminal dispatch/model context differs",
        ));
    }
    let rated = rate_request_v22(usage, context)?;
    rated.verify_terminal_core(input)?;
    Ok(rated)
}
