use cyder_domain::{
    cost::{
        UsdCaptureSource, UsdCostCoverage, UsdCostFact, UsdFxSnapshot, UsdInitialCapture,
        UsdSourceCost, UsdValuation, rate_card::CurrencyCode, rating::RatingFingerprint,
    },
    enums::{FxRateDerivation, FxRateProvider},
    fx::FxRatio,
};
use sha2::{Digest, Sha256};

use super::*;

pub(crate) fn encode_fact_row(
    fact: &UsdCostFact,
) -> Result<CostUsdFactRow, CostUsdRepositoryError> {
    let source = fact.source();
    let currency = source
        .currency()
        .ok_or_else(|| integrity("persisted USD fact has no source currency"))?;
    let amount = source
        .amount_picos()
        .ok_or_else(|| integrity("persisted USD fact has no source amount"))?;
    let fx = fact.fx();
    let is_usd = currency.as_str() == "USD";
    if !is_usd && fx.fact_id().is_none() {
        return Err(integrity("non-USD fact has no FX fact identity"));
    }
    Ok(CostUsdFactRow {
        request_record_id: fact.request_record_id(),
        schema_version: i32::from(fact.schema_version()),
        source_coverage: encode_coverage(source.coverage()).to_string(),
        source_currency_code: currency.as_str().to_string(),
        source_amount_picos: amount,
        pricing_at: source.pricing_at(),
        source_input_fingerprint: source.rating_fingerprint().as_bytes().to_vec(),
        source_detail_sha256: source.detail_sha256().to_vec(),
        fx_rate_fact_id: fx.fact_id(),
        fx_rate_observation_id: fx.observation_id(),
        fx_rate_derivation: fx.derivation().map(encode_derivation).map(str::to_string),
        fx_rate_provider: fx.provider().map(encode_provider).map(str::to_string),
        fx_rate_numerator: fx.ratio().numerator(),
        fx_rate_denominator: fx.ratio().denominator(),
        fx_published_at: fx.published_at(),
        fx_observed_at: fx.observed_at(),
        fx_effective_at: fx.effective_at(),
        usd_amount_picos: fact.usd_amount_picos(),
        capture_source: encode_capture_source(fact.capture_source()).to_string(),
        created_at: fact.created_at(),
    })
}

pub(crate) fn decode_fact_row(
    row: CostUsdFactRow,
) -> Result<PersistedUsdCostFact, CostUsdRepositoryError> {
    if row.schema_version != i32::from(cyder_domain::cost::COST_USD_SCHEMA_VERSION) {
        return Err(integrity("unsupported USD fact schema version"));
    }
    let fingerprint = RatingFingerprint::from_bytes(
        row.source_input_fingerprint
            .as_slice()
            .try_into()
            .map_err(|_| integrity("invalid USD source input fingerprint"))?,
    );
    let source = UsdSourceCost::try_new(
        decode_coverage(&row.source_coverage)?,
        Some(
            CurrencyCode::parse(&row.source_currency_code)
                .map_err(|_| integrity("invalid USD source currency"))?,
        ),
        Some(row.source_amount_picos),
        row.pricing_at,
        fingerprint,
        row.source_detail_sha256
            .as_slice()
            .try_into()
            .map_err(|_| integrity("invalid USD source detail digest"))?,
    )?;
    let fx = if row.source_currency_code == "USD" {
        if row.fx_rate_numerator != 1 || row.fx_rate_denominator != 1 {
            return Err(integrity("USD source fact has a non-1:1 ratio"));
        }
        UsdFxSnapshot::same_currency(row.pricing_at)?
    } else {
        UsdFxSnapshot::try_new(
            CurrencyCode::parse(&row.source_currency_code)
                .map_err(|_| integrity("invalid USD FX source currency"))?,
            FxRatio::try_new(row.fx_rate_numerator, row.fx_rate_denominator)
                .map_err(|_| integrity("invalid USD FX ratio"))?,
            row.fx_rate_fact_id
                .ok_or_else(|| integrity("missing USD FX fact id"))?,
            row.fx_rate_observation_id
                .ok_or_else(|| integrity("missing USD FX observation id"))?,
            decode_derivation(
                row.fx_rate_derivation
                    .as_deref()
                    .ok_or_else(|| integrity("missing USD FX derivation"))?,
            )?,
            row.fx_rate_provider
                .as_deref()
                .map(decode_provider)
                .transpose()?,
            row.fx_published_at,
            row.fx_observed_at
                .ok_or_else(|| integrity("missing USD FX observation time"))?,
            row.fx_effective_at
                .ok_or_else(|| integrity("missing USD FX effective time"))?,
            row.pricing_at,
        )?
    };
    let valuation = UsdValuation::from_source(&source, Some(fx))?
        .available()
        .cloned()
        .ok_or_else(|| integrity("persisted USD fact decoded as unavailable"))?;
    let fact = UsdCostFact::try_new(
        row.request_record_id,
        source,
        UsdValuation::Available(valuation),
        decode_capture_source(&row.capture_source)?,
        row.created_at,
    )?;
    Ok(PersistedUsdCostFact {
        request_record_id: row.request_record_id,
        fact,
    })
}

