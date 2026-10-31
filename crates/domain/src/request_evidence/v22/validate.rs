use super::{invalid, *};
use crate::{
    enums::{ActualResponseMode, RequestOperation, RequestRecordStatus, UpstreamOutcome},
    request_evidence::*,
    usage::v2::*,
};
use std::collections::BTreeSet;

fn safe(field: &'static str, value: i64) -> Result<(), EvidenceV22Error> {
    if !(0..=MAX_SAFE_INTEGER_V22).contains(&value) {
        return Err(invalid(field, "expected nonnegative safe integer"));
    }
    Ok(())
}
fn text(field: &'static str, value: &str, limit: usize) -> Result<(), EvidenceV22Error> {
    if value.trim().is_empty() || value.len() > limit || value.chars().any(char::is_control) {
        return Err(invalid(field, "expected bounded observed text"));
    }
    Ok(())
}
fn status(
    field: &'static str,
    status: PricingStatusV22,
    amount: Option<NonnegativeV22>,
) -> Result<(), EvidenceV22Error> {
    let valid = match status {
        PricingStatusV22::Rated | PricingStatusV22::PartiallyRated => amount.is_some(),
        PricingStatusV22::NotBillable => amount.is_some_and(|a| a.get() == 0),
        PricingStatusV22::Unrated | PricingStatusV22::RatingFailed => amount.is_none(),
    };
    if !valid {
        return Err(invalid(field, "state and known amount disagree"));
    }
    Ok(())
}

pub(super) fn terminal(input: &TerminalRecordInputV22) -> Result<(), EvidenceV22Error> {
    if input.data.record_format_version != RECORD_FORMAT_VERSION_V22 {
        return Err(invalid("data", "record identity/format mismatch"));
    }
    terminal_core(&input.into())
}

