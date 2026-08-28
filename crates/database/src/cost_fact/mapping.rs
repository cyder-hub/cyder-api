use super::*;

pub(crate) fn encode_aggregate(
    id: i64,
    request_record_id: i64,
    created_at: i64,
    fact: &CostFactDraft,
) -> Result<(CostFactRow, Vec<CostFactLineRow>, Vec<CostFactIssueRow>), CostFactRepositoryError> {
    let context = fact.context();
    let binding = context.and_then(RatingContextSnapshot::binding);
    let version = context.and_then(RatingContextSnapshot::version);
    let promotion = context.and_then(RatingContextSnapshot::promotion);
    let parent = CostFactRow {
        id,
        request_record_id,
        billing_mode: fact.billing_mode(),
        non_billable_reason: fact.non_billable_reason(),
        status: encode_status(fact.status()).to_string(),
        pricing_at: context.map(RatingContextSnapshot::pricing_at),
        schema_version: i16::try_from(fact.schema_version())
            .map_err(|_| integrity("CostFact schema version exceeds i16"))?,
        engine_version: i16::try_from(fact.engine_version())
            .map_err(|_| integrity("CostFact engine version exceeds i16"))?,
        input_fingerprint: fact.input_fingerprint().as_hex(),
        context_state: context.map(|value| encode_context_state(value.state()).to_string()),
        provider_id: context.map(RatingContextSnapshot::provider_id),
        model_id: context.map(RatingContextSnapshot::model_id),
        source_id: context.map(RatingContextSnapshot::upstream_source_id),
        binding_revision: binding.map(|value| value.revision()),
        rate_card_id: binding.map(|value| value.rate_card_id()),
        version_id: version.map(RateCardVersionSnapshot::version_id),
        version_number: version.map(RateCardVersionSnapshot::version_number),
        version_revision: version.map(RateCardVersionSnapshot::revision),
        version_model_kind: version.map(RateCardVersionSnapshot::model_kind),
        version_currency_code: version.map(|value| value.currency().as_str().to_string()),
        version_effective_from: version.map(RateCardVersionSnapshot::effective_from),
        version_config_json: version
            .map(|value| serde_json::to_string(value.config()))
            .transpose()
            .map_err(|error| integrity(format!("serialize RateCard snapshot: {error}")))?,
        promotion_id: promotion.map(PromotionSnapshot::id),
        promotion_revision: promotion.map(PromotionSnapshot::revision),
        promotion_scope: promotion.map(|value| match value.target() {
            PromotionTarget::Provider { .. } => "PROVIDER".to_string(),
            PromotionTarget::Model { .. } => "MODEL".to_string(),
        }),
        promotion_target_id: promotion.map(|value| value.target().target_id()),
        promotion_multiplier_ppm: promotion.map(|value| value.multiplier().ppm()),
        promotion_starts_at: promotion.map(PromotionSnapshot::starts_at),
        promotion_ends_at: promotion.and_then(PromotionSnapshot::ends_at),
        calculated_currency_code: fact
            .calculated()
            .map(|value| value.currency.as_str().to_string()),
        calculated_amount_picos: fact.calculated().map(|value| value.amount_picos),
        known_subtotal_currency_code: fact
            .known_subtotal()
            .map(|value| value.currency.as_str().to_string()),
        known_subtotal_amount_picos: fact.known_subtotal().map(|value| value.amount_picos),
        created_at,
    };
    let lines = fact
        .lines()
        .iter()
        .map(|line| CostFactLineRow {
            cost_fact_id: id,
            ordinal: line.ordinal,
            meter: line.meter.as_str().to_string(),
            usage_quantity: line.usage_quantity,
            usage_source: line
                .usage_source
                .map(encode_usage_source)
                .map(str::to_string),
            band_min_total_input_tokens: line.band_min_total_input_tokens,
            band_is_tier: line.band_is_tier,
            quoted_amount_picos: line.quoted_amount_picos,
            pricing_quantity: line.pricing_quantity,
            charge_trigger: line
                .charge_trigger
                .map(encode_charge_trigger)
                .map(str::to_string),
            trigger_matched: line.trigger_matched,
            tou_weekday: line.tou_weekday,
            tou_start_minute: line.tou_start_minute,
            tou_end_minute: line.tou_end_minute,
            tou_multiplier_ppm: line.tou_multiplier_ppm,
            promotion_multiplier_ppm: line.promotion_multiplier_ppm,
            currency_code: line.currency.as_str().to_string(),
            amount_picos: line.amount_picos,
        })
        .collect();
    let issues = fact
        .issues()
        .iter()
        .map(|issue| CostFactIssueRow {
            cost_fact_id: id,
            ordinal: issue.ordinal,
            code: encode_issue_code(issue.code).to_string(),
            meter: issue.meter.map(|meter| meter.as_str().to_string()),
            rule_id: issue.rule_id,
            safe_message: issue.safe_message.clone(),
        })
        .collect();
    Ok((parent, lines, issues))
}

