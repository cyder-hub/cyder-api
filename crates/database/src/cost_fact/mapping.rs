use cyder_domain::{
    canonical::ContentDigest,
    cost::{
        rate_card::{CurrencyCode, PRICING_SCHEMA_VERSION},
        rating::{
            COST_FACT_DETAIL_SCHEMA_VERSION_V1, COST_FACT_SCHEMA_VERSION, CostFactContextV1,
            CostFactDraft, MoneyPicos, RATING_ENGINE_VERSION, RatingContextSnapshot,
            RatingContextState, RatingFingerprint, RatingStatus, SelectedPriceProfile,
            StoredCostFactV1, decode_cost_fact_detail, encode_cost_fact_detail,
        },
    },
};

use super::*;

pub(crate) fn encode_aggregate(
    request_record_id: i64,
    created_at: i64,
    fact: &CostFactDraft,
) -> Result<CostFactRow, CostFactRepositoryError> {
    if request_record_id <= 0 || created_at < 0 {
        return Err(integrity("invalid CostFact identity metadata"));
    }
    let detail = encode_cost_fact_detail(fact)?;
    let context = fact.context();
    let binding = context.and_then(RatingContextSnapshot::binding);
    let version = context.and_then(RatingContextSnapshot::version);
    let resolved = context.is_some_and(|context| context.state() == RatingContextState::Resolved);
    Ok(CostFactRow {
        request_record_id,
        fact_schema_version: i16::try_from(fact.schema_version())
            .map_err(|_| integrity("CostFact schema version exceeds i16"))?,
        detail_schema_version: i16::try_from(COST_FACT_DETAIL_SCHEMA_VERSION_V1)
            .map_err(|_| integrity("CostFact detail schema version exceeds i16"))?,
        pricing_schema_version: resolved
            .then(|| i16::try_from(PRICING_SCHEMA_VERSION))
            .transpose()
            .map_err(|_| integrity("pricing schema version exceeds i16"))?,
        pricing_engine_version: i16::try_from(fact.engine_version())
            .map_err(|_| integrity("CostFact engine version exceeds i16"))?,
        billing_mode: fact.billing_mode(),
        non_billable_reason: fact.non_billable_reason(),
        rating_status: encode_status(fact.status()).to_string(),
        context_state: context.map(|context| encode_context_state(context.state()).to_string()),
        pricing_at: context.map(RatingContextSnapshot::pricing_at),
        rate_card_id: binding.map(|binding| binding.rate_card_id()),
        rate_card_version_id: version.map(|version| version.version_id()),
        selected_price_profile: context
            .and_then(RatingContextSnapshot::selected_profile)
            .map(encode_price_profile)
            .map(str::to_string),
        pricing_adjustment_id: context
            .and_then(RatingContextSnapshot::adjustment)
            .map(|adjustment| adjustment.id()),
        currency_code: version.map(|version| version.currency().as_str().to_string()),
        calculated_amount_picos: fact.calculated().map(|money| money.amount_picos),
        known_subtotal_amount_picos: fact.known_subtotal().map(|money| money.amount_picos),
        input_fingerprint: fact.input_fingerprint().as_bytes().to_vec(),
        detail_sha256: detail.digest().as_bytes().to_vec(),
        detail_payload: detail.payload().to_string(),
        created_at,
    })
}

