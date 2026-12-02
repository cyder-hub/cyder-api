use super::{invalid, *};
use crate::{request_evidence::*, usage::observation::*};
use std::collections::BTreeSet;
pub(crate) struct Owner<'a> {
    pub profile: Option<FactId>,
    pub card: Option<FactId>,
    pub schedule: Option<&'a ScheduleReference>,
    pub adjustment: Option<FactId>,
    pub factor: Option<u32>,
    pub usage: &'a [BillingUsage],
    pub images: &'a [BillingImage],
    pub issues: &'a [PricingIssue],
    pub charge: Option<&'a RequestCharge>,
}
pub(crate) fn safe(field: &'static str, value: i64) -> Result<(), EvidenceError> {
    if !(0..=MAX_SAFE_INTEGER).contains(&value) {
        return Err(invalid(field, "expected nonnegative safe integer"));
    }
    Ok(())
}

pub(crate) fn text(field: &'static str, value: &str, limit: usize) -> Result<(), EvidenceError> {
    if value.trim().is_empty() || value.len() > limit || value.chars().any(char::is_control) {
        return Err(invalid(field, "expected bounded observed text"));
    }
    Ok(())
}

pub(crate) fn validate_detail(detail: &RequestDetail) -> Result<(), EvidenceError> {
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
    Ok(())
}

pub(crate) fn validate_patch(patch: Option<&PatchEvidence>) -> Result<(), EvidenceError> {
    let Some(p) = patch else { return Ok(()) };
    if p.version_ids.len() > MAX_PATCH_VERSIONS {
        return Err(invalid(
            "patch.version_ids",
            "more than four captured versions",
        ));
    }
    let versions = p.version_ids.iter().copied().collect::<BTreeSet<_>>();
    if versions.len() != p.version_ids.len() || versions.len() > MAX_PATCH_VERSIONS {
        return Err(invalid(
            "patch.version_ids",
            "duplicate or more than four captured versions",
        ));
    }
    let valid_rule = |r: &PatchRuleReference| {
        versions.contains(&r.version_id)
            && (1..=crate::payload::MAX_REQUEST_PATCH_RULES).contains(&usize::from(r.rule_ordinal))
    };
    let planned = p.planned_rules.as_deref().unwrap_or_default();
    if planned.len() > MAX_PATCH_RULES {
        return Err(invalid(
            "patch.planned_rules",
            "rule collection exceeds existing four-layer bound",
        ));
    }
    let plan = planned.iter().copied().collect::<BTreeSet<_>>();
    if plan.len() != planned.len()
        || plan.len() > MAX_PATCH_RULES
        || planned.iter().any(|r| !valid_rule(r))
    {
        return Err(invalid(
            "patch.planned_rules",
            "duplicate, unowned or out-of-bound rule",
        ));
    }
    let mut relations = BTreeSet::new();
    for (kind, list) in [(0, &p.overrides), (1, &p.conflicts)] {
        if list.len() > MAX_PATCH_RELATIONS {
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
        if p.result != PatchApplicationResult::NotApplied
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
            || (planned.is_empty() != (p.result == PatchApplicationResult::NotNeeded))
        {
            return Err(invalid(
                "patch.result",
                "passed evaluation needs explicit empty/nonempty plan",
            ));
        }
        if p.failed_rule.is_some() && p.result != PatchApplicationResult::Failed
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

pub(crate) fn dimension(d: UsageDimension) -> Result<(), EvidenceError> {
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

pub(crate) fn validate_owner_structure(owner: &Owner<'_>) -> Result<(), EvidenceError> {
    if owner.card.is_some() && owner.profile.is_none()
        || owner.schedule.is_some() && owner.card.is_none()
        || owner.adjustment.is_some() != owner.factor.is_some()
        || owner.factor.is_some_and(|f| f > 1_000_000)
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
    if issue_count > MAX_PRICING_ISSUES {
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
        if q.price.is_some() {
            if q.measure == UsageMeasure::Image
                && q.direction == UsageDirection::Output
                && q.purpose != UsagePurpose::FinalImage
            {
                return Err(invalid(
                    "usage.price",
                    "only final image output can be charged",
                ));
            }
            if q.accounting_role != Some(BillingUsageRole::Chargeable) || owner.card.is_none() {
                return Err(invalid(
                    "usage.price",
                    "only selected chargeable usage may have a price",
                ));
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
            MAX_IMAGE_RESULT_ID_BYTES,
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
        if image.price.is_some() {
            if owner.card.is_none()
                || image.spec.is_none()
                || image.result_class != ImageResultClass::Final
                || aggregate_image_price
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

pub(crate) fn validate_spec(spec: &BillingImageSpec) -> Result<(), EvidenceError> {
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

pub(crate) fn validate_issues(issues: &[PricingIssue], nested: bool) -> Result<(), EvidenceError> {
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

pub(crate) fn validate_artifact(
    row: &RequestArtifactFact,
    request: &RequestRecordId,
) -> Result<(), EvidenceError> {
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
    let key = ArtifactObjectKey::for_request(request, row.artifact_kind);
    let result = if let Some(failure) = row.failure_code {
        if row.partial_reason.is_some()
            || row.object_state != ArtifactObjectState::NotCreated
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
        ArtifactInitialManifest::try_failed(FailedArtifactManifestInput {
            request_id: request.clone(),
            artifact_kind: row.artifact_kind,
            failure_code: failure,
            content_type: row.content_type,
            content_encoding: row.content_encoding,
            original_size_bytes: row.original_size_bytes.map(Nonnegative::get),
            captured_at: row.captured_at,
        })
    } else {
        if row.object_state == ArtifactObjectState::NotCreated {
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
        let hash = |value: &Option<String>| -> Result<String, EvidenceError> {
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
            ArtifactInitialManifest::try_partial(PartialArtifactManifestInput {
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
            ArtifactInitialManifest::try_complete(CompleteArtifactManifestInput {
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
