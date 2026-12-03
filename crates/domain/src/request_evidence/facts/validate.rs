use super::*;
use crate::{
    enums::{ActualResponseMode, RequestRecordStatus, UpstreamOutcome},
    request_evidence::RequestRecordId,
};
use std::collections::BTreeSet;

fn safe(field: &'static str, value: i64) -> Result<(), EvidenceError> {
    if !(0..=crate::request_evidence::facts::MAX_SAFE_INTEGER).contains(&value) {
        return Err(invalid(field, "expected nonnegative safe integer"));
    }
    Ok(())
}
pub(super) fn terminal(input: &TerminalRecordInput) -> Result<(), EvidenceError> {
    let r = &input.record;
    let d = &input.data;
    let detail = &d.detail_json;
    let b = &d.billing_json;
    RequestRecordId::parse(r.request_id.as_str())
        .map_err(|_| invalid("request_id", "invalid UUID"))?;
    if d.request_record_id != r.record_id {
        return Err(invalid("data", "record identity mismatch"));
    }
    if matches!(r.owner()?, RequestFactOwner::DiagnosticActor { .. }) {
        let has_wallet = |flags: AccountingFlags, amount: Nonnegative, status| {
            flags.contains(AccountingFlags::WALLET_REQUIRED)
                || flags.contains(AccountingFlags::WALLET_USD_INCLUDED)
                || amount.get() != 0
                || status != WalletSettlementStatus::NotRequired
        };
        if d.wallet_currency_code.is_some()
            || has_wallet(
                d.accounting_flags,
                d.primary_wallet_amount_picos,
                d.primary_wallet_settlement_status,
            )
            || input.tools.iter().any(|tool| {
                has_wallet(
                    tool.accounting_flags,
                    tool.wallet_amount_picos,
                    tool.wallet_settlement_status,
                )
            })
        {
            return Err(invalid(
                "record.identity",
                "diagnostic actor cannot carry wallet facts",
            ));
        }
    }
    if r.logical_model_id.is_some() != r.logical_model_version_id.is_some()
        || r.model_id.is_some() != r.model_version_id.is_some()
        || r.provider_id.is_some() != r.provider_version_id.is_some()
        || (r.model_id.is_some() || r.provider_credential_id.is_some() || r.api_id.is_some())
            && r.provider_id.is_none()
    {
        return Err(invalid(
            "record.identity",
            "incomplete historical ownership shape",
        ));
    }
    for value in [
        &r.client_request_id,
        &r.requested_model_name,
        &r.upstream_reported_model,
    ]
    .into_iter()
    .flatten()
    {
        if value.len() > MAX_TERMINAL_BYTES {
            return Err(invalid(
                "record.text",
                "observed value exceeds buffer limit",
            ));
        }
    }
    if let Some(suffix) = &r.resolved_patch_suffix {
        crate::request_patch::validate_request_patch_suffix(suffix)
            .map_err(|_| invalid("resolved_patch_suffix", "invalid captured suffix"))?;
        if r.requested_model_name.is_none() {
            return Err(invalid("resolved_patch_suffix", "missing calling name"));
        }
    }
    for (field, value) in [
        ("received_at", r.received_at),
        ("persisted_at", r.persisted_at),
        ("duration", r.total_duration_ms),
    ] {
        safe(field, value)?;
    }
    for value in [
        r.upstream_http_status,
        detail.downstream_http_status,
        detail.error_http_status,
    ]
    .into_iter()
    .flatten()
    {
        if !(100..=599).contains(&value) {
            return Err(invalid("http_status", "outside HTTP status range"));
        }
    }
    for value in [
        r.upstream_request_sent_after_ms,
        d.first_response_body_after_ms,
        d.first_token_after_ms,
        detail.upstream_response_headers_after_ms,
        detail.upstream_first_body_chunk_after_ms,
        detail.max_upstream_response_idle_ms,
    ]
    .into_iter()
    .flatten()
    {
        safe("offset", value)?;
        if value > r.total_duration_ms {
            return Err(invalid("offset", "after terminal duration"));
        }
    }
    if let Some(value) = detail.upstream_request_sent_at {
        safe("upstream_request_sent_at", value)?;
    }
    if let Some(value) = b.pricing_at {
        safe("pricing_at", value)?;
    }
    crate::request_evidence::facts::body_validation::validate_detail(detail)?;
    crate::request_evidence::facts::body_validation::validate_patch(detail.patch.as_ref())?;
    b.validate()?;
    d.usage().validate(false)?;
    d.money().validate()?;
    if let Some(diagnostic) = &d.diagnostic_json {
        let mut normalized = diagnostic.clone();
        normalized.normalize()?;
        if normalized != *diagnostic {
            return Err(invalid("diagnostic", "events are not normalized"));
        }
    }
    let sent = r.upstream_request_sent_after_ms.is_some();
    if sent != detail.upstream_request_sent_at.is_some()
        || sent && r.upstream_outcome == UpstreamOutcome::NotDispatched
        || !sent && r.upstream_outcome == UpstreamOutcome::Succeeded
    {
        return Err(invalid("dispatch", "actual send markers disagree"));
    }
    if let Some(offset) = r.upstream_request_sent_after_ms {
        if r.model_id.is_none()
            || r.provider_credential_id.is_none()
            || r.api_id.is_none()
            || b.pricing_at.is_none()
            || b.billing_profile_version_id.is_none()
            || d.primary_usage_flags.status().is_none()
            || d.primary_usage_flags.request_status().is_none()
            || detail.producer_profile.is_none()
            || detail.actual_upstream_method.is_none()
            || detail.actual_upstream_url.is_none()
            || detail.request_contract.is_none()
        {
            return Err(invalid("dispatch", "missing frozen dispatch context"));
        }
        for observation in [
            d.first_token_after_ms,
            detail.upstream_response_headers_after_ms,
            detail.upstream_first_body_chunk_after_ms,
        ]
        .into_iter()
        .flatten()
        {
            if observation < offset {
                return Err(invalid("offset", "upstream observation before send"));
            }
        }
    } else if d.primary_usage_flags.bits() != 0
        || !input.tools.is_empty()
        || d.first_token_after_ms.is_some()
        || detail.upstream_response_headers_after_ms.is_some()
        || detail.upstream_first_body_chunk_after_ms.is_some()
        || detail.max_upstream_response_idle_ms.is_some()
        || r.upstream_http_status.is_some()
        || !b.usage.is_empty()
        || !b.images.is_empty()
        || b.request_charge.is_some()
        || d.primary_amount_picos.get() != 0
        || d.primary_usd_amount_picos.get() != 0
        || d.primary_wallet_amount_picos.get() != 0
    {
        return Err(invalid(
            "dispatch",
            "unsent request cannot claim usage, execution or money",
        ));
    }
    if d.first_token_after_ms.is_some() && r.actual_response_mode != ActualResponseMode::Streaming {
        return Err(invalid(
            "first_token_after_ms",
            "only actual streaming observations",
        ));
    }
    if r.status == RequestRecordStatus::Success
        && d.primary_usage_flags.request_status() == Some(UsageStatus::NonFinal)
    {
        return Err(invalid(
            "usage_flags",
            "successful request cannot claim nonfinal request usage",
        ));
    }
    let mut ordinals = BTreeSet::new();
    let mut wallet_sum = d.primary_wallet_amount_picos.get();
    for tool in &input.tools {
        if tool.request_record_id != r.record_id
            || tool.tool_ordinal > i32::MAX as u32
            || !ordinals.insert(tool.tool_ordinal)
        {
            return Err(invalid(
                "tool",
                "invalid parent, ordinal or duplicate ordinal",
            ));
        }
        if tool.tool_kind != ToolKind::Search && tool.model_version_id.is_none() {
            return Err(invalid(
                "tool.model_version_id",
                "model tool requires historical model version",
            ));
        }
        if tool
            .upstream_reported_model
            .as_ref()
            .is_some_and(|s| s.len() > MAX_TERMINAL_BYTES)
        {
            return Err(invalid(
                "tool.upstream_reported_model",
                "observed value exceeds buffer limit",
            ));
        }
        tool.usage().validate(true)?;
        if !tool.usage_flags.contains(UsageFlags::CALL_COUNT_KNOWN) && tool.call_count.get() != 0 {
            return Err(invalid(
                "tool.call_count",
                "unknown call count must store zero",
            ));
        }
        tool.money(d.wallet_currency_code).validate()?;
        tool.billing_json.validate()?;
        wallet_sum = wallet_sum
            .checked_add(tool.wallet_amount_picos.get())
            .ok_or_else(|| invalid("wallet", "request debit exceeds ledger i64"))?;
    }
    validate_fx(input, &ordinals)?;
    let mut artifacts = BTreeSet::new();
    for artifact in &input.artifacts {
        if artifact.request_record_id != r.record_id
            || !artifacts.insert(artifact.artifact_kind.as_str())
        {
            return Err(invalid("artifact", "duplicate kind or wrong parent"));
        }
        artifact.validate_for_request(&r.request_id)?;
    }
    Ok(())
}

fn validate_fx(input: &TerminalRecordInput, ordinals: &BTreeSet<u32>) -> Result<(), EvidenceError> {
    let b = &input.data.billing_json;
    if b.fx.len() > 1 || !b.fx.is_empty() && b.pricing_at.is_none() {
        return Err(invalid(
            "fx",
            "one frozen request FX fact and pricing time required",
        ));
    }
    for reference in &b.fx {
        let uses = reference.uses.iter().copied().collect::<BTreeSet<_>>();
        if uses.is_empty() || uses.len() != reference.uses.len() {
            return Err(invalid("fx.uses", "nonempty unique owner uses required"));
        }
        for usage in &uses {
            if usage
                .tool_ordinal
                .is_some_and(|ordinal| !ordinals.contains(&ordinal))
            {
                return Err(invalid("fx.uses", "unknown tool ordinal"));
            }
        }
        let mut issues = BTreeSet::new();
        for issue in &reference.issues {
            let usage = FxOwnerUse {
                tool_ordinal: issue.tool_ordinal,
                usage: issue.usage,
            };
            if !uses.contains(&usage) || !issues.insert(usage) {
                return Err(invalid("fx.issues", "issue needs a unique recorded use"));
            }
        }
    }
    Ok(())
}