pub(crate) fn decode_aggregate(
    row: CostFactRow,
) -> Result<PersistedCostFact, CostFactRepositoryError> {
    if row.request_record_id <= 0 || row.created_at < 0 {
        return Err(integrity("invalid CostFact identity metadata"));
    }
    if row.fact_schema_version != i16::try_from(COST_FACT_SCHEMA_VERSION).unwrap()
        || row.detail_schema_version != i16::try_from(COST_FACT_DETAIL_SCHEMA_VERSION_V1).unwrap()
        || row.pricing_engine_version != i16::try_from(RATING_ENGINE_VERSION).unwrap()
    {
        return Err(integrity("unsupported CostFact schema or engine version"));
    }
    let detail_digest = ContentDigest::try_from_slice(&row.detail_sha256)
        .map_err(|_| integrity("invalid CostFact detail digest"))?;
    let detail = decode_cost_fact_detail(
        u32::try_from(row.detail_schema_version)
            .map_err(|_| integrity("invalid CostFact detail schema version"))?,
        &row.detail_payload,
        detail_digest,
    )?;
    validate_hot_context(&row, detail.context())?;
    let status = decode_status(&row.rating_status)?;
    let currency = row
        .currency_code
        .as_deref()
        .map(CurrencyCode::parse)
        .transpose()
        .map_err(|_| integrity("invalid CostFact currency"))?;
    let calculated = decode_money(currency.as_ref(), row.calculated_amount_picos)?;
    let known_subtotal = decode_money(currency.as_ref(), row.known_subtotal_amount_picos)?;
    let fingerprint = RatingFingerprint::from_bytes(
        row.input_fingerprint
            .as_slice()
            .try_into()
            .map_err(|_| integrity("invalid CostFact input fingerprint"))?,
    );
    let fact = StoredCostFactV1::try_new(
        u16::try_from(row.fact_schema_version)
            .map_err(|_| integrity("invalid CostFact schema version"))?,
        u16::try_from(row.pricing_engine_version)
            .map_err(|_| integrity("invalid pricing engine version"))?,
        row.billing_mode,
        row.non_billable_reason,
        status,
        calculated,
        known_subtotal,
        detail,
        fingerprint,
    )
    .map_err(|error| integrity(format!("CostFact failed domain validation: {error}")))?;
    Ok(PersistedCostFact {
        request_record_id: row.request_record_id,
        created_at: row.created_at,
        fact,
    })
}

pub(crate) fn has_same_input_fingerprint(
    persisted: &PersistedCostFact,
    candidate: &CostFactDraft,
) -> bool {
    persisted.fact.input_fingerprint() == candidate.input_fingerprint()
}

fn validate_hot_context(
    row: &CostFactRow,
    context: Option<&CostFactContextV1>,
) -> Result<(), CostFactRepositoryError> {
    let binding = context.and_then(|context| context.binding);
    let version = context.and_then(|context| context.version.as_ref());
    let expected_state = context.map(|context| encode_context_state(context.state));
    let expected_profile = context
        .and_then(|context| context.selected_profile)
        .map(encode_price_profile);
    let expected_adjustment = context
        .and_then(|context| context.adjustment)
        .map(|adjustment| adjustment.id);
    let expected_currency = version.map(|version| version.currency.as_str());
    let expected_pricing_schema = context
        .is_some_and(|context| context.state == RatingContextState::Resolved)
        .then_some(i16::try_from(PRICING_SCHEMA_VERSION).unwrap());
    if row.context_state.as_deref() != expected_state
        || row.pricing_at != context.map(|context| context.pricing_at)
        || row.rate_card_id != binding.map(|binding| binding.rate_card_id)
        || row.rate_card_version_id != version.map(|version| version.version_id)
        || row.selected_price_profile.as_deref() != expected_profile
        || row.pricing_adjustment_id != expected_adjustment
        || row.currency_code.as_deref() != expected_currency
        || row.pricing_schema_version != expected_pricing_schema
    {
        return Err(integrity("CostFact hot context differs from typed detail"));
    }
    Ok(())
}

fn decode_money(
    currency: Option<&CurrencyCode>,
    amount: Option<i64>,
) -> Result<Option<MoneyPicos>, CostFactRepositoryError> {
    amount
        .map(|amount| {
            let currency = currency
                .cloned()
                .ok_or_else(|| integrity("CostFact amount has no currency"))?;
            MoneyPicos::try_new(currency, amount).map_err(CostFactRepositoryError::Validation)
        })
        .transpose()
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
        _ => Err(integrity("invalid CostFact rating status")),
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

fn encode_price_profile(value: SelectedPriceProfile) -> &'static str {
    match value {
        SelectedPriceProfile::Standard => "STANDARD",
        SelectedPriceProfile::PeriodicAlternate => "PERIODIC_ALTERNATE",
    }
}