pub(crate) fn terminal_core(
    input: &super::super::terminal_core::TerminalCore<'_>,
) -> Result<(), EvidenceV22Error> {
    let r = &input.record;
    let d = &input.data;
    let b = &d.billing_json;
    let detail = &d.detail_json;
    RequestRecordId::parse(r.request_id.as_str())
        .map_err(|_| invalid("request_id", "invalid UUID"))?;
    if d.request_record_id != r.record_id {
        return Err(invalid("data", "record identity/format mismatch"));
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
    for (name, value, limit) in [
        (
            "client_request_id",
            &r.client_request_id,
            MAX_TERMINAL_V22_BYTES,
        ),
        (
            "requested_model_name",
            &r.requested_model_name,
            MAX_TERMINAL_V22_BYTES,
        ),
        (
            "upstream_reported_model",
            &r.upstream_reported_model,
            MAX_TERMINAL_V22_BYTES,
        ),
    ] {
        if let Some(s) = value {
            // Acquired calling names are raw facts, including an invalid empty
            // name that caused a parse rejection. Absence alone means NULL.
            if s.len() > limit {
                return Err(invalid(name, "observed value exceeds buffer limit"));
            }
        }
    }
    if let Some(s) = &r.resolved_patch_suffix {
        crate::request_patch::validate_request_patch_suffix(s)
            .map_err(|_| invalid("resolved_patch_suffix", "invalid captured suffix"))?;
        if r.requested_model_name.is_none() {
            return Err(invalid("resolved_patch_suffix", "no observed calling name"));
        }
    }
    for (field, value) in [
        ("received_at", r.received_at),
        ("persisted_at", r.persisted_at),
        ("total_duration_ms", r.total_duration_ms),
    ] {
        safe(field, value)?;
    }
    // Monotonic duration and wall-clock timestamps deliberately are not equated.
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
        d.upstream_request_sent_after_ms,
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
    let sent = d.upstream_request_sent_after_ms.is_some();
    if (sent && r.upstream_outcome == UpstreamOutcome::NotDispatched)
        || (!sent && r.upstream_outcome == UpstreamOutcome::Succeeded)
        || sent != detail.upstream_request_sent_at.is_some()
    {
        return Err(invalid("dispatch", "actual send markers disagree"));
    }
    if let Some(s) = d.upstream_request_sent_after_ms {
        if r.model_id.is_none()
            || r.provider_credential_id.is_none()
            || r.api_id.is_none()
            || b.pricing_at.is_none()
            || b.billing_profile_version_id.is_none()
            || d.usage_status.is_none()
            || d.known_token_lower_bound.is_none()
            || detail.producer_profile.is_none()
            || detail.actual_upstream_method.is_none()
            || detail.actual_upstream_url.is_none()
            || detail.request_contract.is_none()
            || detail.rules_version.is_none()
        {
            return Err(invalid(
                "dispatch",
                "missing actual frozen dispatch/usage context",
            ));
        }
        for offset in [
            d.first_token_after_ms,
            detail.upstream_response_headers_after_ms,
            detail.upstream_first_body_chunk_after_ms,
        ]
        .into_iter()
        .flatten()
        {
            if offset < s {
                return Err(invalid("offset", "upstream observation before send"));
            }
        }
    } else {
        if [
            d.known_token_lower_bound,
            d.known_input_tokens,
            d.known_cache_read_input_tokens,
            d.known_output_tokens,
            d.known_input_images,
            d.known_output_images,
            d.primary_output_tokens,
        ]
        .iter()
        .any(Option::is_some)
            || d.usage_status.is_some()
            || d.first_token_after_ms.is_some()
            || detail.upstream_response_headers_after_ms.is_some()
            || detail.upstream_first_body_chunk_after_ms.is_some()
            || detail.max_upstream_response_idle_ms.is_some()
            || r.upstream_http_status.is_some()
            || !b.usage.is_empty()
            || !b.images.is_empty()
            || b.request_charge.is_some()
            || b.tool.is_some()
            || d.wallet_amount_picos.get() != 0
        {
            return Err(invalid(
                "dispatch",
                "unsent request cannot claim usage, tool execution or debit",
            ));
        }
    }
    if d.first_token_after_ms.is_some() && r.actual_response_mode != ActualResponseMode::Streaming {
        return Err(invalid(
            "first_token_after_ms",
            "only actual streaming token observations",
        ));
    }
    if r.status == RequestRecordStatus::Success && d.usage_status == Some(UsageStatusV22::NonFinal)
    {
        return Err(invalid(
            "usage_status",
            "successful terminal cannot claim non-final usage",
        ));
    }
    if d.primary_pricing_issue_flags > 3 {
        return Err(invalid("primary_pricing_issue_flags", "outside 0..3"));
    }
    status("pricing_status", d.pricing_status, d.pricing_amount_picos)?;
    status("cost_status", d.cost_status, d.cost_amount_picos)?;
    for (amount, usd) in [
        (d.pricing_amount_picos, d.pricing_usd_amount_picos),
        (d.cost_amount_picos, d.cost_usd_amount_picos),
    ] {
        if amount.is_some() != usd.is_some() {
            return Err(invalid(
                "amount",
                "original currency and USD availability disagree",
            ));
        }
        if amount.is_some_and(|a| a.get() > 0) && d.pricing_currency_code.is_none() {
            return Err(invalid(
                "pricing_currency_code",
                "positive amount needs its frozen currency",
            ));
        }
    }
    if d.wallet_settlement_status == WalletSettlementStatusV22::NotRequired
        && d.wallet_amount_picos.get() != 0
    {
        return Err(invalid(
            "wallet",
            "not-required request cannot claim a debit",
        ));
    }
    if d.wallet_settlement_status != WalletSettlementStatusV22::NotRequired
        && d.wallet_currency_code.is_none()
    {
        return Err(invalid(
            "wallet",
            "settlement needs actual User wallet currency",
        ));
    }
    validate_detail(detail)?;
    if let Some(profile) = detail.producer_profile {
        let scene = match r.operation {
            RequestOperation::Conversation => crate::model::BillingScene::Conversation,
            RequestOperation::ImageGeneration => crate::model::BillingScene::ImageGeneration,
            RequestOperation::ImageEdit => crate::model::BillingScene::ImageEdit,
            RequestOperation::Embedding => crate::model::BillingScene::Embedding,
            RequestOperation::Rerank => crate::model::BillingScene::Rerank,
            RequestOperation::CountTokens => crate::model::BillingScene::CountTokens,
        };
        if !profile.supports_scene(scene) {
            return Err(invalid(
                "producer_profile",
                "profile does not belong to actual primary operation",
            ));
        }
        for usage in &b.usage {
            let key = UsageQuantityKey {
                measure: usage.measure,
                direction: usage.direction,
                modality: usage.modality,
                cache: usage.cache_kind,
                purpose: usage.purpose,
                scope: UsageObservationScope::Component,
            };
            if !profile.supports_quantity(key) {
                return Err(invalid(
                    "usage.dimension",
                    "quantity is outside the actual producer contract",
                ));
            }
        }
    }
    validate_patch(detail.patch.as_ref())?;
    if sent
        && detail.patch.as_ref().is_some_and(|p| {
            !matches!(
                p.result,
                PatchApplicationResultV22::Applied | PatchApplicationResultV22::NotNeeded
            )
        })
    {
        return Err(invalid(
            "patch.result",
            "request cannot be sent with a failed/unapplied Patch plan",
        ));
    }
    if detail
        .patch
        .as_ref()
        .is_some_and(|p| !p.version_ids.is_empty())
        && r.provider_id.is_none()
    {
        return Err(invalid(
            "patch",
            "historical Patch needs selected Provider scope",
        ));
    }
    validate_billing_body(b)?;
    if b.billing_profile_version_id.is_some()
        && (r.model_version_id.is_none() || b.pricing_at.is_none())
    {
        return Err(invalid(
            "billing.references",
            "frozen primary profile needs actual model and pricing time",
        ));
    }
    if b.rate_card_version_id.is_some() && d.pricing_currency_code.is_none() {
        return Err(invalid(
            "billing.references",
            "selected primary price needs its known currency",
        ));
    }
    if b.request_charge.is_some() && b.rate_card_version_id.is_none() {
        return Err(invalid(
            "request_charge",
            "missing selected historical price",
        ));
    }
    if input.tool.is_some() != b.tool.is_some() {
        return Err(invalid("tool", "ordinary row and billing tool must agree"));
    }
    if let Some((row, tool)) = input.tool.as_ref().zip(b.tool.as_ref()) {
        if row.request_record_id != r.record_id
            || row.tool_pricing_issue_flags > 3
            || !sent
            || r.operation != RequestOperation::Conversation
        {
            return Err(invalid(
                "tool",
                "invalid execution identity/operation/flags",
            ));
        }
        if tool.billing_profile_version_id.is_none() {
            return Err(invalid(
                "tool",
                "missing actual hosted-tool billing profile",
            ));
        }
        if tool.rate_card_version_id.is_some()
            && tool.source_currency_code.is_none()
            && (b.rate_card_version_id.is_none() || d.pricing_currency_code.is_none())
        {
            return Err(invalid(
                "tool.source_currency_code",
                "selected tool price cannot inherit an unknown/unselected primary currency",
            ));
        }
        if tool.source_currency_code == d.pricing_currency_code
            && tool.source_currency_code.is_some()
            && tool.rate_card_version_id.is_some()
            && b.rate_card_version_id.is_some()
        {
            return Err(invalid(
                "tool.source_currency_code",
                "same-currency ready pricing inherits the request currency",
            ));
        }
        if tool
            .wallet_amount_picos
            .is_some_and(|a| a.get() > d.wallet_amount_picos.get())
        {
            return Err(invalid(
                "tool.wallet_amount_picos",
                "share exceeds actual request debit",
            ));
        }
        for (share, total, not_applicable) in [
            (
                row.tool_pricing_usd_amount_picos,
                d.pricing_usd_amount_picos,
                row.tool_pricing_status == PricingStatusV22::NotBillable,
            ),
            (
                row.tool_cost_usd_amount_picos,
                d.cost_usd_amount_picos,
                row.tool_cost_status == PricingStatusV22::NotBillable,
            ),
            (
                row.tool_wallet_usd_amount_picos,
                d.wallet_usd_amount_picos,
                row.tool_wallet_settlement_status == WalletSettlementStatusV22::NotRequired,
            ),
        ] {
            if share.is_some_and(|s| match total {
                Some(t) => s.get() > t.get(),
                None => s.get() != 0 || !not_applicable,
            }) {
                return Err(invalid(
                    "tool.amount",
                    "USD share exceeds known request total",
                ));
            }
        }
    }
    if d.has_pricing_adjustment
        != (b.pricing_adjustment_id.is_some()
            || b.tool
                .as_ref()
                .is_some_and(|t| t.pricing_adjustment_id.is_some()))
    {
        return Err(invalid(
            "has_pricing_adjustment",
            "must reflect actual frozen rule hits",
        ));
    }
    let unknown = b
        .usage
        .iter()
        .chain(b.tool.iter().flat_map(|t| &t.usage))
        .any(|q| q.unknown_reason.is_some());
    if unknown && d.usage_status == Some(UsageStatusV22::FinalComplete) {
        return Err(invalid(
            "usage_status",
            "complete final usage cannot contain unknown quantities",
        ));
    }
    validate_fx(input)?;
    if input.artifacts.len() > 4 {
        return Err(invalid("artifacts", "at most four kinds"));
    }
    let mut kinds = BTreeSet::new();
    for row in input.artifacts.iter() {
        if row.request_record_id != r.record_id || !kinds.insert(row.artifact_kind.as_str()) {
            return Err(invalid("artifact", "duplicate kind or wrong request"));
        }
        validate_artifact(row, &r.request_id)?;
    }
    Ok(())
}

pub(crate) fn validate_detail(detail: &DetailV22) -> Result<(), EvidenceV22Error> {
    if let Some(ip) = &detail.client_ip {
        ip.parse::<std::net::IpAddr>()
            .map_err(|_| invalid("client_ip", "invalid captured IP"))?;
    }
    if let Some(summary) = &detail.error_summary {
        text(
            "error_summary",
            summary,
            super::super::normalization::ERROR_SUMMARY_MAX_BYTES,
        )?;
    }
    if let Some(bytes) = detail.error_summary_original_bytes {
        if detail
            .error_summary
            .as_ref()
            .is_none_or(|s| bytes.get() <= s.len() as i64)
        {
            return Err(invalid(
                "error_summary_original_bytes",
                "only actual truncation has original byte count",
            ));
        }
    }
    if let Some(method) = &detail.actual_upstream_method {
        http::Method::from_bytes(method.as_bytes())
            .map_err(|_| invalid("actual_upstream_method", "invalid HTTP method"))?;
        if method != &method.to_ascii_uppercase() {
            return Err(invalid(
                "actual_upstream_method",
                "expected actual uppercase method",
            ));
        }
    }
    if detail
        .actual_upstream_url
        .as_ref()
        .is_some_and(|u| !u.is_absolute())
    {
        return Err(invalid(
            "actual_upstream_url",
            "upstream URL must be absolute",
        ));
    }
    if detail.rules_version.is_some_and(|v| v == 0) {
        return Err(invalid("rules_version", "invalid selected rules version"));
    }
    Ok(())
}

pub(crate) fn validate_patch(patch: Option<&PatchV22>) -> Result<(), EvidenceV22Error> {
    let Some(p) = patch else { return Ok(()) };
    if p.version_ids.len() > MAX_PATCH_VERSIONS_V22 {
        return Err(invalid(
            "patch.version_ids",
            "more than four captured versions",
        ));
    }
    let versions = p.version_ids.iter().copied().collect::<BTreeSet<_>>();
    if versions.len() != p.version_ids.len() || versions.len() > MAX_PATCH_VERSIONS_V22 {
        return Err(invalid(
            "patch.version_ids",
            "duplicate or more than four captured versions",
        ));
    }
    let valid_rule = |r: &PatchRuleReferenceV22| {
        versions.contains(&r.version_id)
            && (1..=crate::payload::MAX_REQUEST_PATCH_RULES).contains(&usize::from(r.rule_ordinal))
    };
    let planned = p.planned_rules.as_deref().unwrap_or_default();
    if planned.len() > MAX_PATCH_RULES_V22 {
        return Err(invalid(
            "patch.planned_rules",
            "rule collection exceeds existing four-layer bound",
        ));
    }
    let plan = planned.iter().copied().collect::<BTreeSet<_>>();
    if plan.len() != planned.len()
        || plan.len() > MAX_PATCH_RULES_V22
        || planned.iter().any(|r| !valid_rule(r))
    {
        return Err(invalid(
            "patch.planned_rules",
            "duplicate, unowned or out-of-bound rule",
        ));
    }
    let mut relations = BTreeSet::new();
    for (kind, list) in [(0, &p.overrides), (1, &p.conflicts)] {
        if list.len() > MAX_PATCH_RELATIONS_V22 {
            return Err(invalid(
                "patch.relations",
                "collection exceeds possible bounded rule graph",
            ));
        }
        for relation in list {
            if !valid_rule(&relation.lower)
                || !valid_rule(&relation.higher)
                || relation.lower == relation.higher
                || !relations.insert((kind, relation.lower, relation.higher))
            {
                return Err(invalid(
                    "patch.relations",
                    "invalid or duplicate rule relationship",
                ));
            }
        }
    }
    if let Some(issue) = &p.evaluation_issue {
        if p.result != PatchApplicationResultV22::NotApplied
            || p.planned_rules.is_some()
            || p.failed_rule.is_some()
            || issue.rule.as_ref().is_some_and(|r| !valid_rule(r))
        {
            return Err(invalid(
                "patch.evaluation_issue",
                "blocked evaluation cannot expose executable plan",
            ));
        }
    } else {
        if p.planned_rules.is_none()
            || !p.conflicts.is_empty()
            || (planned.is_empty() != (p.result == PatchApplicationResultV22::NotNeeded))
        {
            return Err(invalid(
                "patch.result",
                "passed evaluation needs explicit empty/nonempty plan",
            ));
        }
        if p.failed_rule.is_some() && p.result != PatchApplicationResultV22::Failed
            || p.failed_rule.as_ref().is_some_and(|r| !plan.contains(r))
        {
            return Err(invalid(
                "patch.failed_rule",
                "only an actual failed planned rule can be located",
            ));
        }
    }
    Ok(())
}

pub(crate) struct Owner<'a> {
    pub profile: Option<FactIdV22>,
    pub card: Option<FactIdV22>,
    pub schedule: Option<&'a ScheduleReferenceV22>,
    pub adjustment: Option<FactIdV22>,
    pub factor: Option<u32>,
    pub usage: &'a [UsageV22],
    pub images: &'a [ImageV22],
    pub issues: &'a [PricingIssueV22],
    pub charge: Option<&'a RequestChargeV22>,
}
impl<'a> Owner<'a> {
    fn primary(b: &'a BillingV22) -> Self {
        Self {
            profile: b.billing_profile_version_id,
            card: b.rate_card_version_id,
            schedule: b.schedule.as_ref(),
            adjustment: b.pricing_adjustment_id,
            factor: b.adjustment_factor_ppm,
            usage: &b.usage,
            images: &b.images,
            issues: &b.issues,
            charge: b.request_charge.as_ref(),
        }
    }
    fn tool(b: &'a ToolBillingV22) -> Self {
        Self {
            profile: b.billing_profile_version_id,
            card: b.rate_card_version_id,
            schedule: b.schedule.as_ref(),
            adjustment: b.pricing_adjustment_id,
            factor: b.adjustment_factor_ppm,
            usage: &b.usage,
            images: &b.images,
            issues: &b.issues,
            charge: None,
        }
    }
}
fn dimension(d: UsageDimensionV22) -> Result<(), EvidenceV22Error> {
    UsageQuantityKey {
        measure: d.measure,
        direction: d.direction,
        modality: d.modality,
        cache: d.cache_kind,
        purpose: d.purpose,
        scope: UsageObservationScope::Component,
    }
    .validate()
    .map_err(|_| {
        invalid(
            "usage.dimension",
            "invalid measure/direction/cache/purpose combination",
        )
    })
}
pub(super) fn validate_billing_body(billing: &BillingV22) -> Result<(), EvidenceV22Error> {
    validate_owner(&Owner::primary(billing))?;
    if let Some(charge) = &billing.request_charge {
        if billing.rate_card_version_id.is_none() || charge.unit_amount_picos != charge.amount_picos
        {
            return Err(invalid(
                "request_charge",
                "selected per-request price and quantity one are required",
            ));
        }
        validate_issues(&charge.issues, true)?;
    }
    if let Some(tool) = &billing.tool {
        validate_owner(&Owner::tool(tool))?;
    }
    Ok(())
}

