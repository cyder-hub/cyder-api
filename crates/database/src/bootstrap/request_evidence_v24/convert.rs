use super::{source::SourceRow, *};
use cyder_domain::{
    canonical::{CanonicalJsonCodec, MAX_CANONICAL_JSON_DEPTH},
    request_evidence::{v22::*, v23::*, v24::*},
    usage::v24::summarize_owner_usage_v24,
};
use serde::de::DeserializeOwned;

fn invalid(id: i64, field: &'static str) -> MigrationError {
    error(MigrationCode::InvalidSource, Some(id), field)
}
fn n(id: i64, value: i64) -> Result<NonnegativeV22> {
    NonnegativeV22::try_new(value).map_err(|_| invalid(id, "nonnegative i64"))
}
fn enum_value<T: DeserializeOwned>(id: i64, value: &str) -> Result<T> {
    serde_json::from_value(serde_json::Value::String(value.to_owned()))
        .map_err(|_| invalid(id, "closed enum"))
}
fn parse<T: DeserializeOwned>(id: i64, json: &str, field: &'static str) -> Result<T> {
    let codec = CanonicalJsonCodec::try_new(MAX_TERMINAL_V24_BYTES, MAX_CANONICAL_JSON_DEPTH)
        .expect("fixed migration limits");
    let value: serde_json::Value = codec
        .decode(json.as_bytes())
        .map_err(|_| invalid(id, field))?;
    fn objects(value: &serde_json::Value, field: Option<&str>) -> bool {
        match value {
            serde_json::Value::Array(values) => {
                matches!(
                    field,
                    Some(
                        "usage"
                            | "images"
                            | "issues"
                            | "fx"
                            | "uses"
                            | "version_ids"
                            | "planned_rules"
                            | "overrides"
                            | "conflicts"
                            | "events"
                    )
                ) && values.iter().all(|v| objects(v, None))
            }
            serde_json::Value::Object(values) => {
                values.iter().all(|(key, v)| objects(v, Some(key)))
            }
            _ => true,
        }
    }
    if !value.is_object() || !objects(&value, None) {
        return Err(invalid(id, field));
    }
    serde_json::from_value(value).map_err(|_| invalid(id, field))
}
fn fx_use(value: FxUseV22) -> FxUseV24 {
    match value {
        FxUseV22::PricingToUsd => FxUseV24::PricingToUsd,
        FxUseV22::PrimaryToWallet => FxUseV24::PrimaryToWallet,
        FxUseV22::WalletToUsd => FxUseV24::WalletToUsd,
        FxUseV22::ToolToPricing => FxUseV24::ToolToPricing,
        FxUseV22::ToolToWallet => FxUseV24::ToolToWallet,
    }
}
fn reason(value: DiagnosticUnavailableReasonV23) -> DiagnosticUnavailableReasonV24 {
    match value {
        DiagnosticUnavailableReasonV23::CollectionFailed => {
            DiagnosticUnavailableReasonV24::CollectionFailed
        }
        DiagnosticUnavailableReasonV23::ObservationFailed => {
            DiagnosticUnavailableReasonV24::ObservationFailed
        }
        DiagnosticUnavailableReasonV23::EncodingFailed => {
            DiagnosticUnavailableReasonV24::EncodingFailed
        }
    }
}

