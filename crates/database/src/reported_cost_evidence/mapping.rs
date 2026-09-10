use cyder_domain::cost::rating::{
    REPORTED_COST_EVIDENCE_PAYLOAD_SCHEMA_VERSION_V1, decode_reported_cost_evidence_payload,
    encode_reported_cost_evidence_payload,
};

use super::*;

const REPORTED_COST_EVIDENCE_SCHEMA_VERSION: i16 = 1;
const REPORTED_COST_CURRENCY: &str = "USD";

pub(crate) fn encode_row(
    request_record_id: i64,
    evidence: &ReportedCostEvidence,
) -> Result<ReportedCostEvidenceRow, ReportedCostEvidenceRepositoryError> {
    if request_record_id <= 0 {
        return Err(ReportedCostEvidenceRepositoryError::RequestRecordNotFound(
            request_record_id,
        ));
    }
    let evidence_payload = encode_reported_cost_evidence_payload(evidence)?;
    Ok(ReportedCostEvidenceRow {
        request_record_id,
        schema_version: REPORTED_COST_EVIDENCE_SCHEMA_VERSION,
        profile: encode_profile(evidence.profile())?.to_string(),
        state: encode_state(evidence.state()).to_string(),
        currency_code: REPORTED_COST_CURRENCY.to_string(),
        amount_picos: evidence.amount().map(ReportedUsdAmount::amount_picos),
        observed_at: evidence.observed_at(),
        evidence_payload_schema_version: i16::try_from(
            REPORTED_COST_EVIDENCE_PAYLOAD_SCHEMA_VERSION_V1,
        )
        .expect("reported cost payload schema version fits SMALLINT"),
        evidence_payload,
    })
}

pub(crate) fn decode_row(
    row: ReportedCostEvidenceRow,
) -> Result<PersistedReportedCostEvidence, ReportedCostEvidenceRepositoryError> {
    if row.request_record_id <= 0 {
        return Err(integrity("invalid RequestRecord identity"));
    }
    if row.schema_version != REPORTED_COST_EVIDENCE_SCHEMA_VERSION {
        return Err(integrity("unsupported reported cost evidence schema"));
    }
    if row.currency_code != REPORTED_COST_CURRENCY {
        return Err(integrity("invalid reported cost evidence currency"));
    }
    let profile = decode_profile(&row.profile)?;
    let state = decode_state(&row.state)?;
    let amount = row
        .amount_picos
        .map(ReportedUsdAmount::from_picos)
        .transpose()
        .map_err(|_| integrity("negative reported cost amount"))?;
    let payload_schema_version = u16::try_from(row.evidence_payload_schema_version)
        .map_err(|_| integrity("negative reported cost payload schema"))?;
    let evidence = decode_reported_cost_evidence_payload(
        payload_schema_version,
        &row.evidence_payload,
        profile,
        state,
        amount,
        row.observed_at,
    )?;
    Ok(PersistedReportedCostEvidence {
        request_record_id: row.request_record_id,
        evidence,
    })
}

fn encode_profile(
    value: ReportedCostProfile,
) -> Result<&'static str, ReportedCostEvidenceRepositoryError> {
    match value {
        ReportedCostProfile::None => Err(ReportedCostPayloadError::UnconfiguredProfile.into()),
        ReportedCostProfile::OpenrouterUsageCostUsd => Ok("OPENROUTER_USAGE_COST_USD"),
    }
}

fn decode_profile(value: &str) -> Result<ReportedCostProfile, ReportedCostEvidenceRepositoryError> {
    match value {
        "OPENROUTER_USAGE_COST_USD" => Ok(ReportedCostProfile::OpenrouterUsageCostUsd),
        _ => Err(integrity("invalid reported cost profile")),
    }
}

fn encode_state(value: ReportedCostState) -> &'static str {
    match value {
        ReportedCostState::Absent => "ABSENT",
        ReportedCostState::Reported => "REPORTED",
        ReportedCostState::Invalid => "INVALID",
    }
}

fn decode_state(value: &str) -> Result<ReportedCostState, ReportedCostEvidenceRepositoryError> {
    match value {
        "ABSENT" => Ok(ReportedCostState::Absent),
        "REPORTED" => Ok(ReportedCostState::Reported),
        "INVALID" => Ok(ReportedCostState::Invalid),
        _ => Err(integrity("invalid reported cost state")),
    }
}
