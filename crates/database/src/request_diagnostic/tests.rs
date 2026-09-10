use cyder_domain::request_evidence::{
    DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V1, DiagnosticCollectorV3, DiagnosticTimelineError,
    DiagnosticTimelineV1, RequestRecordId,
};

use super::*;

fn timeline() -> DiagnosticTimelineV1 {
    let request_id =
        RequestRecordId::parse("6bd3c9a0-b5cb-4375-b5e8-b44eddb8bc5c").expect("request id");
    let events = DiagnosticCollectorV3::full_contract_for_test(request_id.clone(), "safe.target")
        .into_events();
    DiagnosticTimelineV1::from_final_events(request_id, events).expect("Timeline")
}

#[test]
fn final_timeline_maps_to_one_payload_and_bounded_deterministic_projections() {
    let timeline = timeline();
    let mapped = MappedRequestDiagnostic::try_from_timeline(7, &timeline).expect("mapping");
    assert_eq!(mapped.timeline.request_record_id, 7);
    assert_eq!(
        mapped.timeline.payload_schema_version,
        i32::try_from(DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V1).unwrap()
    );
    assert_eq!(
        mapped.timeline.timeline_payload,
        timeline.canonical_payload()
    );
    assert_eq!(mapped.segments.len(), 2);
    assert_eq!(mapped.issues.len(), 64);
    assert!(
        mapped
            .issues
            .iter()
            .all(|row| (1..=32).contains(&row.issue_ordinal))
    );
    assert_eq!(mapped.issues[0].request_record_id, 7);
}

#[test]
fn row_decode_requires_a_known_schema_and_canonical_payload() {
    let timeline = timeline();
    let row = RequestDiagnosticRow {
        request_record_id: 7,
        payload_schema_version: 1,
        timeline_payload: timeline.canonical_payload().to_string(),
    };
    assert_eq!(
        row.decode_timeline().expect("decode").digest(),
        timeline.digest()
    );

    let unsupported = RequestDiagnosticRow {
        payload_schema_version: 2,
        ..row
    };
    assert_eq!(
        unsupported.requires_supported_decoder(),
        Err(RequestDiagnosticMappingError::Timeline(
            DiagnosticTimelineError::UnsupportedSchemaVersion
        ))
    );
}