pub(crate) fn decode_aggregate(
    parent: CostFactRow,
    lines: Vec<CostFactLineRow>,
    issues: Vec<CostFactIssueRow>,
) -> Result<PersistedCostFact, CostFactRepositoryError> {
    if parent.id <= 0 || parent.request_record_id <= 0 || parent.created_at < 0 {
        return Err(integrity(format!(
            "invalid CostFact {} identity metadata",
            parent.id
        )));
    }
    if parent.schema_version != i16::try_from(COST_FACT_SCHEMA_VERSION).unwrap()
        || parent.engine_version != i16::try_from(RATING_ENGINE_VERSION).unwrap()
    {
        return Err(integrity(format!(
            "unsupported CostFact {} schema or engine version",
            parent.id
        )));
    }
    let status = decode_status(&parent.status)?;
    let context = decode_context(&parent)?;
    let calculated = decode_money(
        parent.calculated_currency_code.as_deref(),
        parent.calculated_amount_picos,
        "calculated",
    )?;
    let known_subtotal = decode_money(
        parent.known_subtotal_currency_code.as_deref(),
        parent.known_subtotal_amount_picos,
        "known subtotal",
    )?;
    let lines = lines
        .into_iter()
        .map(|line| decode_line(parent.id, line))
        .collect::<Result<Vec<_>, _>>()?;
    let issues = issues
        .into_iter()
        .map(|issue| decode_issue(parent.id, issue))
        .collect::<Result<Vec<_>, _>>()?;
    let fingerprint = RatingFingerprint::parse_hex(&parent.input_fingerprint)
        .map_err(|_| integrity(format!("CostFact {} has invalid fingerprint", parent.id)))?;
    let fact = CostFactDraft::try_new_with_billing(
        parent.billing_mode,
        parent.non_billable_reason,
        status,
        context,
        calculated,
        known_subtotal,
        lines,
        issues,
        fingerprint,
    )
    .map_err(|error| {
        integrity(format!(
            "CostFact {} failed domain validation: {error}",
            parent.id
        ))
    })?;
    Ok(PersistedCostFact {
        id: parent.id,
        request_record_id: parent.request_record_id,
        created_at: parent.created_at,
        fact,
    })
}

