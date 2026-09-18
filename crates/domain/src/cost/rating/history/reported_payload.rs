use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    canonical::{CanonicalJsonCodec, CanonicalJsonError},
    payload::MAX_REPORTED_COST_PAYLOAD_BYTES,
};

use super::{
    RatingFingerprint, ReportedCostDetails, ReportedCostEvidence, ReportedCostProfile,
    ReportedCostState, ReportedCostValidationError, ReportedUsdAmount,
};

pub const REPORTED_COST_EVIDENCE_PAYLOAD_SCHEMA_VERSION_V1: u16 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportedCostDetailsWireV1 {
    json: String,
    original_size_bytes: i64,
    sha256: RatingFingerprint,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportedCostEvidenceWireV1 {
    schema_version: u16,
    raw_scalar: Option<String>,
    json_path: Option<String>,
    details: Option<ReportedCostDetailsWireV1>,
    error_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReportedCostPayloadError {
    #[error("reported cost payload cannot be written for an unconfigured profile")]
    UnconfiguredProfile,
    #[error("reported cost payload schema version is unsupported")]
    UnsupportedSchemaVersion,
    #[error("reported cost payload is not canonical")]
    NonCanonicalPayload,
    #[error("reported cost payload JSON is invalid")]
    Canonical(#[from] CanonicalJsonError),
    #[error("reported cost payload domain shape is invalid")]
    Validation(#[from] ReportedCostValidationError),
}

pub fn encode_reported_cost_evidence_payload(
    evidence: &ReportedCostEvidence,
) -> Result<String, ReportedCostPayloadError> {
    if evidence.profile() == ReportedCostProfile::None {
        return Err(ReportedCostPayloadError::UnconfiguredProfile);
    }
    let wire = ReportedCostEvidenceWireV1 {
        schema_version: REPORTED_COST_EVIDENCE_PAYLOAD_SCHEMA_VERSION_V1,
        raw_scalar: evidence.raw_scalar().map(str::to_string),
        json_path: evidence.json_path().map(str::to_string),
        details: evidence.details().map(|details| ReportedCostDetailsWireV1 {
            json: details.json().to_string(),
            original_size_bytes: details.original_size_bytes(),
            sha256: details.sha256(),
        }),
        error_code: evidence.error_code().map(str::to_string),
    };
    let bytes = payload_codec().encode(&wire)?;
    String::from_utf8(bytes.into_vec()).map_err(|_| ReportedCostPayloadError::NonCanonicalPayload)
}

#[allow(clippy::too_many_arguments)]
pub fn decode_reported_cost_evidence_payload(
    payload_schema_version: u16,
    payload: &str,
    profile: ReportedCostProfile,
    state: ReportedCostState,
    amount: Option<ReportedUsdAmount>,
    observed_at: i64,
) -> Result<ReportedCostEvidence, ReportedCostPayloadError> {
    if payload_schema_version != REPORTED_COST_EVIDENCE_PAYLOAD_SCHEMA_VERSION_V1 {
        return Err(ReportedCostPayloadError::UnsupportedSchemaVersion);
    }
    if profile == ReportedCostProfile::None {
        return Err(ReportedCostPayloadError::UnconfiguredProfile);
    }
    let wire: ReportedCostEvidenceWireV1 = payload_codec().decode(payload.as_bytes())?;
    if wire.schema_version != payload_schema_version {
        return Err(ReportedCostPayloadError::UnsupportedSchemaVersion);
    }
    let canonical = payload_codec().encode(&wire)?;
    if canonical.as_slice() != payload.as_bytes() {
        return Err(ReportedCostPayloadError::NonCanonicalPayload);
    }
    let details = wire
        .details
        .map(|details| {
            ReportedCostDetails::try_new(details.json, details.original_size_bytes, details.sha256)
        })
        .transpose()?;
    ReportedCostEvidence::try_new(
        profile,
        state,
        amount,
        wire.raw_scalar,
        wire.json_path,
        details,
        wire.error_code,
        observed_at,
    )
    .map_err(Into::into)
}

fn payload_codec() -> CanonicalJsonCodec {
    CanonicalJsonCodec::try_new(MAX_REPORTED_COST_PAYLOAD_BYTES, 16)
        .expect("reported cost payload codec limits are valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cost::rating::history::OPENROUTER_REPORTED_COST_JSON_PATH;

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
            (state == ReportedCostState::Invalid).then(|| "INVALID_SCALAR".to_string()),
            1_788_206_400_000,
        )
        .unwrap()
    }

    #[test]
    fn configured_states_round_trip_through_one_bounded_canonical_payload() {
        for state in [
            ReportedCostState::Absent,
            ReportedCostState::Invalid,
            ReportedCostState::Reported,
        ] {
            let expected = evidence(state);
            let payload = encode_reported_cost_evidence_payload(&expected).unwrap();
            assert!(payload.len() <= MAX_REPORTED_COST_PAYLOAD_BYTES);
            let decoded = decode_reported_cost_evidence_payload(
                REPORTED_COST_EVIDENCE_PAYLOAD_SCHEMA_VERSION_V1,
                &payload,
                expected.profile(),
                expected.state(),
                expected.amount(),
                expected.observed_at(),
            )
            .unwrap();
            assert_eq!(decoded, expected);
        }
    }

    #[test]
    fn unconfigured_profile_and_unknown_decoder_are_explicit() {
        let none = ReportedCostEvidence::try_new(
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
        assert_eq!(
            encode_reported_cost_evidence_payload(&none),
            Err(ReportedCostPayloadError::UnconfiguredProfile)
        );
        let payload =
            encode_reported_cost_evidence_payload(&evidence(ReportedCostState::Absent)).unwrap();
        assert_eq!(
            decode_reported_cost_evidence_payload(
                2,
                &payload,
                ReportedCostProfile::OpenrouterUsageCostUsd,
                ReportedCostState::Absent,
                None,
                1,
            ),
            Err(ReportedCostPayloadError::UnsupportedSchemaVersion)
        );
    }
}