pub(super) fn convert(row: SourceRow) -> Result<TerminalRecordV24> {
    let id = row.source_record_id;
    if row.request_record_id != id || !matches!(row.record_format_version, 22 | 23) {
        return Err(invalid(id, "source identity/format"));
    }
    let record: RequestRecordV24 = parse(id, &row.root_json, "root structure")?;
    let old: BillingV22 = parse(id, &row.billing_json, "billing structure")?;
    let detail: DetailV22 = parse(id, &row.detail_json, "detail structure")?;
    let status: Option<UsageStatusV22> = row
        .usage_status
        .as_deref()
        .map(|s| enum_value(id, s))
        .transpose()?;
    let pricing_status: PricingStatusV22 = enum_value(id, &row.pricing_status)?;
    let cost_status: PricingStatusV22 = enum_value(id, &row.cost_status)?;
    let wallet_status: WalletSettlementStatusV22 = enum_value(id, &row.wallet_settlement_status)?;
    let p = row.pricing_amount_picos.unwrap_or(0);
    let u = row.pricing_usd_amount_picos.unwrap_or(0);
    let w = row.wallet_amount_picos;
    let cost = cost_status != PricingStatusV22::NotBillable;
    let wallet_required = wallet_status != WalletSettlementStatusV22::NotRequired;
    for (field, actual, expected) in [
        (
            "cost original",
            row.cost_amount_picos.unwrap_or(0),
            if cost { p } else { 0 },
        ),
        (
            "cost USD",
            row.cost_usd_amount_picos.unwrap_or(0),
            if cost { u } else { 0 },
        ),
        (
            "wallet USD",
            row.wallet_usd_amount_picos.unwrap_or(0),
            if w > 0 { u } else { 0 },
        ),
    ] {
        if actual != expected {
            return Err(error(MigrationCode::FinancialMismatch, Some(id), field));
        }
    }
    let flags = AccountingFlagsV24::try_new(
        u32::from(cost) | u32::from(wallet_required) * 2 | u32::from(w > 0) * 4,
    )
    .map_err(|_| invalid(id, "accounting flags"))?;
    let mut usage = summarize_owner_usage_v24(&old.usage, status)
        .map_err(|_| invalid(id, "usage structure/range"))?;
    let mut bits = usage.flags.bits();
    // These retained ordinary totals are authoritative; category leaves come from saved usage.
    for (index, value) in [
        (0, row.known_token_lower_bound),
        (1, row.known_input_tokens),
        (2, row.known_output_tokens),
        (6, row.known_input_images),
        (7, row.known_output_images),
    ] {
        bits &= !UsageFlagsV24::known_bit(index);
        usage.values[index] = n(id, value.unwrap_or(0))?;
        if value.is_some() {
            bits |= UsageFlagsV24::known_bit(index);
        }
    }
    if let Some(value) = row.known_cache_read_input_tokens {
        usage.values[4] = n(id, value)?;
        bits |= UsageFlagsV24::known_bit(4) | UsageFlagsV24::CATEGORY_READ;
    }
    if row.known_input_tokens.is_some() {
        bits |= UsageFlagsV24::INPUT_APPLICABLE;
    }
    bits &= !(UsageFlagsV24::CACHE_PAIR_COMPLETE | UsageFlagsV24::SPEED_OUTPUT_COMPLETE);
    if row
        .known_input_tokens
        .zip(row.known_cache_read_input_tokens)
        .is_some_and(|(input, read)| read <= input)
    {
        bits |= UsageFlagsV24::CACHE_PAIR_COMPLETE;
    }
    if let Some(output) = row.primary_output_tokens {
        if Some(output) != row.known_output_tokens
            || status.is_none()
            || status == Some(UsageStatusV22::NonFinal)
        {
            return Err(invalid(id, "primary output eligibility"));
        }
        bits |= UsageFlagsV24::SPEED_OUTPUT_COMPLETE;
    }
    let usage_flags = UsageFlagsV24::try_new(bits)
        .map_err(|_| invalid(id, "usage flags"))?
        .with_request_status(status);
    let diagnostic = if row.record_format_version == 22 {
        Some(DiagnosticV24::historical_not_collected())
    } else {
        row.diagnostic_json
            .as_ref()
            .map(|body| {
                let diagnostic: DiagnosticV23 = parse(id, body, "diagnostic structure")?;
                Ok::<_, MigrationError>(DiagnosticV24 {
                    request: DiagnosticSideV24 {
                        events: diagnostic.request.events,
                        unavailable_reason: diagnostic.request.unavailable_reason.map(reason),
                    },
                    response: DiagnosticSideV24 {
                        events: diagnostic.response.events,
                        unavailable_reason: diagnostic.response.unavailable_reason.map(reason),
                    },
                })
            })
            .transpose()?
    };
    let fx = old
        .fx
        .into_iter()
        .map(|reference| FxReferenceV24 {
            fx_rate_fact_id: reference.fx_rate_fact_id,
            uses: reference
                .uses
                .into_iter()
                .map(|usage| FxOwnerUseV24 {
                    tool_ordinal: None,
                    usage: fx_use(usage),
                })
                .collect(),
            issues: reference
                .issues
                .into_iter()
                .map(|issue| FxIssueV24 {
                    tool_ordinal: None,
                    usage: fx_use(issue.usage),
                    code: FxIssueCodeV24::Overflow,
                })
                .collect(),
        })
        .collect();
    let billing = BillingV24 {
        pricing_at: old.pricing_at,
        billing_profile_version_id: old.billing_profile_version_id,
        rate_card_version_id: old.rate_card_version_id,
        schedule: old.schedule,
        pricing_adjustment_id: old.pricing_adjustment_id,
        adjustment_factor_ppm: old.adjustment_factor_ppm,
        usage: old.usage,
        images: old.images,
        issues: old.issues,
        request_charge: old.request_charge,
        fx,
    };
    let data = RequestRecordDataV24 {
        request_record_id: FactIdV22::try_new(id).map_err(|_| invalid(id, "record id"))?,
        record_format_version: 24,
        first_response_body_after_ms: row.first_response_body_after_ms,
        first_token_after_ms: row.first_token_after_ms,
        primary_usage_flags: usage_flags,
        primary_token_lower_bound: usage.values[0],
        primary_input_tokens: usage.values[1],
        primary_output_tokens: usage.values[2],
        primary_uncached_input_tokens: usage.values[3],
        primary_cache_read_input_tokens: usage.values[4],
        primary_cache_write_input_tokens: usage.values[5],
        primary_input_images: usage.values[6],
        primary_output_images: usage.values[7],
        primary_pricing_currency_code: row
            .pricing_currency_code
            .as_deref()
            .map(|s| enum_value(id, s))
            .transpose()?,
        wallet_currency_code: row
            .wallet_currency_code
            .as_deref()
            .map(|s| enum_value(id, s))
            .transpose()?,
        primary_amount_picos: n(id, p)?,
        primary_wallet_amount_picos: n(id, w)?,
        primary_usd_amount_picos: n(id, u)?,
        primary_pricing_status: pricing_status,
        primary_cost_status: cost_status,
        primary_wallet_settlement_status: wallet_status,
        accounting_flags: flags,
        pricing_flags: PricingFlagsV24::try_new(
            u32::try_from(row.primary_pricing_issue_flags)
                .map_err(|_| invalid(id, "pricing flags"))?
                | if row.has_pricing_adjustment { 4 } else { 0 },
        )
        .map_err(|_| invalid(id, "pricing flags"))?,
        request_transform_status: enum_value(id, &row.request_transform_status)?,
        response_transform_status: enum_value(id, &row.response_transform_status)?,
        detail_json: detail,
        billing_json: billing,
        diagnostic_json: diagnostic,
    };
    TerminalRecordV24::try_new(TerminalRecordInputV24 {
        record,
        data,
        tools: vec![],
        artifacts: vec![],
    })
    .map_err(|e| invalid(id, e.field))
}