fn decode_context(
    parent: &CostFactRow,
) -> Result<Option<RatingContextSnapshot>, CostFactRepositoryError> {
    let Some(state_value) = parent.context_state.as_deref() else {
        if parent.pricing_at.is_some()
            || parent.provider_id.is_some()
            || parent.model_id.is_some()
            || parent.source_id.is_some()
            || parent.binding_revision.is_some()
            || parent.rate_card_id.is_some()
            || parent.version_id.is_some()
            || parent.promotion_id.is_some()
        {
            return Err(integrity(format!(
                "CostFact {} has partial null context",
                parent.id
            )));
        }
        return Ok(None);
    };
    let state = decode_context_state(state_value)?;
    let binding = match (parent.binding_revision, parent.rate_card_id) {
        (Some(revision), Some(rate_card_id)) => Some(
            RateCardBindingSnapshot::try_new(
                required(parent.model_id, parent.id, "model_id")?,
                revision,
                rate_card_id,
            )
            .map_err(|error| integrity(format!("CostFact {} binding: {error}", parent.id)))?,
        ),
        (None, None) => None,
        _ => {
            return Err(integrity(format!(
                "CostFact {} has partial binding",
                parent.id
            )));
        }
    };
    let version_fields_present = [
        parent.version_id.is_some(),
        parent.version_number.is_some(),
        parent.version_revision.is_some(),
        parent.version_model_kind.is_some(),
        parent.version_currency_code.is_some(),
        parent.version_effective_from.is_some(),
        parent.version_config_json.is_some(),
    ];
    let version = if version_fields_present.iter().all(|present| *present) {
        let config = serde_json::from_str::<RateCardConfigCandidate>(
            parent.version_config_json.as_deref().unwrap(),
        )
        .map_err(|error| integrity(format!("CostFact {} config JSON: {error}", parent.id)))?;
        Some(
            RateCardVersionSnapshot::try_new(
                required(parent.rate_card_id, parent.id, "rate_card_id")?,
                parent.version_id.unwrap(),
                parent.version_number.unwrap(),
                parent.version_revision.unwrap(),
                parent.version_model_kind.unwrap(),
                CurrencyCode::parse(parent.version_currency_code.as_deref().unwrap())
                    .map_err(|_| integrity(format!("CostFact {} version currency", parent.id)))?,
                parent.version_effective_from.unwrap(),
                config,
            )
            .map_err(|error| integrity(format!("CostFact {} version: {error}", parent.id)))?,
        )
    } else if version_fields_present.iter().all(|present| !*present) {
        None
    } else {
        return Err(integrity(format!(
            "CostFact {} has partial version",
            parent.id
        )));
    };
    let promotion_fields_present = [
        parent.promotion_id.is_some(),
        parent.promotion_revision.is_some(),
        parent.promotion_scope.is_some(),
        parent.promotion_target_id.is_some(),
        parent.promotion_multiplier_ppm.is_some(),
        parent.promotion_starts_at.is_some(),
    ];
    let promotion = if promotion_fields_present.iter().all(|present| *present) {
        let target = match parent.promotion_scope.as_deref() {
            Some("PROVIDER") => PromotionTarget::provider(parent.promotion_target_id.unwrap()),
            Some("MODEL") => PromotionTarget::model(parent.promotion_target_id.unwrap()),
            _ => return Err(integrity(format!("CostFact {} promotion scope", parent.id))),
        }
        .map_err(|error| integrity(format!("CostFact {} promotion target: {error}", parent.id)))?;
        Some(
            PromotionSnapshot::try_new(
                parent.promotion_id.unwrap(),
                parent.promotion_revision.unwrap(),
                target,
                PromotionMultiplier::from_ppm(parent.promotion_multiplier_ppm.unwrap()).map_err(
                    |_| integrity(format!("CostFact {} promotion multiplier", parent.id)),
                )?,
                parent.promotion_starts_at.unwrap(),
                parent.promotion_ends_at,
                None,
                None,
            )
            .map_err(|error| integrity(format!("CostFact {} promotion: {error}", parent.id)))?,
        )
    } else if promotion_fields_present.iter().all(|present| !*present)
        && parent.promotion_ends_at.is_none()
    {
        None
    } else {
        return Err(integrity(format!(
            "CostFact {} has partial promotion",
            parent.id
        )));
    };
    RatingContextSnapshot::try_new(
        required(parent.pricing_at, parent.id, "pricing_at")?,
        required(parent.provider_id, parent.id, "provider_id")?,
        required(parent.model_id, parent.id, "model_id")?,
        required(parent.source_id, parent.id, "source_id")?,
        binding,
        version,
        promotion,
        state,
    )
    .map(Some)
    .map_err(|error| integrity(format!("CostFact {} context: {error}", parent.id)))
}