pub(crate) fn encode_initial_payload_row(
    request_record_id: i64,
    payload: &UsdInitialCapture,
    created_at: i64,
) -> Result<CostUsdInitialPayloadRow, CostUsdRepositoryError> {
    if request_record_id <= 0 || created_at < 0 {
        return Err(integrity("invalid USD initial payload identity metadata"));
    }
    let payload = serde_json::to_string(payload)
        .map_err(|_| integrity("USD initial payload cannot be encoded"))?;
    if payload.len() > COST_USD_INITIAL_PAYLOAD_MAX_BYTES {
        return Err(integrity("USD initial payload exceeds its storage bound"));
    }
    Ok(CostUsdInitialPayloadRow {
        request_record_id,
        payload_schema_version: COST_USD_INITIAL_PAYLOAD_SCHEMA_VERSION,
        payload_sha256: Sha256::digest(payload.as_bytes()).to_vec(),
        payload,
        created_at,
    })
}

pub(crate) fn decode_initial_payload_row(
    row: CostUsdInitialPayloadRow,
) -> Result<PersistedUsdInitialPayload, CostUsdRepositoryError> {
    if row.payload_schema_version != COST_USD_INITIAL_PAYLOAD_SCHEMA_VERSION
        || row.payload.len() > COST_USD_INITIAL_PAYLOAD_MAX_BYTES
        || row.payload_sha256 != Sha256::digest(row.payload.as_bytes()).to_vec()
    {
        return Err(integrity(
            "USD initial payload integrity metadata is invalid",
        ));
    }
    let payload: UsdInitialCapture = serde_json::from_str(&row.payload)
        .map_err(|_| integrity("USD initial payload JSON is invalid"))?;
    let payload =
        UsdInitialCapture::try_new(payload.source().clone(), payload.valuation().clone())?;
    Ok(PersistedUsdInitialPayload {
        request_record_id: row.request_record_id,
        payload,
        created_at: row.created_at,
    })
}

pub(crate) fn same_business_content(left: &UsdCostFact, right: &UsdCostFact) -> bool {
    left.request_record_id() == right.request_record_id()
        && same_valuation_content(left, right)
        && left.capture_source() == right.capture_source()
}

pub(crate) fn same_valuation_content(left: &UsdCostFact, right: &UsdCostFact) -> bool {
    left.request_record_id() == right.request_record_id()
        && left.source() == right.source()
        && left.fx() == right.fx()
        && left.usd_amount_picos() == right.usd_amount_picos()
}

fn encode_coverage(value: UsdCostCoverage) -> &'static str {
    match value {
        UsdCostCoverage::Complete => "COMPLETE",
        UsdCostCoverage::Partial => "PARTIAL",
        UsdCostCoverage::Unknown => "UNKNOWN",
    }
}

fn decode_coverage(value: &str) -> Result<UsdCostCoverage, CostUsdRepositoryError> {
    match value {
        "COMPLETE" => Ok(UsdCostCoverage::Complete),
        "PARTIAL" => Ok(UsdCostCoverage::Partial),
        "UNKNOWN" => Ok(UsdCostCoverage::Unknown),
        _ => Err(integrity("invalid USD source coverage")),
    }
}

fn encode_capture_source(value: UsdCaptureSource) -> &'static str {
    match value {
        UsdCaptureSource::Realtime => "REALTIME",
        UsdCaptureSource::HistoricalBackfill => "HISTORICAL_BACKFILL",
    }
}

fn decode_capture_source(value: &str) -> Result<UsdCaptureSource, CostUsdRepositoryError> {
    match value {
        "REALTIME" => Ok(UsdCaptureSource::Realtime),
        "HISTORICAL_BACKFILL" => Ok(UsdCaptureSource::HistoricalBackfill),
        _ => Err(integrity("invalid USD capture source")),
    }
}

fn encode_derivation(value: FxRateDerivation) -> &'static str {
    match value {
        FxRateDerivation::Direct => "DIRECT",
        FxRateDerivation::Inverse => "INVERSE",
        FxRateDerivation::Cross => "CROSS",
    }
}

pub(crate) fn decode_derivation(value: &str) -> Result<FxRateDerivation, CostUsdRepositoryError> {
    match value {
        "DIRECT" => Ok(FxRateDerivation::Direct),
        "INVERSE" => Ok(FxRateDerivation::Inverse),
        "CROSS" => Ok(FxRateDerivation::Cross),
        _ => Err(integrity("invalid USD FX derivation")),
    }
}

fn encode_provider(value: FxRateProvider) -> &'static str {
    match value {
        FxRateProvider::Ecb => "ECB",
    }
}

pub(crate) fn decode_provider(value: &str) -> Result<FxRateProvider, CostUsdRepositoryError> {
    match value {
        "ECB" => Ok(FxRateProvider::Ecb),
        _ => Err(integrity("invalid USD FX provider")),
    }
}
