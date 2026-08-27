use super::*;

pub(crate) fn encode_row(
    request_record_id: i64,
    evidence: &ReportedCostEvidence,
) -> ReportedCostEvidenceRow {
    let details = evidence.details();
    ReportedCostEvidenceRow {
        request_record_id,
        profile: encode_profile(evidence.profile()).to_string(),
        state: encode_state(evidence.state()).to_string(),
        amount_picos: evidence.amount().map(ReportedUsdAmount::amount_picos),
        raw_scalar: evidence.raw_scalar().map(str::to_string),
        json_path: evidence.json_path().map(str::to_string),
        details_json: details.map(|value| value.json().to_string()),
        details_original_size_bytes: details.map(ReportedCostDetails::original_size_bytes),
        details_sha256: details.map(|value| value.sha256().as_hex()),
        details_truncated: details.is_some_and(ReportedCostDetails::truncated),
        error_code: evidence.error_code().map(str::to_string),
        observed_at: evidence.observed_at(),
    }
}

pub(crate) fn decode_row(
    row: ReportedCostEvidenceRow,
) -> Result<PersistedReportedCostEvidence, ReportedCostEvidenceRepositoryError> {
    if row.request_record_id <= 0 {
        return Err(integrity("invalid RequestRecord identity"));
    }
    let profile = decode_profile(&row.profile)?;
    let state = decode_state(&row.state)?;
    let amount = row
        .amount_picos
        .map(ReportedUsdAmount::from_picos)
        .transpose()
        .map_err(|_| integrity("negative reported cost amount"))?;
    let details_fields_present = [
        row.details_json.is_some(),
        row.details_original_size_bytes.is_some(),
        row.details_sha256.is_some(),
    ];
    let details = if details_fields_present.iter().all(|present| *present) {
        let fingerprint = crate::domain::cost::rating::RatingFingerprint::parse_hex(
            row.details_sha256.as_deref().unwrap(),
        )
        .map_err(|_| integrity("invalid reported cost details SHA-256"))?;
        let details = ReportedCostDetails::try_new(
            row.details_json.as_deref().unwrap(),
            row.details_original_size_bytes.unwrap(),
            fingerprint,
        )?;
        if details.truncated() != row.details_truncated {
            return Err(integrity("reported cost details truncation flag mismatch"));
        }
        Some(details)
    } else if details_fields_present.iter().all(|present| !*present) && !row.details_truncated {
        None
    } else {
        return Err(integrity("partial reported cost details metadata"));
    };
    let evidence = ReportedCostEvidence::try_new(
        profile,
        state,
        amount,
        row.raw_scalar,
        row.json_path,
        details,
        row.error_code,
        row.observed_at,
    )
    .map_err(|error| integrity(format!("reported cost evidence failed validation: {error}")))?;
    Ok(PersistedReportedCostEvidence {
        request_record_id: row.request_record_id,
        evidence,
    })
}

fn encode_profile(value: ReportedCostProfile) -> &'static str {
    match value {
        ReportedCostProfile::None => "NONE",
        ReportedCostProfile::OpenrouterUsageCostUsd => "OPENROUTER_USAGE_COST_USD",
    }
}

fn decode_profile(value: &str) -> Result<ReportedCostProfile, ReportedCostEvidenceRepositoryError> {
    match value {
        "NONE" => Ok(ReportedCostProfile::None),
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