fn decode_line(
    parent_id: i64,
    row: CostFactLineRow,
) -> Result<CostFactLine, CostFactRepositoryError> {
    if row.cost_fact_id != parent_id {
        return Err(integrity("CostFact line belongs to another aggregate"));
    }
    let line = CostFactLine {
        ordinal: row.ordinal,
        meter: row
            .meter
            .parse()
            .map_err(|_| integrity("CostFact line meter"))?,
        usage_quantity: row.usage_quantity,
        usage_source: row
            .usage_source
            .as_deref()
            .map(decode_usage_source)
            .transpose()?,
        band_min_total_input_tokens: row.band_min_total_input_tokens,
        band_is_tier: row.band_is_tier,
        quoted_amount_picos: row.quoted_amount_picos,
        pricing_quantity: row.pricing_quantity,
        charge_trigger: row
            .charge_trigger
            .as_deref()
            .map(decode_charge_trigger)
            .transpose()?,
        trigger_matched: row.trigger_matched,
        tou_weekday: row.tou_weekday,
        tou_start_minute: row.tou_start_minute,
        tou_end_minute: row.tou_end_minute,
        tou_multiplier_ppm: row.tou_multiplier_ppm,
        promotion_multiplier_ppm: row.promotion_multiplier_ppm,
        currency: CurrencyCode::parse(&row.currency_code)
            .map_err(|_| integrity("CostFact line currency"))?,
        amount_picos: row.amount_picos,
    };
    line.validate()
        .map_err(|error| integrity(format!("CostFact line: {error}")))?;
    Ok(line)
}

fn decode_issue(
    parent_id: i64,
    row: CostFactIssueRow,
) -> Result<CostFactIssue, CostFactRepositoryError> {
    if row.cost_fact_id != parent_id {
        return Err(integrity("CostFact issue belongs to another aggregate"));
    }
    CostFactIssue::try_new(
        row.ordinal,
        decode_issue_code(&row.code)?,
        row.meter
            .as_deref()
            .map(str::parse)
            .transpose()
            .map_err(|_| integrity("CostFact issue meter"))?,
        row.rule_id,
        row.safe_message,
    )
    .map_err(|error| integrity(format!("CostFact issue: {error}")))
}

fn decode_money(
    currency: Option<&str>,
    amount: Option<i64>,
    field: &str,
) -> Result<Option<MoneyPicos>, CostFactRepositoryError> {
    match (currency, amount) {
        (None, None) => Ok(None),
        (Some(currency), Some(amount)) => MoneyPicos::try_new(
            CurrencyCode::parse(currency)
                .map_err(|_| integrity(format!("invalid {field} currency")))?,
            amount,
        )
        .map(Some)
        .map_err(|error| integrity(format!("invalid {field}: {error}"))),
        _ => Err(integrity(format!("partial {field} money"))),
    }
}

fn required<T: Copy>(value: Option<T>, id: i64, field: &str) -> Result<T, CostFactRepositoryError> {
    value.ok_or_else(|| integrity(format!("CostFact {id} is missing {field}")))
}

