use super::*;
use cyder_domain::cost::rating::OPENROUTER_REPORTED_COST_JSON_PATH;

fn evidence(state: ReportedCostState) -> ReportedCostEvidence {
    let amount = (state == ReportedCostState::Reported)
        .then(|| ReportedUsdAmount::from_picos(1_250_000_000_000).unwrap());
    ReportedCostEvidence::try_new(
        ReportedCostProfile::OpenrouterUsageCostUsd,
        state,
        amount,
        amount.map(|amount| amount.as_decimal_string()),
        Some(OPENROUTER_REPORTED_COST_JSON_PATH.to_string()),
        None,
        (state == ReportedCostState::Invalid).then(|| "INVALID_DECIMAL".to_string()),
        1_788_206_400_000,
    )
    .unwrap()
}

#[test]
fn terminal_row_round_trips_all_configured_states() {
    for state in [
        ReportedCostState::Absent,
        ReportedCostState::Invalid,
        ReportedCostState::Reported,
    ] {
        let expected = evidence(state);
        let row = encode_row(71, &expected).unwrap();
        assert_eq!(row.schema_version, 1);
        assert_eq!(row.currency_code, "USD");
        assert_eq!(row.evidence_payload_schema_version, 1);
        assert_eq!(decode_row(row).unwrap().evidence, expected);
    }
}

#[test]
fn unconfigured_profile_is_never_a_persisted_authoritative_row() {
    let unconfigured = ReportedCostEvidence::try_new(
        ReportedCostProfile::None,
        ReportedCostState::Absent,
        None,
        None,
        None,
        None,
        None,
        1,
    )
    .unwrap();
    assert!(matches!(
        encode_row(71, &unconfigured),
        Err(ReportedCostEvidenceRepositoryError::Payload(
            ReportedCostPayloadError::UnconfiguredProfile
        ))
    ));
}