fn validate_owner(owner: &Owner<'_>) -> Result<(), EvidenceV22Error> {
    validate_owner_values(owner, true)
}

/// Shared shape checks without re-rating saved prices or requiring retained usage.
pub(crate) fn validate_owner_structure(owner: &Owner<'_>) -> Result<(), EvidenceV22Error> {
    validate_owner_values(owner, false)
}

fn validate_owner_values(owner: &Owner<'_>, verify_prices: bool) -> Result<(), EvidenceV22Error> {
    if owner.card.is_some() && owner.profile.is_none()
        || owner.schedule.is_some() && owner.card.is_none()
        || owner.adjustment.is_some() != owner.factor.is_some()
        || owner.factor.is_some_and(|f| f > 10_000_000)
        || owner.adjustment.is_some() && owner.profile.is_none()
    {
        return Err(invalid(
            "billing.references",
            "incomplete or invalid historical pricing context",
        ));
    }
    if owner.usage.len() > MAX_QUANTITIES_PER_COMPONENT
        || owner.images.len() > MAX_IMAGE_RESULTS_PER_COMPONENT
    {
        return Err(invalid(
            "billing.collections",
            "usage/image collection exceeds existing bounds",
        ));
    }
    let issue_count = owner.issues.len()
        + owner.usage.iter().map(|q| q.issues.len()).sum::<usize>()
        + owner.images.iter().map(|i| i.issues.len()).sum::<usize>()
        + owner.charge.map_or(0, |c| c.issues.len());
    if issue_count > MAX_PRICING_ISSUES_V22 {
        return Err(invalid(
            "billing.issues",
            "owner issue collection exceeds existing bound",
        ));
    }
    let mut dimensions = BTreeSet::new();
    for q in owner.usage {
        let key = q.dimension();
        dimension(key)?;
        if !dimensions.insert(key) {
            return Err(invalid("usage", "duplicate dimensions within one owner"));
        }
        if (q.purpose == UsagePurpose::ProviderTotal) != q.accounting_role.is_none() {
            return Err(invalid(
                "usage.accounting_role",
                "provider total has no redundant role; other quantities need CHARGEABLE/DETAIL",
            ));
        }
        if !matches!(
            (q.quantity, q.source, q.unknown_reason),
            (Some(_), Some(_), None) | (None, None, Some(_))
        ) {
            return Err(invalid(
                "usage.value",
                "known quantity/source and unknown_reason are exclusive",
            ));
        }
        if let Some(price) = &q.price {
            if q.measure == UsageMeasure::Image
                && q.direction == UsageDirection::Output
                && q.purpose != UsagePurpose::FinalImage
            {
                return Err(invalid(
                    "usage.price",
                    "only final image output can be charged",
                ));
            }
            if q.accounting_role != Some(BillingUsageRoleV22::Chargeable) || owner.card.is_none() {
                return Err(invalid(
                    "usage.price",
                    "only selected chargeable usage may have a price",
                ));
            }
            if verify_prices {
                let quantity = q
                    .quantity
                    .ok_or_else(|| invalid("usage.price", "unknown usage cannot be priced"))?;
                let basis = if q.measure == UsageMeasure::Token {
                    1_000_000
                } else {
                    1
                };
                let amount = crate::cost::checked_divide_half_up(
                    i128::from(quantity.get()) * i128::from(price.unit_amount_picos.get()),
                    basis,
                )
                .ok_or_else(|| invalid("usage.price", "price multiplication overflow"))?;
                if amount != i128::from(price.amount_picos.get()) {
                    return Err(invalid(
                        "usage.price",
                        "fixed-unit line amount disagrees with captured quantity",
                    ));
                }
            }
        }
        validate_issues(&q.issues, true)?;
    }
    let mut ids = BTreeSet::new();
    let aggregate_image_price = owner.usage.iter().any(|q| {
        q.measure == UsageMeasure::Image
            && q.direction == UsageDirection::Output
            && q.purpose == UsagePurpose::FinalImage
            && q.price.is_some()
    });
    for image in owner.images {
        text(
            "image.result_id",
            &image.result_id,
            MAX_IMAGE_RESULT_ID_V22_BYTES,
        )?;
        if !ids.insert(&image.result_id) {
            return Err(invalid(
                "image.result_id",
                "duplicate result within one owner",
            ));
        }
        if let Some(spec) = &image.spec {
            validate_spec(spec)?;
        }
        if let Some(price) = &image.price {
            if owner.card.is_none()
                || image.spec.is_none()
                || image.result_class != ImageResultClass::Final
                || aggregate_image_price
                || verify_prices && price.unit_amount_picos != price.amount_picos
            {
                return Err(invalid(
                    "image.price",
                    "only final, selected, per-image pricing without duplicate aggregate charge",
                ));
            }
        }
        validate_issues(&image.issues, true)?;
    }
    validate_issues(owner.issues, false)?;
    if let Some(charge) = owner.charge {
        if owner.card.is_none() {
            return Err(invalid("request_charge", "missing selected card"));
        }
        validate_issues(&charge.issues, true)?;
    }
    for issue in owner.issues {
        if issue.at_dispatch.is_none() && issue.selector.is_some_and(|s| dimensions.contains(&s)) {
            return Err(invalid(
                "billing.issues",
                "known quantity issue belongs at its existing usage location",
            ));
        }
    }
    Ok(())
}
fn validate_spec(spec: &ImageSpecV22) -> Result<(), EvidenceV22Error> {
    if spec.dimensions.is_none() && spec.resolution.is_none() && spec.quality.is_none() {
        return Err(invalid(
            "image.spec",
            "unknown specification is absent, not an empty placeholder",
        ));
    }
    if spec
        .dimensions
        .as_ref()
        .is_some_and(|d| d.width == 0 || d.height == 0)
    {
        return Err(invalid(
            "image.dimensions",
            "positive same-source width and height required",
        ));
    }
    for label in [&spec.resolution, &spec.quality].into_iter().flatten() {
        text("image.label", &label.value, MAX_IMAGE_SPEC_LABEL_BYTES)?;
    }
    Ok(())
}
fn validate_issues(issues: &[PricingIssueV22], nested: bool) -> Result<(), EvidenceV22Error> {
    let mut seen = BTreeSet::new();
    for issue in issues {
        if nested && issue.selector.is_some() {
            return Err(invalid(
                "issue.selector",
                "nested location already identifies its quantity/image/charge",
            ));
        }
        if let Some(selector) = issue.selector {
            dimension(selector)?;
        }
        if let Some(basis) = &issue.at_dispatch {
            if let Some(spec) = &basis.image_spec {
                validate_spec(spec)?;
            }
        }
        if !seen.insert(
            super::codec()
                .encode(issue)
                .map_err(|_| invalid("issue", "invalid bounded issue"))?
                .into_vec(),
        ) {
            return Err(invalid("issues", "duplicate issue fact at one location"));
        }
    }
    Ok(())
}
fn validate_fx(
    input: &super::super::terminal_core::TerminalCore<'_>,
) -> Result<(), EvidenceV22Error> {
    let d = &input.data;
    let b = &d.billing_json;
    if b.fx.len() > 1 {
        return Err(invalid(
            "fx",
            "all cross-currency uses share one frozen USD/CNY fact",
        ));
    }
    if !b.fx.is_empty() && b.pricing_at.is_none() {
        return Err(invalid(
            "fx",
            "frozen rate use needs the single request pricing time",
        ));
    }
    let tool_currency = b.tool.as_ref().and_then(|t| {
        t.source_currency_code.or_else(|| {
            if t.rate_card_version_id.is_some() && b.rate_card_version_id.is_some() {
                d.pricing_currency_code
            } else {
                None
            }
        })
    });
    let different = |a: Option<MoneyCurrencyV22>, b: Option<MoneyCurrencyV22>| {
        a.zip(b).is_some_and(|(a, b)| a != b)
    };
    for reference in &b.fx {
        if reference.uses.is_empty() || reference.uses.len() > 5 || reference.issues.len() > 5 {
            return Err(invalid(
                "fx.uses",
                "uses/issues exceed the five actual conversion purposes",
            ));
        }
        let uses = reference.uses.iter().copied().collect::<BTreeSet<_>>();
        if uses.is_empty() || uses.len() != reference.uses.len() {
            return Err(invalid("fx.uses", "nonempty distinct actual uses required"));
        }
        for usage in &uses {
            let meaningful = match usage {
                FxUseV22::ToolToPricing => different(tool_currency, d.pricing_currency_code),
                FxUseV22::PrimaryToWallet => {
                    different(d.pricing_currency_code, d.wallet_currency_code)
                }
                FxUseV22::ToolToWallet => different(tool_currency, d.wallet_currency_code),
                FxUseV22::PricingToUsd => d.pricing_currency_code == Some(MoneyCurrencyV22::Cny),
                FxUseV22::WalletToUsd => d.wallet_currency_code == Some(MoneyCurrencyV22::Cny),
            };
            if !meaningful {
                return Err(invalid(
                    "fx.uses",
                    "same/unknown currency cannot claim conversion",
                ));
            }
        }
        let mut issues = BTreeSet::new();
        for issue in &reference.issues {
            if !uses.contains(&issue.usage) || !issues.insert(issue.usage) {
                return Err(invalid(
                    "fx.issues",
                    "arithmetic failure must identify one actual frozen use",
                ));
            }
        }
    }
    Ok(())
}
pub(super) fn validate_artifact(
    row: &RequestArtifactV22,
    request: &RequestRecordId,
) -> Result<(), EvidenceV22Error> {
    safe("artifact.captured_at", row.captured_at)?;
    safe(
        "artifact.object_state_updated_at",
        row.object_state_updated_at,
    )?;
    if row.object_state_updated_at < row.captured_at {
        return Err(invalid(
            "artifact.object_state_updated_at",
            "state change precedes capture",
        ));
    }
    let key = ArtifactObjectKeyV1::for_request(request, row.artifact_kind);
    let result = if let Some(failure) = row.failure_code {
        if row.partial_reason.is_some()
            || row.object_state != ArtifactObjectStateV4::NotCreated
            || row.storage_backend.is_some()
            || row.stored_size_bytes.is_some()
            || row.content_sha256.is_some()
            || row.object_sha256.is_some()
        {
            return Err(invalid(
                "artifact",
                "failed capture cannot claim a stored object",
            ));
        }
        ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
            request_id: request.clone(),
            artifact_kind: row.artifact_kind,
            failure_code: failure,
            content_type: row.content_type,
            content_encoding: row.content_encoding,
            original_size_bytes: row.original_size_bytes.map(NonnegativeV22::get),
            captured_at: row.captured_at,
        })
    } else {
        if row.object_state == ArtifactObjectStateV4::NotCreated {
            return Err(invalid(
                "artifact.object_state",
                "stored complete/partial capture has an object state",
            ));
        }
        let backend = row.storage_backend.ok_or_else(|| {
            invalid(
                "artifact.storage_backend",
                "stored capture needs actual backend",
            )
        })?;
        let original = row
            .original_size_bytes
            .ok_or_else(|| {
                invalid(
                    "artifact.original_size_bytes",
                    "stored capture needs observed bytes",
                )
            })?
            .get();
        let stored = row
            .stored_size_bytes
            .ok_or_else(|| {
                invalid(
                    "artifact.stored_size_bytes",
                    "stored capture needs stored bytes",
                )
            })?
            .get();
        let hash = |value: &Option<String>| -> Result<String, EvidenceV22Error> {
            let value = value
                .as_ref()
                .ok_or_else(|| invalid("artifact.sha256", "missing integrity fact"))?;
            if value.len() != 64
                || !value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(invalid("artifact.sha256", "expected lowercase SHA256 hex"));
            }
            Ok(value.clone())
        };
        let content = hash(&row.content_sha256)?;
        let object = hash(&row.object_sha256)?;
        if let Some(reason) = row.partial_reason {
            ArtifactInitialManifestV4::try_partial(PartialArtifactManifestInputV4 {
                request_id: request.clone(),
                artifact_kind: row.artifact_kind,
                partial_reason: reason,
                content_type: row.content_type,
                content_encoding: row.content_encoding,
                original_size_bytes: original,
                stored_size_bytes: stored,
                content_sha256: content,
                object_sha256: object,
                storage_backend: backend,
                object_key: key,
                captured_at: row.captured_at,
            })
        } else {
            ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
                request_id: request.clone(),
                artifact_kind: row.artifact_kind,
                content_type: row.content_type,
                content_encoding: row.content_encoding,
                original_size_bytes: original,
                stored_size_bytes: stored,
                content_sha256: content,
                object_sha256: object,
                storage_backend: backend,
                object_key: key,
                captured_at: row.captured_at,
            })
        }
    };
    result
        .map(|_| ())
        .map_err(|_| invalid("artifact", "existing capture/integrity contract violated"))
}