fn encode_status(value: RatingStatus) -> &'static str {
    match value {
        RatingStatus::Rated => "RATED",
        RatingStatus::PartiallyRated => "PARTIALLY_RATED",
        RatingStatus::Unrated => "UNRATED",
        RatingStatus::RatingFailed => "RATING_FAILED",
        RatingStatus::NotBillable => "NOT_BILLABLE",
    }
}
fn decode_status(value: &str) -> Result<RatingStatus, CostFactRepositoryError> {
    match value {
        "RATED" => Ok(RatingStatus::Rated),
        "PARTIALLY_RATED" => Ok(RatingStatus::PartiallyRated),
        "UNRATED" => Ok(RatingStatus::Unrated),
        "RATING_FAILED" => Ok(RatingStatus::RatingFailed),
        "NOT_BILLABLE" => Ok(RatingStatus::NotBillable),
        _ => Err(integrity("invalid CostFact status")),
    }
}
fn encode_context_state(value: RatingContextState) -> &'static str {
    match value {
        RatingContextState::Resolved => "RESOLVED",
        RatingContextState::MissingBinding => "MISSING_BINDING",
        RatingContextState::MissingEffectiveVersion => "MISSING_EFFECTIVE_VERSION",
        RatingContextState::ResolutionFailed => "RESOLUTION_FAILED",
    }
}
fn decode_context_state(value: &str) -> Result<RatingContextState, CostFactRepositoryError> {
    match value {
        "RESOLVED" => Ok(RatingContextState::Resolved),
        "MISSING_BINDING" => Ok(RatingContextState::MissingBinding),
        "MISSING_EFFECTIVE_VERSION" => Ok(RatingContextState::MissingEffectiveVersion),
        "RESOLUTION_FAILED" => Ok(RatingContextState::ResolutionFailed),
        _ => Err(integrity("invalid CostFact context state")),
    }
}
fn encode_usage_source(value: UsageEvidenceSource) -> &'static str {
    match value {
        UsageEvidenceSource::ProviderReported => "PROVIDER_REPORTED",
        UsageEvidenceSource::DerivedExact => "DERIVED_EXACT",
        UsageEvidenceSource::Unavailable => "UNAVAILABLE",
    }
}
fn decode_usage_source(value: &str) -> Result<UsageEvidenceSource, CostFactRepositoryError> {
    match value {
        "PROVIDER_REPORTED" => Ok(UsageEvidenceSource::ProviderReported),
        "DERIVED_EXACT" => Ok(UsageEvidenceSource::DerivedExact),
        _ => Err(integrity("invalid CostFact usage source")),
    }
}
fn encode_charge_trigger(value: ChargeTrigger) -> &'static str {
    match value {
        ChargeTrigger::UpstreamSuccess => "UPSTREAM_SUCCESS",
        ChargeTrigger::UpstreamDispatched => "UPSTREAM_DISPATCHED",
    }
}
fn decode_charge_trigger(value: &str) -> Result<ChargeTrigger, CostFactRepositoryError> {
    match value {
        "UPSTREAM_SUCCESS" => Ok(ChargeTrigger::UpstreamSuccess),
        "UPSTREAM_DISPATCHED" => Ok(ChargeTrigger::UpstreamDispatched),
        _ => Err(integrity("invalid CostFact charge trigger")),
    }
}
fn encode_issue_code(value: RatingIssueCode) -> &'static str {
    match value {
        RatingIssueCode::MissingBinding => "MISSING_BINDING",
        RatingIssueCode::MissingEffectiveVersion => "MISSING_EFFECTIVE_VERSION",
        RatingIssueCode::MissingUsage => "MISSING_USAGE",
        RatingIssueCode::MissingPrice => "MISSING_PRICE",
        RatingIssueCode::TierBasisUnavailable => "TIER_BASIS_UNAVAILABLE",
        RatingIssueCode::Overflow => "OVERFLOW",
        RatingIssueCode::ContextResolutionFailed => "CONTEXT_RESOLUTION_FAILED",
        RatingIssueCode::InternalRatingFailure => "INTERNAL_RATING_FAILURE",
    }
}
fn decode_issue_code(value: &str) -> Result<RatingIssueCode, CostFactRepositoryError> {
    match value {
        "MISSING_BINDING" => Ok(RatingIssueCode::MissingBinding),
        "MISSING_EFFECTIVE_VERSION" => Ok(RatingIssueCode::MissingEffectiveVersion),
        "MISSING_USAGE" => Ok(RatingIssueCode::MissingUsage),
        "MISSING_PRICE" => Ok(RatingIssueCode::MissingPrice),
        "TIER_BASIS_UNAVAILABLE" => Ok(RatingIssueCode::TierBasisUnavailable),
        "OVERFLOW" => Ok(RatingIssueCode::Overflow),
        "CONTEXT_RESOLUTION_FAILED" => Ok(RatingIssueCode::ContextResolutionFailed),
        "INTERNAL_RATING_FAILURE" => Ok(RatingIssueCode::InternalRatingFailure),
        _ => Err(integrity("invalid CostFact issue code")),
    }
}
